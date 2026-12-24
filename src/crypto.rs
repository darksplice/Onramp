use crate::error::{Context, Result, fail};
use base64::prelude::*;
use cms::{cert::CertificateChoices, content_info::ContentInfo, signed_data::SignedData};
use rcgen::{CertificateParams, DistinguishedName, KeyPair, PKCS_ECDSA_P384_SHA384, PublicKeyData};
use x509_cert::{Certificate, der::{Decode, DecodePem, Encode, EncodePem, pem::LineEnding}};

/// A new key and the certificate the server issued for it.
pub struct Identity {
    pub key_pem: String,
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub key_der: Vec<u8>,
    pub cert_pem: String,
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub cert_der: Vec<u8>,
    pub starts: i64,
    pub expires: i64,
}

pub fn new_key() -> Result<KeyPair> {
    KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).context("Couldn't create a key")
}

/// A base64 certificate request. The server replaces the name, so it says nothing about this computer.
pub fn request(key: &KeyPair) -> Result<String> {
    let mut params = CertificateParams::default();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(rcgen::DnType::CommonName, "Onramp");
    let csr = params.serialize_request(key).context("Couldn't create a certificate request")?;
    Ok(BASE64_STANDARD.encode(csr.der()))
}

/// Picks the certificate for `key` out of the server's base64 PKCS#7 reply.
pub fn accept(key: &KeyPair, reply: &str) -> Result<Identity> {
    let der: String = reply.split_whitespace().collect();
    let der = BASE64_STANDARD.decode(der).context("Unreadable certificate from the server")?;
    let signed: SignedData = ContentInfo::from_der(&der)
        .and_then(|info| info.content.decode_as())
        .context("Unreadable certificate from the server")?;
    for choice in signed.certificates.iter().flat_map(|set| set.0.iter()) {
        let CertificateChoices::Certificate(cert) = choice else { continue };
        let tbs = &cert.tbs_certificate;
        if tbs.subject_public_key_info.subject_public_key.raw_bytes() != key.der_bytes() {
            continue;
        }
        return Ok(Identity {
            key_pem: key.serialize_pem(),
            key_der: key.serialize_der(),
            cert_pem: cert.to_pem(LineEnding::LF).context("Unreadable certificate")?,
            cert_der: cert.to_der().context("Unreadable certificate")?,
            starts: tbs.validity.not_before.to_unix_duration().as_secs() as i64,
            expires: tbs.validity.not_after.to_unix_duration().as_secs() as i64,
        });
    }
    fail("The server sent a certificate that doesn't match this computer's key.")
}

/// Checks that the server's CA really is a certificate, and returns it as DER.
pub fn ca_der(pem: &str) -> Result<Vec<u8>> {
    Certificate::from_pem(pem.trim()).and_then(|c| c.to_der()).context("Unreadable CA certificate from the server")
}
