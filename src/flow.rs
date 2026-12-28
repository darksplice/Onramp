//! Talks to the server: sign in, fetch the wifi settings, get a certificate.

use crate::{crypto, error::{Context, Error, Result, fail}, link::{SignIn, check_url}, os, store::{Network, Store}};
use serde::{Deserialize, de::DeserializeOwned};
use std::{thread, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

const TOKEN_HEADER: &str = "X-Cloudguest-Api-Key";
const MAX_REPLY: u64 = 1024 * 1024;

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: Vec<(&'a str, String)>,
    pub body: &'a str,
    pub redirects: bool,
}

pub struct Reply {
    pub status: u16,
    pub body: String,
}

pub trait Http {
    fn send(&self, request: &Request) -> Result<Reply>;
}

/// One agent for all requests, so it reads the system's certificates once and reuses its connections.
pub struct Web(ureq::Agent);

impl Web {
    pub fn new() -> Web {
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let config = ureq::Agent::config_builder()
            .https_only(true)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30)))
            .user_agent(format!("Onramp/{}", crate::update::VERSION))
            .tls_config(tls);
        Web(config.build().into())
    }

    /// Downloads a public file.
    pub fn fetch(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        let request = self.0.get(url).config().max_redirects(5).timeout_global(Some(Duration::from_secs(300))).build();
        let mut reply = request.call().map_err(web_error)?;
        if reply.status() != 200 {
            return fail(format!("The update server answered with error {}.", reply.status().as_u16()));
        }
        reply.body_mut().with_config().limit(limit).read_to_vec().map_err(web_error)
    }
}

fn web_error(e: ureq::Error) -> Error {
    match e {
        ureq::Error::Io(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            Error::Other(format!("The connection to the server isn't secure: {e}"))
        }
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Timeout(_) | ureq::Error::Io(_) => Error::Offline,
        other => Error::Other(format!("Couldn't talk to the server: {other}")),
    }
}

impl Http for Web {
    fn send(&self, request: &Request) -> Result<Reply> {
        // Never carry a token to wherever a redirect points.
        let redirects = if request.redirects { 3 } else { 0 };
        let reply = if request.method == "GET" {
            let start = self.0.get(request.url).config().max_redirects(redirects).max_redirects_will_error(redirects > 0).build();
            request.headers.iter().fold(start, |r, (k, v)| r.header(*k, v)).call()
        } else {
            let start = self.0.post(request.url).config().max_redirects(redirects).max_redirects_will_error(redirects > 0).build();
            request.headers.iter().fold(start, |r, (k, v)| r.header(*k, v)).send(request.body)
        };
        let mut reply = reply.map_err(web_error)?;
        let status = reply.status().as_u16();
        let body = reply.body_mut().with_config().limit(MAX_REPLY).read_to_string().map_err(web_error)?;
        Ok(Reply { status, body })
    }
}

/// Sends a request, and again after a short hiccup.
fn call(http: &dyn Http, request: Request) -> Result<String> {
    check_url(request.url)?;
    let start = Instant::now();
    let mut waits = [500, 1500].into_iter();
    loop {
        let result = http.send(&request).and_then(|reply| match reply.status {
            200..=299 => Ok(reply.body),
            401 | 403 => Err(Error::SignInAgain),
            status @ (408 | 429 | 500..) => Err(Error::Busy(status)),
            status => fail(format!("The server answered with error {status}.")),
        });
        match (&result, waits.next()) {
            (Err(e), Some(wait)) if e.passes() && start.elapsed() < Duration::from_secs(10) => {
                thread::sleep(Duration::from_millis(if cfg!(test) { 0 } else { wait }));
            }
            _ => return result,
        }
    }
}

fn json<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).context("Unexpected reply from the server")
}

#[derive(Deserialize)]
struct Endpoints {
    token_endpoint: String,
    userinfo_endpoint: String,
    passpoint_endpoint: String,
    #[serde(default)]
    reauth_url: String,
    // The server also names an `events_endpoint` for usage reports. Onramp never reads or calls it.
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

#[derive(Deserialize)]
struct UserInfo {
    #[serde(default)]
    organization_name: String,
    username: String,
}

#[derive(Deserialize)]
struct Wifi {
    ssid: String,
    auth_method: String,
    recommended_identity: String,
    server_trust_ca: String,
    est_endpoint: String,
    est_token: String,
    #[serde(default)]
    refresh_at: Option<String>,
}

fn endpoints(http: &dyn Http, url: &str) -> Result<Endpoints> {
    json(&call(http, Request { method: "GET", url, headers: vec![], body: "", redirects: true })?)
}

fn with_token<T: DeserializeOwned>(http: &dyn Http, method: &str, url: &str, token: &str) -> Result<T> {
    let headers = vec![(TOKEN_HEADER, token.to_string())];
    json(&call(http, Request { method, url, headers, body: "", redirects: false })?)
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Signs in and finds out which network that is for, so the user can check it. Nothing is saved or set up yet.
pub fn sign_in(http: &dyn Http, link: &SignIn) -> Result<Network> {
    let found = endpoints(http, &link.config_endpoint)?;
    let token: Token = with_token(http, "POST", &found.token_endpoint, &link.token)?;
    // That used up the link, so trying the same one again wouldn't help.
    let lost = |e: Error| if e.passes() { Error::Other("Signing in didn't finish. Please sign in again.".into()) } else { e };
    let user: UserInfo = with_token(http, "GET", &found.userinfo_endpoint, &token.access_token).map_err(lost)?;
    let wifi = settings(http, &found, &token.access_token).map_err(lost)?;
    // Anyone can make a sign-in link, and a terminal obeys control characters.
    let plain = |text: String| text.replace(char::is_control, "");
    let user = UserInfo { organization_name: plain(user.organization_name), username: plain(user.username) };
    Ok(Network {
        id: Network::make_id(&link.config_endpoint, &wifi.ssid, &user.username),
        ssid: wifi.ssid,
        organization: user.organization_name,
        username: user.username,
        config_endpoint: link.config_endpoint.clone(),
        portal: check_url(&found.reauth_url).map(String::from).unwrap_or_default(),
        access_token: token.access_token,
        ..Default::default()
    })
}

/// Adds the network the user agreed to, or refreshes it if it's already there.
pub fn enroll(http: &dyn Http, store: &Store, wifi: &dyn os::Wifi, signed_in: Network) -> Result<Network> {
    // A sign-in link works only once, so keep what it gave us before anything else can go wrong.
    let network = {
        let _lock = store.lock("networks.lock")?;
        let network = known(store, signed_in);
        store.save(&network)?;
        network
    };
    renew(http, store, wifi, &network)
}

/// The network as it's already set up here, with what the newest sign-in said.
fn known(store: &Store, new: Network) -> Network {
    match store.get(&new.id) {
        Some(old) => Network { access_token: new.access_token, organization: new.organization, portal: new.portal, ..old },
        None => new,
    }
}

pub fn renew(http: &dyn Http, store: &Store, wifi: &dyn os::Wifi, network: &Network) -> Result<Network> {
    let _lock = store.lock("networks.lock")?;
    let Some(current) = store.get(&network.id) else { return fail("That network is already gone.") };
    if current.generation != network.generation {
        // The daily check or another window renewed it while we waited.
        return Ok(current);
    }
    let renewed = provision(http, store, wifi, current.clone())?;
    if renewed.id != current.id {
        // The school renamed its wifi, so the old entry is obsolete.
        wifi.remove(&current, &store.list())?;
        store.delete(&current.id)?;
    }
    Ok(renewed)
}

/// The wifi settings the server has for this account, if Onramp can use them.
fn settings(http: &dyn Http, found: &Endpoints, token: &str) -> Result<Wifi> {
    let wifi: Wifi = with_token(http, "POST", &found.passpoint_endpoint, token)?;
    if wifi.auth_method != "eap_tls" {
        return fail(format!("This network signs in with {:?}, which Onramp doesn't support.", wifi.auth_method));
    }
    if wifi.ssid.is_empty() || wifi.ssid.len() > 32 || wifi.ssid.contains(char::is_control) {
        return fail("The server sent unusable wifi settings.");
    }
    Ok(wifi)
}

/// Gets a certificate and switches the wifi profile to it. Until that last step the old one stays in use,
/// and stopping anywhere leaves something that works and that the next renewal cleans up.
fn provision(http: &dyn Http, store: &Store, os_wifi: &dyn os::Wifi, mut network: Network) -> Result<Network> {
    let wifi = settings(http, &endpoints(http, &network.config_endpoint)?, &network.access_token)?;
    // The wifi server's certificate carries the same name as the identity's domain.
    let Some((_, server_name)) = wifi.recommended_identity.rsplit_once('@').filter(|(_, name)| name.contains('.')) else {
        return fail("The server sent unusable wifi settings.");
    };
    let server_name = server_name.to_string();
    let ca_der = crypto::ca_der(&wifi.server_trust_ca)?;

    if wifi.ssid != network.ssid {
        let id = Network::make_id(&network.config_endpoint, &wifi.ssid, &network.username);
        let Network { organization, username, config_endpoint, portal, access_token, trusted, .. } = network;
        network = known(store, Network { id, ssid: wifi.ssid.clone(), organization, username, config_endpoint, portal, access_token, ..Default::default() });
        // The CAs come along. Otherwise Windows would ask about them when the old entry goes, with nobody there to answer.
        network.trusted.extend(trusted);
        network.trusted.sort();
        network.trusted.dedup();
    }
    // Every certificate counts at the school, so don't ask for one that can't be used.
    os_wifi.prepare(&mut network, &store.list(), &ca_der)?;
    store.save(&network)?;

    let key = crypto::new_key()?;
    let url = format!("{}/simpleenroll", wifi.est_endpoint.trim_end_matches('/'));
    let headers = vec![
        ("Authorization", format!("Bearer {}", wifi.est_token)),
        ("Content-Type", "application/pkcs10".into()),
    ];
    let csr = crypto::request(&key)?;
    let reply = call(http, Request { method: "POST", url: &url, headers, body: &csr, redirects: false })?;
    let identity = crypto::accept(&key, &reply)?;

    network.identity = wifi.recommended_identity;
    network.server_name = server_name;
    network.expires = identity.expires;
    network.renewed = identity.starts;
    network.refresh_at = wifi.refresh_at.as_deref().map_or(0, parse_time);
    network.previous = network.generation;
    network.generation = now().max(network.generation + 1);
    network.warned = 0;

    let files = store.files(&network.id, network.generation);
    if os::KEEPS_FILES {
        store.write_files(&files, &identity.key_pem, &identity.cert_pem, wifi.server_trust_ca.trim())?;
    }
    os_wifi.apply(&mut network, &files, &identity, &ca_der)?;
    store.save(&network)?;
    store.tidy(&network);
    Ok(network)
}

pub fn remove(store: &Store, wifi: &dyn os::Wifi, network: &Network) -> Result<()> {
    let _lock = store.lock("networks.lock")?;
    wifi.remove(network, &store.list())?;
    store.delete(&network.id)
}

fn parse_time(text: &str) -> i64 {
    let format = &time::format_description::well_known::Rfc3339;
    time::OffsetDateTime::parse(text, format).map_or(0, |t| t.unix_timestamp())
}

/// "Dec 18, 2027"
pub fn show_date(unix: i64) -> String {
    let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    time::OffsetDateTime::from_unix_timestamp(unix)
        .map(|t| format!("{} {}, {}", months[t.month() as usize - 1], t.day(), t.year()))
        .unwrap_or_default()
}
