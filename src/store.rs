//! One folder per network: `network.json` plus its key and certificate files.
//! Every write can be cut off by a crash or an empty battery without losing what was there before.

use crate::error::{Context, Result, fail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{fs, io::Write, path::{Path, PathBuf}, thread, time::{Duration, Instant, SystemTime}};

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Network {
    pub id: String,
    pub ssid: String,
    pub organization: String,
    pub username: String,
    pub config_endpoint: String,
    /// Public page others can use to add the same network.
    pub portal: String,
    pub access_token: String,
    pub identity: String,
    pub server_name: String,
    /// When the certificate stops and starts being valid, by the server's clock.
    pub expires: i64,
    pub renewed: i64,
    pub refresh_at: i64,
    /// Which set of key files is in use. 0 until the first certificate arrives.
    pub generation: i64,
    /// The set before it. A live connection may still read it, so it stays until the next renewal.
    #[serde(default)]
    pub previous: i64,
    /// The operating system's names for what we installed.
    pub profile: String,
    pub cert_ref: String,
    /// The server's CAs that Onramp made the system trust for this (Windows only).
    #[serde(default)]
    pub trusted: Vec<String>,
    #[serde(default)]
    pub warned: i64,
}

const DAY: i64 = 86_400;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub updates: bool,
    pub notifications: bool,
    /// The icon in the top bar, taskbar or menu bar.
    pub tray: bool,
    /// The version last put in place. The icon restarts when it changes.
    pub installed: Option<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { updates: true, notifications: true, tray: true, installed: None }
    }
}

impl Network {
    /// The same school, wifi name and account is the same network; anything else is a separate one.
    pub fn make_id(config_endpoint: &str, ssid: &str, username: &str) -> String {
        let text = format!("{config_endpoint}\n{ssid}\n{username}");
        let hash = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
        hash.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Signed in, but something stopped it before the first certificate was in place.
    pub fn unfinished(&self) -> bool {
        self.generation == 0
    }

    pub fn days_left(&self, now: i64) -> i64 {
        (self.expires - now).div_euclid(DAY)
    }

    /// The certificate can't be from the future, so the computer's clock must be behind. Wifi fails until it's right.
    pub fn clock_is_wrong(&self, now: i64) -> bool {
        self.renewed > now
    }

    pub fn is_due(&self, now: i64) -> bool {
        // A refresh date the last renewal already covered would otherwise renew every day.
        let asked = self.refresh_at > self.renewed && now >= self.refresh_at;
        // 60 days early, or for short certificates when a third of their time is left.
        let early = (60 * DAY).min((self.expires - self.renewed) / 3);
        asked || self.expires - now < early
    }

    /// The CAs that no other network needs, so they can go together with this one.
    #[cfg(any(windows, test))]
    pub fn trusted_only_here(&self, all: &[Network]) -> Vec<&String> {
        self.trusted.iter().filter(|ca| !all.iter().any(|n| n.id != self.id && n.trusted.contains(ca))).collect()
    }

    /// Warn weekly, then daily for the last two weeks.
    pub fn should_warn(&self, now: i64) -> bool {
        let quiet = if self.days_left(now) >= 14 { 7 } else { 1 };
        now - self.warned >= quiet * DAY - 3600
    }
}

pub struct Files {
    pub key: PathBuf,
    pub cert: PathBuf,
    pub ca: PathBuf,
}

#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn open(root: PathBuf) -> Result<Store> {
        private_dir(&root.join("networks"))?;
        private_dir(&root)?;
        Ok(Store { root })
    }

    /// One change at a time, also between the window, the icon and the daily check. The system frees it if we die.
    pub fn lock(&self, name: &str) -> Result<fs::File> {
        let file = fs::File::create(self.root.join(name)).context("Couldn't create a lock file")?;
        let start = Instant::now();
        while taken(&file) {
            if start.elapsed() > Duration::from_secs(120) {
                return fail("Onramp is still busy with something else. Try again in a minute.");
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(file)
    }

    fn dir(&self, id: &str) -> PathBuf {
        self.root.join("networks").join(id)
    }

    pub fn settings(&self) -> Settings {
        load(&self.root.join("settings.json")).unwrap_or_default()
    }

    pub fn change_settings(&self, change: impl FnOnce(&mut Settings)) -> Result<()> {
        let _lock = self.lock("settings.lock")?;
        let mut settings = self.settings();
        change(&mut settings);
        save_twice(&self.root.join("settings.json"), &settings)
    }

    /// Changes whenever a network or setting is saved. Cheap enough to ask often.
    pub fn stamp(&self) -> Vec<SystemTime> {
        let saved = |path: PathBuf| fs::metadata(path).and_then(|m| m.modified()).ok();
        let networks = fs::read_dir(self.root.join("networks")).into_iter().flatten().flatten();
        let mut all: Vec<_> = networks.filter_map(|e| saved(e.path().join("network.json"))).collect();
        all.sort();
        all.extend(saved(self.root.join("settings.json")));
        all
    }

    pub fn list(&self) -> Vec<Network> {
        let networks = fs::read_dir(self.root.join("networks")).into_iter().flatten().flatten();
        let mut all: Vec<Network> = networks.filter_map(|e| load(&e.path().join("network.json"))).collect();
        all.sort_by(|a, b| (&a.ssid, &a.organization, &a.username).cmp(&(&b.ssid, &b.organization, &b.username)));
        all
    }

    pub fn get(&self, id: &str) -> Option<Network> {
        self.list().into_iter().find(|n| n.id == id)
    }

    pub fn files(&self, id: &str, generation: i64) -> Files {
        let file = |name: &str| self.dir(id).join(format!("{name}-{generation}.pem"));
        Files { key: file("key"), cert: file("cert"), ca: file("ca") }
    }

    pub fn write_files(&self, files: &Files, key: &str, cert: &str, ca: &str) -> Result<()> {
        write_private(&files.key, key.as_bytes())?;
        write_private(&files.cert, cert.as_bytes())?;
        write_private(&files.ca, ca.as_bytes())
    }

    pub fn save(&self, network: &Network) -> Result<()> {
        let dir = self.dir(&network.id);
        private_dir(&dir)?;
        save_twice(&dir.join("network.json"), network)
    }

    /// Changes one field of a network that something else may be changing too.
    pub fn change(&self, id: &str, change: impl FnOnce(&mut Network)) -> Result<()> {
        let _lock = self.lock("networks.lock")?;
        let Some(mut network) = self.get(id) else { return Ok(()) };
        change(&mut network);
        self.save(&network)
    }

    /// Clears out key files from before the previous set. Newer ones stay even if the record doesn't name them:
    /// after a crash, the wifi profile may be using them.
    pub fn tidy(&self, network: &Network) {
        for entry in fs::read_dir(self.dir(&network.id)).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let generation = name.strip_suffix(".pem").and_then(|n| n.rsplit_once('-')?.1.parse::<i64>().ok());
            if generation.is_some_and(|g| g < network.previous.max(1)) || name.ends_with(".tmp") {
                step();
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Moves the folder away first, so a network is never half deleted.
    pub fn delete(&self, id: &str) -> Result<()> {
        let bin = self.root.join("deleted");
        let _ = fs::remove_dir_all(&bin);
        step();
        fs::rename(self.dir(id), &bin).context("Couldn't delete the network's files")?;
        step();
        fs::remove_dir_all(&bin).context("Couldn't delete the network's files")
    }
}

/// Tries to lock the file, and tells whether someone else has it. Some network drives can't lock; then we go without.
pub fn taken(lock: &fs::File) -> bool {
    matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock))
}

fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).context("Couldn't create Onramp's folder")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).context("Couldn't protect Onramp's folder")?;
    }
    Ok(())
}

fn spare(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let read = |path: &Path| serde_json::from_slice(&fs::read(path).ok()?).ok();
    read(path).or_else(|| read(&spare(path)))
}

/// The second copy is for a damaged disk or file; `load` falls back to it.
fn save_twice<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let json = serde_json::to_vec_pretty(value).context("Couldn't save a file")?;
    write_private(path, &json)?;
    write_private(&spare(path), &json)
}

/// Readable only by this user. The file is either the old one or the complete new one, never something in between.
pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    write_whole(path, data, 0o600).context("Couldn't save a file")
}

pub fn write_whole(path: &Path, data: &[u8], mode: u32) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temp = path.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    #[cfg(not(unix))]
    let _ = mode;
    step();
    let mut file = options.open(&temp)?;
    let written = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    step();
    if let Err(e) = written.and_then(|_| fs::rename(&temp, path)) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    // Without this, a power cut could undo the rename.
    #[cfg(unix)]
    fs::File::open(path.parent().unwrap_or(path))?.sync_all()?;
    step();
    Ok(())
}

/// A place where the tests can cut the power.
#[cfg(not(test))]
fn step() {}
#[cfg(test)]
use crate::tests::step;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_schools_or_accounts_are_separate() {
        let id = Network::make_id;
        assert_ne!(id("https://a", "Wifi", "me"), id("https://b", "Wifi", "me"));
        assert_ne!(id("https://a", "Wifi", "me"), id("https://a", "Wifi", "you"));
        assert_eq!(id("https://a", "Wifi", "me"), id("https://a", "Wifi", "me"));
    }

    #[test]
    fn renews_on_the_servers_date_or_near_expiry() {
        let n = Network { expires: 365 * DAY, refresh_at: 180 * DAY, ..Default::default() };
        assert!(!n.is_due(179 * DAY));
        assert!(n.is_due(180 * DAY));
        let covered = Network { renewed: 181 * DAY, ..n.clone() };
        assert!(!covered.is_due(182 * DAY));
        assert!(covered.is_due(306 * DAY));
        let short = Network { expires: 45 * DAY, ..Default::default() };
        assert!(!short.is_due(29 * DAY) && short.is_due(31 * DAY));
        assert!(Network::default().is_due(DAY));
    }

    #[test]
    fn keeps_a_ca_that_another_network_needs() {
        let network = |id: &str, trusted: &[&str]| Network { id: id.into(), trusted: trusted.iter().map(|ca| ca.to_string()).collect(), ..Default::default() };
        // The school of a and b is moving from x to y, and only a has the new one yet.
        let all = [network("a", &["x", "y"]), network("b", &["x"]), network("c", &[])];
        assert_eq!(all[0].trusted_only_here(&all), ["y"]);
        assert!(all[1].trusted_only_here(&all).is_empty() && all[2].trusted_only_here(&all).is_empty());
        assert_eq!(all[1].trusted_only_here(&all[1..]), ["x"]);
    }

    #[test]
    fn notices_a_clock_that_is_behind() {
        let n = Network { renewed: 100 * DAY, ..Default::default() };
        assert!(n.clock_is_wrong(40 * DAY));
        assert!(!n.clock_is_wrong(100 * DAY) && !n.clock_is_wrong(101 * DAY));
    }

    #[test]
    fn warns_weekly_then_daily() {
        let n = Network { expires: 100 * DAY, warned: 50 * DAY, ..Default::default() };
        assert!(!n.should_warn(55 * DAY));
        assert!(n.should_warn(57 * DAY));
        let late = Network { warned: 90 * DAY, ..n };
        assert!(late.should_warn(91 * DAY));
    }
}
