//! The wifi profile files Windows and macOS want. They are built the same on every system, so the tests can check them anywhere.

use super::hex;
use crate::{crypto::Identity, error::{Context, Result}, store::Network};
use p12_keystore::{Certificate, EncryptionAlgorithm, KeyStore, KeyStoreEntry, MacAlgorithm, PrivateKeyChain};

/// The key and certificate as one password-protected file, the only form Windows and macOS import.
/// They don't agree on newer ciphers, so it uses the old one. It only exists for the moment of importing.
pub fn pkcs12(identity: &Identity, password: &str) -> Result<Vec<u8>> {
    let cert = Certificate::from_der(&identity.cert_der).context("Unreadable certificate")?;
    let mut store = KeyStore::new();
    store.add_entry("onramp", KeyStoreEntry::PrivateKeyChain(PrivateKeyChain::new(&identity.key_der, [1], [cert])));
    store
        .writer(password)
        .encryption_algorithm(EncryptionAlgorithm::PbeWithShaAnd3KeyTripleDesCbc)
        .mac_algorithm(MacAlgorithm::HmacSha1)
        .write()
        .context("Couldn't package the certificate")
}

pub fn random_hex() -> Result<String> {
    let bytes: [u8; 16] = ring::rand::generate(&ring::rand::SystemRandom::new()).context("No randomness available")?.expose();
    Ok(hex(&bytes))
}

/// Fills in a template in one pass. The server chooses some of the values, so they are all escaped.
pub fn fill(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some((before, (name, after))) = rest.split_once('{').and_then(|(b, a)| Some((b, a.split_once('}')?))) {
        out += before;
        let value = values.iter().find(|(n, _)| *n == name).map(|(_, value)| *value).expect(name);
        for c in value.chars().filter(|c| !c.is_control()) {
            match c {
                '&' => out += "&amp;",
                '<' => out += "&lt;",
                '>' => out += "&gt;",
                '"' => out += "&quot;",
                c => out.push(c),
            }
        }
        rest = after;
    }
    out + rest
}

#[cfg(any(windows, test))]
fn spaced(hash: &str) -> String {
    hash.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join(" ")
}

#[cfg(any(windows, test))]
pub fn windows_profile(name: &str, network: &Network, ca: &str) -> String {
    let values = [("name", name), ("ssid_hex", &hex(network.ssid.as_bytes())), ("server", &network.server_name), ("ca", &spaced(ca))];
    fill(include_str!("windows-profile.xml"), &values)
}

/// Names the exact certificate to use, so several networks never mix theirs up.
#[cfg(any(windows, test))]
pub fn windows_user(network: &Network, cert: &str) -> String {
    fill(include_str!("windows-user.xml"), &[("identity", &network.identity), ("cert", &spaced(cert))])
}

#[cfg(any(target_os = "macos", test))]
pub fn macos_profile(network: &Network, identity: &Identity, ca_der: &[u8], id: &str) -> Result<String> {
    use base64::prelude::*;
    let password = random_hex()?;
    let new_id = || random_hex().map(|h| super::uuid(&h).to_uppercase());
    Ok(fill(include_str!("macos-profile.xml"), &[
        ("identifier", &format!("onramp.{}", network.id)),
        ("profile", id),
        ("ca_id", &new_id()?),
        ("cert_id", &new_id()?),
        ("wifi_id", &new_id()?),
        ("ca", &BASE64_STANDARD.encode(ca_der)),
        ("cert", &BASE64_STANDARD.encode(pkcs12(identity, &password)?)),
        ("password", &password),
        ("ssid", &network.ssid),
        ("organization", &network.organization),
        ("identity", &network.identity),
        ("server", &network.server_name),
    ]))
}
