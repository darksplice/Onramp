//! The key goes into the user's Windows certificate store, where programs can use it but not copy it.

use super::{Now, Wifi, finish, hex, profiles::*, run, unhex};
use crate::{crypto::Identity, error::{Context, Result, fail}, store::{Files, Network}};
use std::{env, ffi::c_void, fs, path::{Path, PathBuf}, process::Command, ptr::{null, null_mut}, thread, time::Duration};
use windows_sys::{Win32::{Foundation::{ERROR_ACCESS_DENIED, HANDLE}, NetworkManagement::WiFi::*, Security::Cryptography::*}, core::GUID};

pub struct System;

pub const KEEPS_FILES: bool = false;

fn local() -> PathBuf {
    env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default()
}

pub fn data_dir() -> PathBuf {
    local().join("Onramp")
}

/// A tool that comes with Windows. By name alone, Windows would first look next to Onramp, which can be the Downloads folder.
fn tool(name: &str) -> String {
    format!(r"{}\System32\{name}", env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
}

fn reg(args: &[&str]) -> Result<()> {
    run(&tool("reg.exe"), args).map(drop)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn system_error(what: &str) -> crate::error::Error {
    crate::error::Error::Other(format!("{what}: {}", std::io::Error::last_os_error()))
}

struct CertStore(HCERTSTORE);

impl CertStore {
    fn open(name: &str) -> Result<CertStore> {
        let store = unsafe { CertOpenSystemStoreW(0, wide(name).as_ptr()) };
        if store.is_null() { Err(system_error("Couldn't open the certificate store")) } else { Ok(CertStore(store)) }
    }

    /// Calls `action` with the certificate that has this SHA-1 thumbprint. `action` takes ownership of it.
    fn find(&self, thumbprint: &str) -> *mut CERT_CONTEXT {
        let mut hash = unhex(thumbprint);
        let blob = CRYPT_INTEGER_BLOB { cbData: hash.len() as u32, pbData: hash.as_mut_ptr() };
        let find = &blob as *const _ as *const c_void;
        unsafe { CertFindCertificateInStore(self.0, X509_ASN_ENCODING, 0, CERT_FIND_SHA1_HASH, find, null()) }
    }
}

impl Drop for CertStore {
    fn drop(&mut self) {
        unsafe { CertCloseStore(self.0, 0) };
    }
}

fn thumbprint(der: &[u8]) -> String {
    hex(ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, der).as_ref())
}

fn import(identity: &Identity) -> Result<()> {
    let password = random_hex()?;
    let mut data = pkcs12(identity, &password)?;
    let blob = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_mut_ptr() };
    let temporary = unsafe { PFXImportCertStore(&blob, wide(&password).as_ptr(), CRYPT_USER_KEYSET | PKCS12_ALWAYS_CNG_KSP) };
    if temporary.is_null() {
        return Err(system_error("Windows didn't accept the certificate"));
    }
    let temporary = CertStore(temporary);
    let cert = temporary.find(&thumbprint(&identity.cert_der));
    if cert.is_null() {
        return fail("Windows lost the certificate while importing it.");
    }
    let mine = CertStore::open("MY")?;
    let added = unsafe { CertAddCertificateContextToStore(mine.0, cert, CERT_STORE_ADD_REPLACE_EXISTING, null_mut()) };
    let result = if added == 0 { Err(system_error("Couldn't save the certificate")) } else { Ok(()) };
    unsafe { CertFreeCertificateContext(cert) };
    result
}

/// Deletes a certificate, and its key if it has one here. False if it's still there, such as when the user said no.
fn forget(store: &str, thumbprint: &str) -> bool {
    let Ok(store) = CertStore::open(store) else { return false };
    let cert = store.find(thumbprint);
    if thumbprint.is_empty() || cert.is_null() {
        return true;
    }
    unsafe {
        let (mut key, mut spec, mut must_free) = (0, 0, 0);
        let flags = CRYPT_ACQUIRE_ONLY_NCRYPT_KEY_FLAG | CRYPT_ACQUIRE_SILENT_FLAG;
        if CryptAcquireCertificatePrivateKey(cert, flags, null(), &mut key, &mut spec, &mut must_free) != 0 {
            NCryptDeleteKey(key, 0);
        }
        CertDeleteCertificateFromStore(cert) != 0
    }
}

/// Windows only trusts a wifi server whose CA is in the user's root store. It asks the user once when adding it.
/// True if it wasn't there before.
fn trust(ca_der: &[u8]) -> Result<bool> {
    let root = CertStore::open("ROOT")?;
    let known = root.find(&thumbprint(ca_der));
    if !known.is_null() {
        unsafe { CertFreeCertificateContext(known) };
        return Ok(false);
    }
    let added = unsafe {
        CertAddEncodedCertificateToStore(root.0, X509_ASN_ENCODING, ca_der.as_ptr(), ca_der.len() as u32, CERT_STORE_ADD_USE_EXISTING, null_mut())
    };
    if added == 0 {
        return fail("Windows needs your OK to trust the network's certificate. Try again and choose Yes.");
    }
    Ok(true)
}

struct Wlan {
    handle: HANDLE,
    adapters: Vec<GUID>,
}

impl Wlan {
    fn open() -> Result<Wlan> {
        let (mut version, mut handle, mut list) = (0, null_mut(), null_mut());
        unsafe {
            if WlanOpenHandle(2, null(), &mut version, &mut handle) != 0 {
                return fail("Windows' wifi service isn't running.");
            }
            let mut wlan = Wlan { handle, adapters: vec![] };
            if WlanEnumInterfaces(handle, null(), &mut list) == 0 {
                let first = &raw const (*list).InterfaceInfo as *const WLAN_INTERFACE_INFO;
                wlan.adapters = (0..(*list).dwNumberOfItems as usize).map(|i| (*first.add(i)).InterfaceGuid).collect();
                WlanFreeMemory(list as _);
            }
            if wlan.adapters.is_empty() { fail("This computer has no wifi adapter.") } else { Ok(wlan) }
        }
    }

    /// `T` has to be what Windows answers `what` with. The error is Windows' code.
    unsafe fn ask<T: Copy>(&self, adapter: &GUID, what: WLAN_INTF_OPCODE) -> std::result::Result<T, u32> {
        let (mut size, mut data) = (0, null_mut());
        unsafe {
            match WlanQueryInterface(self.handle, adapter, what, null(), &mut size, &mut data, null_mut()) {
                0 => {
                    let answer = *(data as *const T);
                    WlanFreeMemory(data);
                    Ok(answer)
                }
                code => Err(code),
            }
        }
    }

    /// The profile an adapter is connected with. Windows 11 says so only if the user allows Onramp to know the location.
    fn current(&self, adapter: &GUID) -> std::result::Result<Option<String>, u32> {
        let now: WLAN_CONNECTION_ATTRIBUTES = unsafe { self.ask(adapter, wlan_intf_opcode_current_connection)? };
        let name = String::from_utf16_lossy(&now.strProfileName);
        Ok((now.isState == wlan_interface_state_connected).then(|| name.split('\0').next().unwrap_or_default().to_string()))
    }
}

impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.handle, null()) };
    }
}

fn check(code: u32, what: &str) -> Result<()> {
    if code == 0 { Ok(()) } else { fail(format!("{what}: {}", std::io::Error::from_raw_os_error(code as i32))) }
}

/// The ID keeps two accounts on the same wifi apart.
fn profile(network: &Network) -> String {
    format!("{} (Onramp {})", network.ssid, &network.id[..4])
}

impl Wifi for System {
    fn prepare(&self, network: &mut Network, all: &[Network], ca_der: &[u8]) -> Result<()> {
        Wlan::open()?;
        let ca = thumbprint(ca_der);
        // A CA that something else added isn't Onramp's to remove.
        let ours = trust(ca_der)? || all.iter().any(|n| n.trusted.contains(&ca));
        // After a school changes its CA, the old one stays in the list until the network goes. The profile may still use it.
        if ours && !network.trusted.contains(&ca) {
            network.trusted.push(ca);
        }
        Ok(())
    }

    fn apply(&self, network: &mut Network, _: &Files, identity: &Identity, ca_der: &[u8]) -> Result<()> {
        let wlan = Wlan::open()?;
        // shortcut: a crash between here and saving the record leaves an unused certificate in the user's store, harmless until it expires.
        import(identity)?;
        let cert = thumbprint(&identity.cert_der);
        let name = profile(network);
        let profile = wide(&windows_profile(&name, network, &thumbprint(ca_der)));
        let user = wide(&windows_user(network, &cert));
        let mut switched = false;
        let mut set = |adapter: &GUID| -> Result<()> {
            let mut reason = 0;
            unsafe {
                check(WlanSetProfile(wlan.handle, adapter, WLAN_PROFILE_USER, profile.as_ptr(), null(), 1, null(), &mut reason), "Couldn't save the wifi profile")?;
                switched = true;
                check(WlanSetProfileEapXmlUserData(wlan.handle, adapter, wide(&name).as_ptr(), 0, user.as_ptr(), null()), "Couldn't set the wifi certificate")
            }
        };
        if let Err(e) = wlan.adapters.iter().try_for_each(&mut set) {
            // With several adapters, one may already use the new certificate and another the old one, so then both stay.
            if !switched {
                forget("MY", &cert);
            }
            return Err(e);
        }
        if network.cert_ref != cert {
            forget("MY", &network.cert_ref);
        }
        network.profile = name;
        network.cert_ref = cert;
        Ok(())
    }

    fn remove(&self, network: &Network, all: &[Network]) -> Result<()> {
        // Windows asks about this, so it comes first: after a no, the network is still listed and can be removed again.
        if !network.trusted_only_here(all).into_iter().all(|ca| forget("ROOT", ca)) {
            return fail("Windows needs your OK to stop trusting the network's certificate. Try again and choose Yes.");
        }
        if let Ok(wlan) = Wlan::open() {
            for adapter in &wlan.adapters {
                unsafe { WlanDeleteProfile(wlan.handle, adapter, wide(&profile(network)).as_ptr(), null()) };
            }
        }
        forget("MY", &network.cert_ref);
        Ok(())
    }
}

pub fn connect(network: &Network) -> Result<String> {
    let wlan = Wlan::open()?;
    let name = wide(&network.profile);
    let how = WLAN_CONNECTION_PARAMETERS {
        wlanConnectionMode: wlan_connection_mode_profile,
        strProfile: name.as_ptr(),
        pDot11Ssid: null_mut(),
        pDesiredBssidList: null_mut(),
        dot11BssType: dot11_BSS_type_infrastructure,
        dwFlags: 0,
    };
    let adapter = &wlan.adapters[0];
    check(unsafe { WlanConnect(wlan.handle, adapter, &how, null()) }, "Couldn't connect")?;
    // Windows connects in the background, so watch for the result.
    for tries in 0..60 {
        thread::sleep(Duration::from_millis(250));
        match wlan.current(adapter) {
            Ok(Some(name)) if name == network.profile => return Ok(format!("Connected to {}.", network.ssid)),
            // Now it only says whether there is a connection. In the first seconds that can still be the old one.
            Err(ERROR_ACCESS_DENIED) if tries > 12 && unsafe { wlan.ask::<WLAN_INTERFACE_STATE>(adapter, wlan_intf_opcode_interface_state) } == Ok(wlan_interface_state_connected) => {
                return Ok("You're connected, but Windows only tells Onramp to which wifi if you allow location access. Your wifi menu shows it.".into());
            }
            _ => {}
        }
    }
    fail(format!("Couldn't connect to {}. Check that you're in range.", network.ssid))
}

pub fn look() -> Now {
    let Ok(wlan) = Wlan::open() else { return Now::default() };
    Now { active: wlan.adapters.iter().filter_map(|adapter| wlan.current(adapter).ok()?).collect(), ..Default::default() }
}

pub fn opener(url: &str) -> Command {
    let mut command = Command::new(tool("rundll32.exe"));
    command.args(["url.dll,FileProtocolHandler", url]);
    command
}

/// True if "Animation effects" is off in the Windows settings.
pub fn less_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut on as *mut i32 as _, 0) != 0 && on == 0 }
}

/// Values travel as environment variables, so they can't be read as commands.
fn powershell(script: &str, values: &[(&str, &str)]) -> Result<()> {
    let mut command = Command::new(tool(r"WindowsPowerShell\v1.0\powershell.exe"));
    command.args(["-NoProfile", "-NonInteractive", "-Command", script]).envs(values.iter().copied());
    finish(command, Duration::from_secs(30)).map(drop)
}

pub fn notify(title: &str, text: &str) {
    let script = "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
        $n = New-Object Windows.Forms.NotifyIcon; $n.Icon = [Drawing.SystemIcons]::Information; $n.Visible = $true; \
        $n.ShowBalloonTip(10000, $env:ONRAMP_TITLE, $env:ONRAMP_TEXT, 'Info'); Start-Sleep 10; $n.Dispose()";
    let _ = powershell(script, &[("ONRAMP_TITLE", title), ("ONRAMP_TEXT", text)]);
}

fn shortcut() -> PathBuf {
    env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join(r"Microsoft\Windows\Start Menu\Programs\Onramp.lnk")
}

pub fn updates_itself(exe: &Path) -> bool {
    exe == local().join(r"Programs\Onramp\onramp.exe")
}

pub fn updated(_: &Path) -> Result<()> {
    Ok(())
}

pub fn installed() -> Result<PathBuf> {
    Ok(local().join(r"Programs\Onramp\onramp.exe"))
}

const LOGIN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

pub fn tray_at_login(on: bool) -> Result<()> {
    if !on {
        let _ = reg(&["delete", LOGIN, "/v", "Onramp", "/f"]);
        return Ok(());
    }
    let command = format!("\"{}\" tray", installed()?.display());
    reg(&["add", LOGIN, "/v", "Onramp", "/d", &command, "/f"])
}

pub fn tray_problem() -> Option<&'static str> {
    None
}

pub fn plain_tray_icon() -> bool {
    false
}

/// Asking Windows is cheap, so just look again every half minute.
pub fn wifi_stamp() -> String {
    (crate::flow::now() / 30).to_string()
}

/// Task names are shared by everyone on the computer.
fn task() -> String {
    format!("Onramp {}", env::var("USERNAME").unwrap_or_default())
}

const SCHEME: &str = r"HKCU\Software\Classes\arubadp";

/// Start menu, link handler and daily check, for this user only.
pub fn setup(target: &Path) -> Result<()> {
    let exe = target.to_string_lossy();
    let command = format!("\"{exe}\" open \"%1\"");
    reg(&["add", SCHEME, "/ve", "/d", "URL:Wifi sign-in", "/f"])?;
    reg(&["add", SCHEME, "/v", "URL Protocol", "/d", "", "/f"])?;
    reg(&["add", &format!(r"{SCHEME}\shell\open\command"), "/ve", "/d", &command, "/f"])?;
    if !shortcut().exists() {
        let script = "$s = (New-Object -ComObject WScript.Shell).CreateShortcut($env:ONRAMP_LINK); $s.TargetPath = $env:ONRAMP_EXE; $s.Save()";
        powershell(script, &[("ONRAMP_LINK", &shortcut().to_string_lossy()), ("ONRAMP_EXE", &exe)])?;
    }
    let file = data_dir().join("task.xml");
    let text = fill(include_str!("windows-task.xml"), &[("exe", &exe)]);
    let utf16: Vec<u8> = [0xFEFF].into_iter().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    fs::write(&file, utf16).context("Couldn't write the daily check")?;
    let result = run(&tool("schtasks.exe"), &["/Create", "/TN", &task(), "/XML", &file.to_string_lossy(), "/F"]);
    let _ = fs::remove_file(file);
    result.map(drop)
}

pub fn unsetup() -> Result<()> {
    let _ = run(&tool("schtasks.exe"), &["/Delete", "/TN", &task(), "/F"]);
    let _ = reg(&["delete", SCHEME, "/f"]);
    let _ = fs::remove_file(shortcut());
    let folder = local().join(r"Programs\Onramp");
    if fs::remove_dir_all(&folder).is_err() {
        println!("You can now delete {}", folder.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_and_forgets_a_certificate() {
        let key = crate::crypto::new_key().unwrap();
        let cert = rcgen::CertificateParams::default().self_signed(&key).unwrap();
        let identity = Identity { key_pem: String::new(), key_der: key.serialize_der(), cert_pem: String::new(), cert_der: cert.der().to_vec(), starts: 0, expires: 0 };
        let id = thumbprint(&identity.cert_der);
        import(&identity).unwrap();
        let mine = CertStore::open("MY").unwrap();
        let found = mine.find(&id);
        assert!(!found.is_null());
        unsafe { CertFreeCertificateContext(found) };
        assert!(forget("MY", &id));
        assert!(CertStore::open("MY").unwrap().find(&id).is_null());
    }
}
