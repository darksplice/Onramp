//! Runs the whole exchange against a pretend server and a pretend wifi system.

use crate::{crypto::Identity, error::{Error, Result, fail}, flow::{self, Http, Reply, Request}, link::SignIn, os::Wifi, store::{Files, Network, Store}};
use base64::prelude::*;
use rcgen::{BasicConstraints, CertificateParams, CertificateSigningRequestParams, IsCa, Issuer, KeyPair};
use std::{cell::{Cell, RefCell}, collections::BTreeMap, fs, panic::{AssertUnwindSafe, catch_unwind, resume_unwind}, path::PathBuf, time::{Duration, Instant}};

thread_local! {
    /// How many more steps the power stays on.
    static POWER: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Called before and after everything that changes something outside the program.
pub fn step() {
    match POWER.get() {
        Some(0) => resume_unwind(Box::new("power cut")),
        left => POWER.set(left.map(|n| n - 1)),
    }
}

/// Runs `action` and cuts the power after `steps`. False once `steps` is more than it needs.
fn cut(steps: u32, action: impl FnOnce()) -> bool {
    POWER.set(Some(steps));
    let result = catch_unwind(AssertUnwindSafe(action));
    POWER.set(None);
    if let Err(panic) = &result {
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"power cut"), "a real panic");
    }
    result.is_err()
}

struct Server {
    ca: KeyPair,
    ca_params: CertificateParams,
    log: RefCell<Vec<String>>,
    /// (part of a URL, status) to fail with
    broken: RefCell<Option<(&'static str, u16)>>,
    ssid: RefCell<&'static str>,
    user: RefCell<&'static str>,
    passpoint_host: RefCell<&'static str>,
    wrong_key: RefCell<bool>,
    /// (part of a URL, body) to answer with instead
    garbage: RefCell<Option<(&'static str, String)>>,
}

impl Server {
    fn new() -> Server {
        let mut ca_params = CertificateParams::default();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        Server {
            ca: KeyPair::generate().unwrap(),
            ca_params,
            log: Default::default(),
            broken: Default::default(),
            ssid: RefCell::new("School"),
            user: RefCell::new("me@school.org"),
            passpoint_host: RefCell::new("a.arubanetworks.com"),
            wrong_key: RefCell::new(false),
            garbage: Default::default(),
        }
    }

    fn issue(&self, csr: &str) -> String {
        let mut csr = CertificateSigningRequestParams::from_der(&BASE64_STANDARD.decode(csr).unwrap().into()).unwrap();
        if *self.wrong_key.borrow() {
            let other = crate::crypto::new_key().unwrap();
            let der = BASE64_STANDARD.decode(crate::crypto::request(&other).unwrap()).unwrap();
            csr = CertificateSigningRequestParams::from_der(&der.into()).unwrap();
        }
        let issuer = Issuer::from_params(&self.ca_params, &self.ca);
        let cert = csr.signed_by(&issuer).unwrap();
        let mut text = BASE64_STANDARD.encode(pkcs7(cert.der()));
        for i in (64..text.len()).step_by(65) {
            text.insert(i, '\n');
        }
        text
    }
}

/// A "certificates only" PKCS#7 message, as EST servers send.
fn pkcs7(cert: &[u8]) -> Vec<u8> {
    fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![tag, 0x82, (body.len() >> 8) as u8, body.len() as u8];
        if body.len() < 128 {
            out = vec![tag, body.len() as u8];
        } else if body.len() < 256 {
            out = vec![tag, 0x81, body.len() as u8];
        }
        out.extend(body);
        out
    }
    let data = tlv(0x30, &tlv(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1]));
    let signed = [tlv(2, &[1]), tlv(0x31, &[]), data, tlv(0xa0, cert), tlv(0x31, &[])].concat();
    let oid = tlv(6, &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 2]);
    tlv(0x30, &[oid, tlv(0xa0, &tlv(0x30, &signed))].concat())
}

impl Http for Server {
    fn send(&self, r: &Request) -> Result<Reply> {
        step();
        let reply = self.answer(r);
        step();
        reply
    }
}

impl Server {
    fn answer(&self, r: &Request) -> Result<Reply> {
        self.log.borrow_mut().push(format!("{} {}", r.method, r.url));
        if let Some((part, status)) = *self.broken.borrow() && r.url.contains(part) {
            return if status == 0 { Err(Error::Offline) } else { Ok(Reply { status, body: String::new() }) };
        }
        if let Some((part, body)) = &*self.garbage.borrow() && r.url.contains(part) {
            return Ok(Reply { status: 200, body: body.clone() });
        }
        let header = |name: &str| r.headers.iter().find(|(k, _)| *k == name).map(|(_, v)| v.as_str()).unwrap_or_default();
        let key = header("X-Cloudguest-Api-Key");
        let base = "https://a.arubanetworks.com";
        let body = match r.url.trim_start_matches(base) {
            "/config" => {
                assert!(r.headers.is_empty());
                let host = self.passpoint_host.borrow();
                format!(r#"{{"token_endpoint":"{base}/token","userinfo_endpoint":"{base}/userinfo","passpoint_endpoint":"https://{host}/passpoint","events_endpoint":"{base}/events","reauth_url":"{base}/portal"}}"#)
            }
            "/token" if key == "once" => r#"{"access_token":"long-lived"}"#.into(),
            "/userinfo" if key == "long-lived" => format!(r#"{{"organization_name":"Test School","username":"{}"}}"#, self.user.borrow()),
            "/passpoint" if key == "long-lived" => serde_json::json!({
                "ssid": *self.ssid.borrow(), "auth_method": "eap_tls", "domain_name": "something.else",
                "recommended_identity": "anonymous@school.cloudauth.net", "password": null,
                "server_trust_ca": self.ca_params.self_signed(&self.ca).unwrap().pem(),
                "est_endpoint": format!("{base}/est/"), "est_token": "est", "refresh_at": "2027-06-19T03:03:32.752624+00:00",
            }).to_string(),
            "/est/simpleenroll" if header("Authorization") == "Bearer est" => self.issue(r.body),
            _ => return Ok(Reply { status: 401, body: String::new() }),
        };
        Ok(Reply { status: 200, body })
    }
}

/// Keeps profiles like a real system: each names the key files it uses.
#[derive(Default)]
struct FakeWifi {
    profiles: RefCell<BTreeMap<String, (PathBuf, PathBuf)>>,
    fails: RefCell<bool>,
    unready: RefCell<bool>,
}

impl FakeWifi {
    /// The wifi would work right now: every profile's key and certificate are there.
    fn works(&self) -> bool {
        self.profiles.borrow().values().all(|(key, cert)| !crate::os::KEEPS_FILES || key.exists() && cert.exists())
    }
}

impl Wifi for FakeWifi {
    fn prepare(&self, _: &mut Network, _: &[Network], _: &[u8]) -> Result<()> {
        if *self.unready.borrow() { fail("no wifi adapter") } else { Ok(()) }
    }
    fn apply(&self, n: &mut Network, files: &Files, id: &Identity, _: &[u8]) -> Result<()> {
        if *self.fails.borrow() {
            return fail("no wifi");
        }
        if crate::os::KEEPS_FILES {
            assert_eq!(fs::read_to_string(&files.cert).unwrap(), id.cert_pem);
            assert!(fs::read_to_string(&files.key).unwrap().contains("PRIVATE KEY"));
        }
        step();
        n.profile = format!("profile-{}", n.id);
        self.profiles.borrow_mut().insert(n.profile.clone(), (files.key.clone(), files.cert.clone()));
        step();
        Ok(())
    }
    fn remove(&self, n: &Network, _: &[Network]) -> Result<()> {
        step();
        self.profiles.borrow_mut().remove(&n.profile);
        step();
        Ok(())
    }
}

#[test]
fn packages_the_key_for_windows_and_macos() {
    let s = Setup::new("pkcs12");
    let key = crate::crypto::new_key().unwrap();
    let id = crate::crypto::accept(&key, &s.server.issue(&crate::crypto::request(&key).unwrap())).unwrap();
    let password = crate::os::profiles::random_hex().unwrap();
    let data = crate::os::profiles::pkcs12(&id, &password).unwrap();
    let back = p12_keystore::KeyStore::from_pkcs12(&data, &password).unwrap();
    let (_, chain) = back.private_key_chain().unwrap();
    assert_eq!(chain.key(), id.key_der);
    assert_eq!(chain.chain()[0].as_der(), id.cert_der);
}

struct Setup {
    server: Server,
    wifi: FakeWifi,
    store: Store,
}

impl Setup {
    fn new(name: &str) -> Setup {
        let root: PathBuf = std::env::temp_dir().join(format!("onramp-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        Setup { server: Server::new(), wifi: FakeWifi::default(), store: Store::open(root).unwrap() }
    }
    fn enroll(&self) -> Result<Network> {
        flow::enroll(&self.server, &self.store, &self.wifi, self.sign_in()?)
    }
    fn sign_in(&self) -> Result<Network> {
        let link = SignIn { token: "once".into(), config_endpoint: "https://a.arubanetworks.com/config".into() };
        flow::sign_in(&self.server, &link)
    }
    fn certificates(&self) -> usize {
        self.server.log.borrow().iter().filter(|line| line.contains("simpleenroll")).count()
    }
    fn renew(&self, n: &Network) -> Result<Network> {
        flow::renew(&self.server, &self.store, &self.wifi, n)
    }
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.store.root);
    }
}

#[test]
fn enrolls_without_reporting_anything() {
    let s = Setup::new("enroll");
    let n = s.enroll().unwrap();
    assert_eq!((n.ssid.as_str(), n.username.as_str(), n.refresh_at), ("School", "me@school.org", 1_813_374_212));
    assert_eq!(s.store.list(), std::slice::from_ref(&n));
    assert_eq!(n.portal, "https://a.arubanetworks.com/portal");
    assert_eq!(n.server_name, "school.cloudauth.net");
    assert!(s.server.log.borrow().iter().all(|line| !line.contains("events")));
    #[cfg(unix)]
    for file in fs::read_dir(s.store.files(&n.id, n.generation).key.parent().unwrap()).unwrap() {
        use std::os::unix::fs::PermissionsExt;
        let file = file.unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600, "{file:?}");
    }
}

#[test]
fn shows_whose_wifi_it_is_before_setting_anything_up() {
    let s = Setup::new("asks");
    let n = s.sign_in().unwrap();
    assert_eq!((n.ssid.as_str(), n.organization.as_str(), n.username.as_str()), ("School", "Test School", "me@school.org"));
    assert!(s.store.list().is_empty() && s.wifi.profiles.borrow().is_empty() && s.certificates() == 0);
    // The link can be tried again only as long as it wasn't used.
    for (part, again) in [("config", true), ("/token", true), ("userinfo", false), ("passpoint", false)] {
        *s.server.broken.borrow_mut() = Some((part, 0));
        assert_eq!(s.sign_in().unwrap_err().passes(), again, "{part}");
    }
}

#[test]
fn asks_for_no_certificate_it_cannot_use() {
    let s = Setup::new("unready");
    *s.wifi.unready.borrow_mut() = true;
    assert!(s.enroll().is_err());
    let n = s.store.list().remove(0);
    assert!(s.renew(&n).is_err() && s.certificates() == 0);
    *s.wifi.unready.borrow_mut() = false;
    assert!(!s.renew(&n).unwrap().unfinished());
}

#[test]
fn follows_a_school_that_renames_its_wifi() {
    let s = Setup::new("renamed");
    let old = s.enroll().unwrap();
    s.store.change(&old.id, |n| n.trusted = vec!["old CA".into()]).unwrap();
    *s.server.ssid.borrow_mut() = "New name";
    let new = s.renew(&old).unwrap();
    assert_eq!(new.trusted, ["old CA"]);
    assert_eq!(s.store.list(), std::slice::from_ref(&new));
    assert!(new.ssid == "New name" && s.wifi.works());
    assert_eq!(s.wifi.profiles.borrow().keys().collect::<Vec<_>>(), [&new.profile]);
}

#[test]
fn reminds_without_nagging() {
    let day = 86_400;
    let n = Network { generation: 1, expires: 365 * day, warned: 310 * day, ..Default::default() };
    let (offline, refused) = (Error::Offline, Error::SignInAgain);
    assert_eq!(crate::warning(&n, 312 * day, &refused), None);
    assert_eq!(crate::warning(&n, 320 * day, &refused).unwrap(), "45 days left");
    assert_eq!(crate::warning(&n, 320 * day, &offline), None);
    assert_eq!(crate::warning(&n, 340 * day, &offline).unwrap(), "25 days left");
    assert_eq!(crate::warning(&n, 100 * day, &refused).unwrap(), "not approved yet");
    assert_eq!(crate::warning(&Network::default(), 100 * day, &refused).unwrap(), "not set up yet");
}

#[test]
fn renewing_keeps_the_profile_and_replaces_the_files() {
    let s = Setup::new("renew");
    let old = s.enroll().unwrap();
    let new = s.renew(&old).unwrap();
    assert_eq!((&new.id, &new.profile), (&old.id, &old.profile));
    assert!(new.generation > old.generation);
    assert_eq!(s.store.files(&new.id, new.generation).key.exists(), crate::os::KEEPS_FILES);
    // The old key outlives one renewal, for the connection that is still using it.
    assert_eq!(s.store.files(&old.id, old.generation).key.exists(), crate::os::KEEPS_FILES);
    let newest = s.renew(&new).unwrap();
    assert_eq!(s.store.files(&new.id, new.generation).key.exists(), crate::os::KEEPS_FILES);
    assert_eq!(s.store.files(&newest.id, newest.generation).key.exists(), crate::os::KEEPS_FILES);
    assert!(!s.store.files(&old.id, old.generation).key.exists());
    assert_eq!(s.wifi.profiles.borrow().len(), 1);
}

#[test]
fn a_failed_renewal_leaves_everything_working() {
    let s = Setup::new("failed");
    let n = s.enroll().unwrap();
    let intact = || {
        assert_eq!(s.store.list(), std::slice::from_ref(&n));
        assert_eq!(s.store.files(&n.id, n.generation).key.exists(), crate::os::KEEPS_FILES);
    };
    for (part, status) in [("config", 500), ("passpoint", 401), ("simpleenroll", 503), ("passpoint", 0)] {
        *s.server.broken.borrow_mut() = Some((part, status));
        let error = s.renew(&n).unwrap_err();
        assert_eq!(matches!(error, Error::SignInAgain), status == 401);
        assert_eq!(matches!(error, Error::Offline), status == 0);
        intact();
    }
    *s.server.broken.borrow_mut() = None;
    *s.server.wrong_key.borrow_mut() = true;
    assert!(s.renew(&n).is_err());
    intact();
    *s.server.wrong_key.borrow_mut() = false;
    *s.wifi.fails.borrow_mut() = true;
    assert!(s.renew(&n).is_err());
    intact();
    *s.wifi.fails.borrow_mut() = false;
    s.renew(&n).unwrap();
}

#[test]
fn several_networks_stay_apart() {
    let s = Setup::new("several");
    let first = s.enroll().unwrap();
    *s.server.ssid.borrow_mut() = "Office";
    let second = s.enroll().unwrap();
    *s.server.user.borrow_mut() = "other@school.org";
    let third = s.enroll().unwrap();
    assert_eq!(s.store.list().len(), 3);
    assert_eq!(s.wifi.profiles.borrow().len(), 3);
    flow::remove(&s.store, &s.wifi, &second).unwrap();
    assert!(s.store.get(&first.id).is_some() && s.store.get(&third.id).is_some());
    assert_eq!(s.wifi.profiles.borrow().len(), 2);
    // Signing in again to a known network updates it instead of adding another.
    s.enroll().unwrap();
    assert_eq!(s.store.list().len(), 2);
}

#[test]
fn never_sends_a_token_to_another_domain() {
    let s = Setup::new("domain");
    *s.server.passpoint_host.borrow_mut() = "evil.com";
    assert!(s.enroll().is_err());
    assert!(s.server.log.borrow().iter().all(|line| !line.contains("evil")));
    assert!(s.store.list().is_empty());
}

#[cfg(unix)]
#[test]
fn opening_a_browser_never_waits_for_it() {
    let start = Instant::now();
    crate::os::launch("sh", &["-c", "sleep 4 & sleep 4"]).unwrap();
    assert!(start.elapsed().as_secs() < 1);
}

#[cfg(unix)]
#[test]
fn a_stuck_program_is_stopped() {
    let sh = |script: &str| {
        let mut command = std::process::Command::new("sh");
        command.args(["-c", script]);
        command
    };
    let start = Instant::now();
    assert!(crate::os::finish(sh("exec sleep 60"), Duration::from_millis(200)).is_err());
    assert!(start.elapsed().as_secs() < 2);
    // It ended, but something it started still holds the pipe.
    assert!(crate::os::finish(sh("sleep 60 & exit 0"), Duration::from_secs(5)).is_ok());
    assert!(start.elapsed().as_secs() < 4);
    // More output than a pipe holds.
    let long = crate::os::finish(sh("head -c 1000000 /dev/zero | tr '\\0' a"), Duration::from_secs(5)).unwrap();
    assert_eq!(long.len(), 1_000_000);
    assert!(crate::os::finish(sh("echo why >&2; exit 3"), Duration::from_secs(5)).unwrap_err().to_string().contains("why"));
}

#[test]
fn a_power_cut_while_renewing_never_breaks_the_wifi() {
    for steps in 0.. {
        let s = Setup::new("cut-renew");
        let n = s.enroll().unwrap();
        let n = s.renew(&n).unwrap();
        let was_cut = cut(steps, || drop(s.renew(&n)));
        assert_eq!(s.store.list().len(), 1, "step {steps}");
        assert!(s.wifi.works(), "step {steps}");
        // The next check fails and writes that down. That must not clean up what the profile uses.
        *s.server.broken.borrow_mut() = Some(("passpoint", 500));
        let n = s.store.list().remove(0);
        assert!(s.renew(&n).is_err());
        s.store.change(&n.id, |n| n.warned = 1).unwrap();
        assert!(s.wifi.works(), "step {steps}");
        // And the one after that puts everything right.
        *s.server.broken.borrow_mut() = None;
        let n = s.renew(&n).unwrap();
        let n = s.renew(&n).unwrap();
        assert!(s.wifi.works() && s.wifi.profiles.borrow().len() == 1, "step {steps}");
        let left = fs::read_dir(s.store.files(&n.id, 1).key.parent().unwrap()).unwrap().count();
        assert_eq!(left, if crate::os::KEEPS_FILES { 8 } else { 2 }, "step {steps}");
        if !was_cut {
            assert!(steps > 10, "only {steps} steps");
            return;
        }
    }
}

#[test]
fn a_power_cut_while_adding_keeps_the_sign_in() {
    for steps in 0.. {
        let s = Setup::new("cut-enroll");
        let was_cut = cut(steps, || drop(s.enroll()));
        assert!(s.wifi.works(), "step {steps}");
        match s.store.list().first() {
            // Once the network is known, it never needs a second sign-in.
            Some(n) => {
                assert!(n.is_due(flow::now()) || !n.unfinished());
                s.renew(n).unwrap();
            }
            None => drop(s.enroll().unwrap()),
        }
        assert!(!s.store.list()[0].unfinished());
        assert_eq!((s.store.list().len(), s.wifi.profiles.borrow().len(), s.wifi.works()), (1, 1, true), "step {steps}");
        if !was_cut {
            return;
        }
    }
}

#[test]
fn a_power_cut_while_removing_can_be_finished() {
    for steps in 0.. {
        let s = Setup::new("cut-remove");
        let n = s.enroll().unwrap();
        let was_cut = cut(steps, || flow::remove(&s.store, &s.wifi, &n).unwrap());
        if let Some(n) = s.store.get(&n.id) {
            flow::remove(&s.store, &s.wifi, &n).unwrap();
        }
        assert!(s.store.list().is_empty() && s.wifi.profiles.borrow().is_empty(), "step {steps}");
        s.enroll().unwrap();
        if !was_cut {
            return;
        }
    }
}

#[test]
fn a_failure_after_signing_in_keeps_the_sign_in() {
    let s = Setup::new("keeps");
    *s.wifi.fails.borrow_mut() = true;
    assert!(s.enroll().is_err());
    let n = s.store.list().remove(0);
    assert!(n.unfinished() && n.is_due(flow::now()));
    *s.wifi.fails.borrow_mut() = false;
    assert!(!s.renew(&n).unwrap().unfinished());
    assert_eq!(s.server.log.borrow().iter().filter(|line| line.contains("/token")).count(), 1);
}

#[test]
fn damaged_files_fall_back_to_the_spare() {
    let s = Setup::new("damaged");
    let n = s.enroll().unwrap();
    s.store.change_settings(|s| s.updates = false).unwrap();
    let (network, settings) = (s.store.files(&n.id, 1).key.with_file_name("network.json"), s.store.root.join("settings.json"));
    for file in [&network, &settings] {
        let good = fs::read(file).unwrap();
        for bad in [&b""[..], b"\0\0\0\0", &good[..good.len() / 2], b"{"] {
            fs::write(file, bad).unwrap();
            assert_eq!(s.store.list(), std::slice::from_ref(&n));
            assert!(!s.store.settings().updates);
        }
    }
    s.renew(&n).unwrap();
    assert!(serde_json::from_slice::<Network>(&fs::read(&network).unwrap()).is_ok());
}

#[test]
fn nonsense_from_the_server_changes_nothing() {
    let s = Setup::new("nonsense");
    let n = s.enroll().unwrap();
    let html = "<html>Please log in to this hotspot</html>";
    let deep = "[".repeat(100_000);
    for part in ["config", "passpoint", "simpleenroll"] {
        for body in ["", "{}", "null", html, "\u{0}\u{fffd}", "MIIB", &deep] {
            *s.server.garbage.borrow_mut() = Some((part, body.into()));
            assert!(s.renew(&n).is_err(), "{part}");
            let kept = s.store.get(&n.id).unwrap();
            assert_eq!((kept, s.wifi.works()), (n.clone(), true));
        }
    }
}

#[test]
fn random_links_never_crash() {
    let good = "arubadp:/provision?data=eyJ0b2tlbiI6IkNCVDEuYS5iIiwiY29uZmlnX2VuZHBvaW50IjoiaHR0cHM6Ly94LmFydWJhbmV0d29ya3MuY29tL2MifQ%3D%3D";
    assert!(SignIn::parse(good).is_ok());
    let mut seed = 1u32;
    for _ in 0..50_000 {
        let mut bytes = good.as_bytes().to_vec();
        for _ in 0..3 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let at = (seed >> 8) as usize % bytes.len();
            bytes[at] = seed as u8;
        }
        if let Ok(s) = SignIn::parse(&String::from_utf8_lossy(&bytes)) {
            assert!(s.host().ends_with(".arubanetworks.com"));
        }
    }
}

#[test]
fn two_renewals_at_once_make_one_certificate() {
    let s = Setup::new("two");
    let n = s.enroll().unwrap();
    let (root, n) = (s.store.root.clone(), &n);
    let mut made: Vec<i64> = std::thread::scope(|scope| {
        let tries: Vec<_> = (0..4).map(|_| {
            let store = Store { root: root.clone() };
            // Each stands for another program: the daily check, the window, the command line.
            scope.spawn(move || flow::renew(&Server::new(), &store, &FakeWifi::default(), n).unwrap().generation)
        }).collect();
        tries.into_iter().map(|t| t.join().unwrap()).collect()
    });
    made.dedup();
    assert_eq!(made.len(), 1);
}

#[test]
fn takes_no_control_characters_from_the_server() {
    let s = Setup::new("control");
    let link = SignIn { token: "once".into(), config_endpoint: "https://a.arubanetworks.com/config".into() };
    *s.server.garbage.borrow_mut() = Some(("userinfo", r#"{"organization_name":"\u001b[2JSchool","username":"me\r\n"}"#.into()));
    let n = flow::sign_in(&s.server, &link).unwrap();
    assert_eq!((n.organization.as_str(), n.username.as_str()), ("[2JSchool", "me"));
    *s.server.garbage.borrow_mut() = None;
    *s.server.ssid.borrow_mut() = "Sch\u{1b}ool";
    assert!(flow::sign_in(&s.server, &link).is_err());
}

#[test]
fn profiles_survive_hostile_names() {
    use crate::os::profiles::*;
    let s = Setup::new("profiles");
    let key = crate::crypto::new_key().unwrap();
    let id = crate::crypto::accept(&key, &s.server.issue(&crate::crypto::request(&key).unwrap())).unwrap();
    let network = Network { id: "0123456789abcdef".into(), ssid: "</name>{password}&\"\n".into(), organization: "A & B".into(), server_name: "x.y".into(), ..Default::default() };
    let safe = "&lt;/name&gt;{password}&amp;&quot;";
    assert!(windows_profile(&network.ssid, &network, "abcd").contains(&format!("<name>{safe}</name>")));
    assert!(windows_profile("n", &network, "abcd").contains("<TrustedRootCA>ab cd</TrustedRootCA>"));
    assert!(windows_user(&network, "abcd").contains("<eapTls:UserCert>ab cd</eapTls:UserCert>"));
    let mac = macos_profile(&network, &id, b"ca", "ID").unwrap();
    assert!(mac.contains(&format!("<string>{safe}</string>")) && mac.contains("for A &amp; B</string>"));
    for template in [include_str!("os/windows-task.xml"), include_str!("os/macos-agent.xml"), include_str!("os/macos-tray.xml")] {
        assert!(!fill(template, &[("exe", "a & b"), ("label", "l")]).contains('{'));
    }
    if let Some(folder) = std::env::var_os("PROFILES_TO") {
        // For checking them with other tools.
        let folder = PathBuf::from(folder);
        fs::write(folder.join("mac.mobileconfig"), mac).unwrap();
        fs::write(folder.join("windows-profile.xml"), windows_profile(&network.ssid, &network, "abcd")).unwrap();
        fs::write(folder.join("windows-user.xml"), windows_user(&network, "abcd")).unwrap();
    }
}
