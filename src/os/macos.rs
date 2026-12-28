//! Apple lets only the user install wifi certificates, so Onramp prepares a profile and System Settings asks.

use super::{Now, Wifi, profiles::*, run, uuid};
use crate::{crypto::Identity, error::{Context, Result, fail}, store::{self, Files, Network}};
use objc2::{ClassType, define_class, msg_send, rc::Retained, runtime::NSObject, sel};
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager};
use std::{env, fs, path::{Path, PathBuf}, process::Command, sync::Mutex, time::Duration};

pub struct System;

pub const KEEPS_FILES: bool = false;

const AGENT: &str = "onramp.renew";
const TRAY: &str = "onramp.tray";

fn home() -> PathBuf {
    env::home_dir().filter(|p| p.is_absolute()).unwrap_or_else(|| "/nonexistent".into())
}

pub fn data_dir() -> PathBuf {
    home().join("Library/Application Support/Onramp")
}

/// The user's installed profiles, or nothing if macOS won't say.
fn approved_profiles() -> Option<String> {
    run("/usr/bin/profiles", &["show", "-type", "configuration"]).ok()
}

fn profile(network: &Network) -> String {
    format!("onramp.{}", network.id)
}

impl Wifi for System {
    fn apply(&self, network: &mut Network, _: &Files, identity: &Identity, ca_der: &[u8]) -> Result<()> {
        let id = uuid(&random_hex()?).to_uppercase();
        let text = macos_profile(network, identity, ca_der, &id)?;
        let file = data_dir().join(format!("{}.mobileconfig", network.id));
        store::write_private(&file, text.as_bytes())?;
        run("/usr/bin/open", &[&file.to_string_lossy()])?;
        let _ = run("/usr/bin/open", &["x-apple.systempreferences:com.apple.Profiles-Settings.extension"]);
        network.profile = profile(network);
        network.cert_ref = id;
        Ok(())
    }

    fn remove(&self, network: &Network, _: &[Network]) -> Result<()> {
        let profile = profile(network);
        let _ = fs::remove_file(data_dir().join(format!("{}.mobileconfig", network.id)));
        let _ = run("/usr/bin/profiles", &["remove", "-identifier", &profile]);
        if approved_profiles().is_some_and(|list| list.contains(&profile)) {
            return fail(format!("Remove \"{} (Onramp)\" in System Settings > General > Device Management, then try again.", network.ssid));
        }
        Ok(())
    }
}

/// macOS joins by itself once the profile is approved, and doesn't let apps switch networks.
pub fn connect(_: &Network) -> Result<String> {
    fail("Pick the network in your Mac's wifi menu.")
}

/// macOS no longer tells apps which wifi is in use, only which profiles are approved.
pub fn look() -> Now {
    // The profile file holds the key, so it goes once System Settings has had time to read it.
    for entry in fs::read_dir(data_dir()).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(900)));
        if old && entry.path().extension().is_some_and(|e| e == "mobileconfig") {
            let _ = fs::remove_file(entry.path());
        }
    }
    Now { approved: approved_profiles().map(|list| list.to_uppercase()), ..Default::default() }
}

pub fn opener(url: &str) -> Command {
    let mut command = Command::new("/usr/bin/open");
    command.arg(url);
    command
}

/// True if "Reduce motion" is on in the accessibility settings.
pub fn less_motion() -> bool {
    run("/usr/bin/defaults", &["read", "com.apple.universalaccess", "reduceMotion"]).is_ok_and(|s| s.trim() == "1")
}

pub fn notify(title: &str, text: &str) {
    let script = ["-e", "on run argv", "-e", "display notification (item 2 of argv) with title (item 1 of argv)", "-e", "end run"];
    let _ = run("/usr/bin/osascript", &[&script[..], &["--", title, text]].concat());
}

static OPENED: Mutex<Option<String>> = Mutex::new(None);

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "OnrampLinks"]
    struct Links;

    impl Links {
        #[unsafe(method(open:reply:))]
        fn open(&self, event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let direct = u32::from_be_bytes(*b"----");
            let link: Option<Retained<NSAppleEventDescriptor>> = unsafe { msg_send![event, paramDescriptorForKeyword: direct] };
            let link = link.and_then(|d| d.stringValue());
            *OPENED.lock().unwrap() = link.map(|s| s.to_string());
        }

        /// Opening the app while only its icon runs reaches the icon's process. An empty link means "show the window".
        #[unsafe(method(reopen:reply:))]
        fn reopen(&self, _event: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            *OPENED.lock().unwrap() = Some(String::new());
        }
    }
);

/// macOS delivers sign-in links as events instead of starting the program with them.
/// It puts its own handlers in place while the app starts, so this sets ours every time it's asked.
pub fn opened_link() -> Option<String> {
    thread_local! {
        static LINKS: Retained<Links> = unsafe { msg_send![Links::class(), new] };
    }
    LINKS.with(|links| {
        let code = u32::from_be_bytes(*b"GURL");
        let (core, again) = (u32::from_be_bytes(*b"aevt"), u32::from_be_bytes(*b"rapp"));
        let manager = NSAppleEventManager::sharedAppleEventManager();
        unsafe {
            let _: () = msg_send![&manager, setEventHandler: &**links, andSelector: sel!(open:reply:), forEventClass: code, andEventID: code];
            let _: () = msg_send![&manager, setEventHandler: &**links, andSelector: sel!(reopen:reply:), forEventClass: core, andEventID: again];
        }
    });
    OPENED.lock().unwrap().take()
}

pub fn updates_itself(exe: &Path) -> bool {
    let path = exe.to_string_lossy();
    path.ends_with("/Onramp.app/Contents/MacOS/onramp") && !path.contains("/AppTranslocation/") && !path.starts_with("/Volumes/")
}

/// The Onramp.app that a program is in.
fn app(exe: &Path) -> String {
    exe.ancestors().nth(3).unwrap_or(exe).to_string_lossy().into_owned()
}

/// The app's seal covers its program, so it needs a new one after an update.
pub fn updated(exe: &Path) -> Result<()> {
    run("/usr/bin/codesign", &["--force", "--sign", "-", &app(exe)]).map(drop)
}

pub fn installed() -> Result<PathBuf> {
    env::current_exe().and_then(|exe| exe.canonicalize()).context("Couldn't find Onramp's own file")
}

pub fn tray_at_login(on: bool) -> Result<()> {
    let file = home().join(format!("Library/LaunchAgents/{TRAY}.plist"));
    if !on {
        let _ = fs::remove_file(file);
        return Ok(());
    }
    let text = fill(include_str!("macos-tray.xml"), &[("label", TRAY), ("exe", &installed()?.to_string_lossy())]);
    fs::create_dir_all(home().join("Library/LaunchAgents")).and_then(|_| fs::write(file, text)).context("Couldn't add the icon at login")
}

pub fn tray_problem() -> Option<&'static str> {
    None
}

pub fn plain_tray_icon() -> bool {
    false
}

pub fn wifi_stamp() -> String {
    String::new()
}

/// Keeps the icon's process out of the Dock.
pub fn hide_from_dock() {
    let app: Retained<NSObject> = unsafe { msg_send![objc2::class!(NSApplication), sharedApplication] };
    let _: bool = unsafe { msg_send![&app, setActivationPolicy: 1isize] };
}

fn agent() -> PathBuf {
    home().join(format!("Library/LaunchAgents/{AGENT}.plist"))
}

/// Schedules the daily check. The link handler comes with Onramp.app itself.
pub fn setup(exe: &Path) -> Result<()> {
    // An update that was cut off may have left the app without its seal.
    if updates_itself(exe) && run("/usr/bin/codesign", &["--verify", &app(exe)]).is_err() {
        let _ = updated(exe);
    }
    let exe = exe.to_string_lossy();
    if exe.contains("/AppTranslocation/") || exe.starts_with("/Volumes/") {
        return fail("Move Onramp to your Applications folder, then open it again.");
    }
    let text = fill(include_str!("macos-agent.xml"), &[("label", AGENT), ("exe", &exe)]);
    if fs::read_to_string(agent()).is_ok_and(|old| old == text) {
        return Ok(());
    }
    fs::create_dir_all(home().join("Library/LaunchAgents")).and_then(|_| fs::write(agent(), text)).context("Couldn't write the daily check")?;
    let domain = format!("gui/{}", run("/usr/bin/id", &["-u"])?.trim());
    let _ = run("/bin/launchctl", &["bootout", &format!("{domain}/{AGENT}")]);
    run("/bin/launchctl", &["bootstrap", &domain, &agent().to_string_lossy()]).map(drop)
}

pub fn unsetup() -> Result<()> {
    let domain = format!("gui/{}", run("/usr/bin/id", &["-u"])?.trim());
    let _ = run("/bin/launchctl", &["bootout", &format!("{domain}/{AGENT}")]);
    let _ = fs::remove_file(agent());
    println!("You can now move Onramp to the Trash.");
    Ok(())
}
