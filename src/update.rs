//! Puts Onramp's program in place, at first and for updates.
//! Updates come from the project's release page. Only files signed with the maintainer's key are installed.

use crate::{error::{Context, Result, fail}, flow::Web, os, store::{Store, write_whole}};
use base64::prelude::*;
use ring::{digest, signature};
use serde::Deserialize;
use std::{collections::HashMap, env, fs, path::{Path, PathBuf}, process::Command, time::Duration};

/// Where releases live, such as https://github.com/owner/onramp/releases/latest/download. Builds without it never update.
const RELEASES: Option<&str> = option_env!("ONRAMP_RELEASES");
const KEY: &str = include_str!("../packaging/update-key.hex");
/// GitHub gives every build its own number. Builds made elsewhere have the one from Cargo.toml.
pub const VERSION: &str = match option_env!("ONRAMP_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
const MAX_SIZE: u64 = 64 * 1024 * 1024;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    files: HashMap<String, Download>,
}

#[derive(Deserialize)]
struct Download {
    name: String,
    sha256: String,
}

fn target() -> String {
    format!("{}-{}", env::consts::OS, env::consts::ARCH)
}

fn number(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

pub fn newer(version: &str, than: &str) -> bool {
    matches!((number(version), number(than)), (Some(new), Some(old)) if new > old)
}

/// The manifest, but only if the signature is right and it is newer than what's running.
fn check(manifest: &[u8], signature: &str, key: &[u8], current: &str) -> Result<Option<Manifest>> {
    let signature = BASE64_STANDARD.decode(signature.trim()).context("Unreadable update signature")?;
    if signature::UnparsedPublicKey::new(&signature::ED25519, key).verify(manifest, &signature).is_err() {
        return fail("The update isn't signed by Onramp's maintainer, so it was ignored.");
    }
    let manifest: Manifest = serde_json::from_slice(manifest).context("Unreadable update information")?;
    Ok(newer(&manifest.version, current).then_some(manifest))
}

fn check_file(data: &[u8], sha256: &str) -> Result<()> {
    if digest::digest(&digest::SHA256, data).as_ref() != os::unhex(sha256) {
        return fail("The update was damaged on the way, so it was ignored.");
    }
    Ok(())
}

/// Package managers do their own updates, and a copy run from elsewhere isn't ours to replace.
fn own_copy() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    // macOS says how it was started, which may be through a link that an update would replace.
    #[cfg(unix)]
    let exe = exe.canonicalize().ok()?;
    os::updates_itself(&exe).then_some(exe)
}

pub fn available() -> bool {
    RELEASES.is_some() && own_copy().is_some()
}

/// Installs a newer version if there is one, and returns its number. It takes effect at the next start.
pub fn install(store: &Store) -> Result<Option<String>> {
    let (Some(releases), Some(exe)) = (RELEASES, own_copy()) else { return Ok(None) };
    let web = Web::new();
    let manifest = web.fetch(&format!("{releases}/latest.json"), 64 * 1024)?;
    let signature = web.fetch(&format!("{releases}/latest.json.sig"), 1024)?;
    let installed = store.settings().installed.unwrap_or(VERSION.into());
    let current = if newer(&installed, VERSION) { &installed } else { VERSION };
    let Some(manifest) = check(&manifest, &String::from_utf8_lossy(&signature), &os::unhex(KEY), current)? else { return Ok(None) };
    let Some(file) = manifest.files.get(&target()) else { return Ok(None) };
    if file.name.contains(['/', '\\']) {
        return fail("Unreadable update information.");
    }
    let data = web.fetch(&format!("{releases}/{}", file.name), MAX_SIZE)?;
    check_file(&data, &file.sha256)?;
    put(&exe, &data)?;
    os::updated(&exe)?;
    store.change_settings(|s| s.installed = Some(manifest.version.clone()))?;
    Ok(Some(manifest.version))
}

/// Puts a program in place, but only once it has shown that it starts on this computer. Until then the old one stays.
pub fn put(exe: &Path, data: &[u8]) -> Result<()> {
    let new = exe.with_extension("new");
    fs::create_dir_all(exe.parent().unwrap_or(exe)).and_then(|_| write_whole(&new, data, 0o755)).context("Couldn't save the new version")?;
    let mut trial = Command::new(&new);
    trial.arg("help");
    let placed = os::finish(trial, Duration::from_secs(20))
        .or_else(|e| fail(format!("The new version doesn't start here, so the old one stays. {e}")))
        // macOS runs a file it doesn't recognize as a shell script, so a clean exit alone proves nothing.
        .and_then(|said| if said.contains("onramp") { Ok(()) } else { fail("The new version doesn't work here, so the old one stays.") })
        .and_then(|_| swap(&new, exe).context("Couldn't put the new version in place"));
    if placed.is_err() {
        let _ = fs::remove_file(&new);
    }
    placed
}

fn swap(new: &Path, exe: &Path) -> std::io::Result<()> {
    fs::rename(new, exe).or_else(|_| {
        // Windows can't replace a running program, only move it aside. The next update clears it.
        let old = exe.with_extension("old");
        let _ = fs::remove_file(&old);
        fs::rename(exe, &old)?;
        fs::rename(new, exe).inspect_err(|_| drop(fs::rename(&old, exe)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::{rand::SystemRandom, signature::{Ed25519KeyPair, KeyPair}};

    fn signed(json: &str) -> (Vec<u8>, String, Vec<u8>) {
        let key = Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap().as_ref()).unwrap();
        (json.into(), BASE64_STANDARD.encode(key.sign(json.as_bytes())), key.public_key().as_ref().into())
    }

    #[test]
    fn only_takes_newer_signed_versions() {
        let (json, signature, key) = signed(r#"{"version":"1.10.0","files":{}}"#);
        assert_eq!(check(&json, &signature, &key, "1.9.3").unwrap().unwrap().version, "1.10.0");
        assert!(check(&json, &signature, &key, "1.10.0").unwrap().is_none());
        assert!(check(&json, &signature, &key, "2.0.0").unwrap().is_none());
        let (_, _, stranger) = signed("");
        assert!(check(&json, &signature, &stranger, "1.0.0").is_err());
        assert!(check(br#"{"version":"9.0.0","files":{}}"#, &signature, &key, "1.0.0").is_err());
        assert_eq!(os::unhex(KEY).len(), 32);
    }

    #[test]
    fn refuses_damaged_files() {
        assert!(check_file(b"abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").is_ok());
        assert!(check_file(b"abd", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn only_puts_in_programs_that_start() {
        let folder = env::temp_dir().join(format!("onramp-update-{}", std::process::id()));
        let exe = folder.join("onramp");
        put(&exe, b"#!/bin/sh\necho onramp\n").unwrap();
        for broken in [&b"#!/bin/sh\necho onramp; exit 1\n"[..], b"#!/bin/sh\nexit 0\n", b"\x7fELF broken", b""] {
            assert!(put(&exe, broken).is_err());
            assert_eq!(fs::read(&exe).unwrap(), b"#!/bin/sh\necho onramp\n");
        }
        put(&exe, b"#!/bin/sh\necho onramp # newer\n").unwrap();
        assert!(fs::read(&exe).unwrap().ends_with(b"newer\n"));
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(folder).unwrap();
    }
}
