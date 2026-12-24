//! Links come from outside (any web page can open an `arubadp:` link), so nothing in them is trusted.

use crate::error::{Context, Result, fail};
use base64::{Engine, alphabet, engine};
use serde::Deserialize;
use url::Url;

const DOMAIN: &str = ".arubanetworks.com";
const MAX_LINK: usize = 16 * 1024;

/// Accepts only https on the standard port of an Aruba server.
pub fn check_url(text: &str) -> Result<Url> {
    let url = Url::parse(text.trim()).context("That isn't a valid link")?;
    let host = url.host_str().unwrap_or_default();
    let ok = url.scheme() == "https"
        && host.ends_with(DOMAIN)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if !ok {
        return fail(format!("Only https links to {} are supported.", &DOMAIN[1..]));
    }
    Ok(url)
}

/// What the portal hands over after the user signed in.
#[derive(Deserialize, Clone)]
pub struct SignIn {
    pub token: String,
    pub config_endpoint: String,
}

impl SignIn {
    pub fn parse(link: &str) -> Result<SignIn> {
        if link.len() > MAX_LINK {
            return fail("That sign-in link is too long.");
        }
        let Some(("arubadp", rest)) = link.trim().split_once(':') else {
            return fail("That isn't a sign-in link.");
        };
        let Some((_, data)) = rest.split_once("data=") else {
            return fail("That sign-in link is missing its data.");
        };
        let data = data.split('&').next().unwrap_or_default();
        let data = percent_encoding::percent_decode_str(data).decode_utf8().context("Unreadable sign-in link")?;
        let data = data.trim().replace('-', "+").replace('_', "/");
        let lenient = engine::GeneralPurposeConfig::new()
            .with_decode_padding_mode(engine::DecodePaddingMode::Indifferent);
        let json = engine::GeneralPurpose::new(&alphabet::STANDARD, lenient)
            .decode(data)
            .or_else(|_| fail("Unreadable sign-in link. Sign in again to get a new one."))?;
        let sign_in: SignIn = serde_json::from_slice(&json).context("Unreadable sign-in link")?;
        check_url(&sign_in.config_endpoint)?;
        if sign_in.token.is_empty() || !sign_in.token.bytes().all(|b| b.is_ascii_graphic()) {
            return fail("That sign-in link has no usable token.");
        }
        Ok(sign_in)
    }

    pub fn host(&self) -> String {
        Url::parse(&self.config_endpoint).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::prelude::*;

    fn link(json: &str) -> String {
        let data = BASE64_STANDARD.encode(json).replace('=', "%3D").replace('+', "%2B");
        format!("arubadp:/provision?data={data}")
    }

    #[test]
    fn reads_a_portal_link() {
        let s = SignIn::parse(&link(r#"{"token":"CBT1.a.b","config_endpoint":"https://x.central.arubanetworks.com/c"}"#)).unwrap();
        assert_eq!((s.token.as_str(), s.host().as_str()), ("CBT1.a.b", "x.central.arubanetworks.com"));
    }

    #[test]
    fn rejects_hostile_links() {
        for url in [
            "http://x.arubanetworks.com/c",
            "https://evil.com/c",
            "https://evilarubanetworks.com/c",
            "https://x.arubanetworks.com.evil.com/c",
            "https://x.arubanetworks.com@evil.com/c",
            "https://x.arubanetworks.com:8443/c",
            "file:///etc/passwd",
        ] {
            assert!(SignIn::parse(&link(&format!(r#"{{"token":"t","config_endpoint":"{url}"}}"#))).is_err(), "{url}");
        }
        let good = "https://x.arubanetworks.com/c";
        assert!(SignIn::parse(&link(&format!(r#"{{"token":"a\r\nX-Evil: 1","config_endpoint":"{good}"}}"#))).is_err());
        for bad in ["", "arubadp:", "arubadp:/provision?data=%%%", "https://x.arubanetworks.com", &"a".repeat(20_000)] {
            assert!(SignIn::parse(bad).is_err());
        }
    }
}
