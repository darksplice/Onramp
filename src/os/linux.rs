use super::{Now, Wifi, finish, hex, run, uuid};
use crate::{crypto::Identity, error::{Context, Result, fail}, store::{Files, Network, write_whole}};
use std::{env, fs, path::{Path, PathBuf}, process::{Command, Stdio}, time::Duration};

pub struct System;

/// NetworkManager reads the key and certificates from our folder.
pub const KEEPS_FILES: bool = true;

fn home() -> PathBuf {
    env::home_dir().filter(|p| p.is_absolute()).unwrap_or_else(|| "/nonexistent".into())
}

fn xdg(variable: &str, fallback: &str) -> PathBuf {
    env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(fallback))
}

pub fn data_dir() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("onramp")
}

fn nmcli(args: &[&str]) -> Result<String> {
    run("nmcli", args)
}

fn exists(profile: &str) -> bool {
    nmcli(&["-g", "connection.id", "connection", "show", "uuid", profile]).is_ok()
}

/// Always the same for this user and network, so trying again or removing it finds what a crashed first try made.
fn profile(network: &Network) -> String {
    if !network.profile.is_empty() {
        return network.profile.clone();
    }
    let folder = data_dir().join("networks").join(&network.id);
    uuid(&hex(ring::digest::digest(&ring::digest::SHA256, folder.as_os_str().as_encoded_bytes()).as_ref()))
}

impl Wifi for System {
    fn prepare(&self, _: &mut Network, _: &[Network], _: &[u8]) -> Result<()> {
        if !nmcli(&["-g", "RUNNING", "general"]).is_ok_and(|s| s.trim() == "running") {
            return fail("Onramp needs NetworkManager, and it isn't running.");
        }
        Ok(())
    }

    fn apply(&self, network: &mut Network, files: &Files, _: &Identity, _: &[u8]) -> Result<()> {
        let path = |p: &Path| p.to_string_lossy().into_owned();
        let (ca, cert, key) = (path(&files.ca), path(&files.cert), path(&files.key));
        network.profile = profile(network);
        let settings = [
            "802-1x.eap", "tls",
            "802-1x.identity", &network.identity,
            "802-1x.domain-suffix-match", &network.server_name,
            "802-1x.ca-cert", &ca,
            "802-1x.client-cert", &cert,
            "802-1x.private-key-password-flags", "4", // the key file has no password
            "802-1x.private-key", &key,
        ];
        if exists(&network.profile) {
            return nmcli(&[&["connection", "modify", "uuid", &network.profile], &settings[..]].concat()).map(drop);
        }
        let permissions = format!("user:{}", run("id", &["-un"])?.trim());
        let name = format!("{} (Onramp)", network.ssid);
        let add = [
            "connection", "add", "type", "wifi", "con-name", &name, "ifname", "*", "ssid", &network.ssid,
            "connection.uuid", &network.profile,
            "connection.permissions", &permissions,
            "connection.autoconnect-priority", "20",
            "wifi-sec.key-mgmt", "wpa-eap",
        ];
        nmcli(&[&add[..], &settings[..]].concat()).map(drop)
    }

    fn remove(&self, network: &Network, _: &[Network]) -> Result<()> {
        let profile = profile(network);
        if exists(&profile) {
            nmcli(&["connection", "delete", "uuid", &profile])?;
        }
        Ok(())
    }
}

pub fn connect(network: &Network) -> Result<String> {
    let mut command = Command::new("nmcli");
    command.args(["--wait", "30", "connection", "up", "uuid", &network.profile]);
    match finish(command, Duration::from_secs(40)) {
        Ok(_) => Ok(format!("Connected to {}.", network.ssid)),
        Err(_) => fail(format!("Couldn't connect to {}. Check that you're in range.", network.ssid)),
    }
}

pub fn look() -> Now {
    let mut command = Command::new("nmcli");
    command.args(["-t", "-f", "UUID,STATE", "connection", "show"]);
    let Ok(text) = finish(command, Duration::from_secs(5)) else { return Now::default() };
    let all: Vec<(&str, &str)> = text.lines().filter_map(|line| line.split_once(':')).collect();
    let active = all.iter().filter(|(_, state)| *state == "activated").map(|(id, _)| id.to_string()).collect();
    // An empty answer says nothing about our profiles.
    let known = (!all.is_empty()).then(|| all.iter().map(|(id, _)| id.to_string()).collect());
    Now { active, known, approved: None }
}

pub fn opener(url: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command
}

/// True if the user asked their desktop for fewer animations.
pub fn less_motion() -> bool {
    run("gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"]).is_ok_and(|s| s.trim() == "false")
}

pub fn notify(title: &str, text: &str) {
    let _ = run("notify-send", &["-a", "Onramp", "-i", "onramp", "--", title, text]);
}

const DESKTOP: &str = "\
[Desktop Entry]
Type=Application
Name=Onramp
Comment=Join school and work wifi that uses certificates
Exec={exe} open %u
Icon=onramp
Terminal=false
Categories=Network;
MimeType=x-scheme-handler/arubadp;
StartupWMClass=onramp
";

const SERVICE: &str = "\
[Unit]
Description=Renew wifi certificates that are due

[Service]
Type=oneshot
ExecStart={exe} renew --if-due
TimeoutStartSec=30min
";

const TIMER: &str = "\
[Unit]
Description=Check wifi certificates daily

[Timer]
OnCalendar=*-*-* 18:00
RandomizedDelaySec=1h
Persistent=true

[Install]
WantedBy=timers.target
";

fn autostart() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("autostart/onramp-tray.desktop")
}

/// Starts the icon at every login, or stops doing so.
pub fn tray_at_login(on: bool) -> Result<()> {
    if !on {
        let _ = fs::remove_file(autostart());
        return Ok(());
    }
    let text = format!("[Desktop Entry]\nType=Application\nName=Onramp icon\nExec={} tray\nIcon=onramp\nNoDisplay=true\n", quoted(&installed()?));
    fs::create_dir_all(autostart().parent().unwrap()).and_then(|_| fs::write(autostart(), text)).context("Couldn't add the icon at login")
}

/// Why the icon can't be seen, if it can't.
pub fn tray_problem() -> Option<&'static str> {
    let ask = ["call", "--session", "--dest", "org.freedesktop.DBus", "--object-path", "/org/freedesktop/DBus", "--method",
        "org.freedesktop.DBus.NameHasOwner", "org.kde.StatusNotifierWatcher"];
    run("gdbus", &ask).is_ok_and(|s| s.contains("false")).then_some("Your desktop doesn't show such icons yet. On GNOME, install the AppIndicator extension.")
}

/// GNOME's bar is always dark and its icons are plain white. Elsewhere the panel can be any color.
pub fn plain_tray_icon() -> bool {
    env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.contains("GNOME"))
}

/// Differs when a connection came or went. Reads a few small files, so it costs next to nothing.
pub fn wifi_stamp() -> String {
    let links = fs::read_dir("/sys/class/net").into_iter().flatten().flatten();
    let mut all: Vec<String> = links
        .filter(|l| l.path().join("wireless").exists())
        .filter_map(|l| fs::read_to_string(l.path().join("carrier_changes")).ok())
        .collect();
    all.sort();
    all.concat()
}

/// Copies from a package manager are updated by it.
pub fn updates_itself(exe: &Path) -> bool {
    exe == home().join(".local/bin/onramp")
}

pub fn updated(_: &Path) -> Result<()> {
    Ok(())
}

/// xdg-mime overlooks programs whose path is in quotes, so only quote when there's no other way.
fn quoted(exe: &Path) -> String {
    let exe = exe.to_string_lossy();
    if exe.contains(char::is_whitespace) { format!("\"{exe}\"") } else { exe.into_owned() }
}

/// Where Onramp lives once set up.
pub fn installed() -> Result<PathBuf> {
    let current = env::current_exe().context("Couldn't find Onramp's own file")?;
    Ok(if current.starts_with("/usr") { current } else { home().join(".local/bin/onramp") })
}

/// Puts Onramp in the app menu, makes it open sign-in links, and schedules the daily check. Only touches this user.
pub fn setup(target: &Path) -> Result<()> {
    let exe = quoted(target);
    let put = |path: PathBuf, text: &str| -> Result<()> {
        fs::create_dir_all(path.parent().unwrap())
            .and_then(|_| write_whole(&path, text.replace("{exe}", &exe).as_bytes(), 0o644))
            .context(&format!("Couldn't write {}", path.display()))
    };
    let data = xdg("XDG_DATA_HOME", ".local/share");
    let units = xdg("XDG_CONFIG_HOME", ".config").join("systemd/user");
    put(data.join("applications/onramp.desktop"), DESKTOP)?;
    put(data.join("icons/hicolor/scalable/apps/onramp.svg"), include_str!("../../ui/icon.svg"))?;
    let _ = run("update-desktop-database", &[&data.join("applications").to_string_lossy()]);
    // Servers often lack this tool. They still need the daily check.
    let links = run("xdg-mime", &["default", "onramp.desktop", "x-scheme-handler/arubadp"]).map(drop);
    if !Path::new("/run/systemd/system").exists() {
        // Without systemd, the icon and the window start the daily check.
        return links;
    }
    put(units.join("onramp.service"), SERVICE)?;
    put(units.join("onramp.timer"), TIMER)?;
    run("systemctl", &["--user", "daemon-reload"])?;
    run("systemctl", &["--user", "enable", "--now", "onramp.timer"]).and(links)
}

pub fn unsetup() -> Result<()> {
    let _ = run("systemctl", &["--user", "disable", "--now", "onramp.timer"]);
    let data = xdg("XDG_DATA_HOME", ".local/share");
    let units = xdg("XDG_CONFIG_HOME", ".config").join("systemd/user");
    for path in [
        data.join("applications/onramp.desktop"),
        data.join("icons/hicolor/scalable/apps/onramp.svg"),
        units.join("onramp.service"),
        units.join("onramp.timer"),
        home().join(".local/bin/onramp"),
    ] {
        let _ = fs::remove_file(path);
    }
    let _ = run("systemctl", &["--user", "daemon-reload"]);
    Ok(())
}
