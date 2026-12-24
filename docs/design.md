# Onramp: design (2026-12-18)

Independent, shareable desktop app that joins certificate wifi run on HPE Aruba Cloud Auth / Central NAC
(what schools use "HPE Aruba Networking Onboard" for) and keeps the certificates renewed.

## Why
HPE's Linux app is three ~10 MB programs, Qt 5 and an always-running root service (18 MB idle), is packaged only
for Ubuntu, and reports events, laptop model, kernel and raw machine ID. The goal is something faster, lighter,
without tracking, easy to add networks to, and legal to hand to others. So: written from scratch from observed
traffic and public standards. No HPE code, strings copied from its binaries, logos or names in branding.
Do not decompile HPE's app.

## Requirements
- Linux (Fedora, Arch, Ubuntu/Debian), macOS and Windows.
- A real app window, not a page in the browser.
- Several networks at once, each with its own certificate, key, account and renewal date.
- Adding a network is easy; added networks can be shared as a link.
- Automatic renewal. No tracking. Fast, low memory. Nothing resident except the optional top bar icon (`src/tray.rs`), which renewals do not depend on.

## Design choices
- Rust + Slint (software renderer, own controls, same look on every OS). One binary: no arguments opens the window;
  `onramp renew --if-due`, `list`, `add <link>`, `renew [id]`, `remove <id>`, `open <arubadp-url>` never load the UI.
- Never needs root/admin. Scheduled renewal: systemd user timer / launchd agent / Task Scheduler (per user).
- Dependencies kept few and audited (rustls with OS trust store, RustCrypto or rcgen for key+CSR).
- Out of scope: shared-password (MPSK) wifi, wired 802.1X, phones.
- Updates: every build of `main` becomes a release with a signed manifest. Installed copies check daily, which can be
  turned off, see `src/update.rs`. The signing key is the repository secret `ONRAMP_KEY`, so whoever can push to `main` can update everyone.
  A build without `ONRAMP_RELEASES` never updates.
- Look: the live lirs.dev style (dark, green, pills), own logo, nothing train-themed.

## When things fail (0.2.0)
The goal is to be as dependable as an embedded system. Nothing can promise that, but no single failure may cost the user their wifi:
- Any write can be cut off. Files are written whole beside the old one, synced and renamed (`store::write_whole`), and
  records have a spare copy. The tests cut the power at every step of adding, renewing and removing (`tests::step`).
- Order of a renewal: check that this computer can use a certificate, save the sign-in, get the certificate, write new key files, switch the profile, save the record,
  tidy up. Key files newer than the record are never deleted, because the profile may use them.
- Profile IDs follow from the network, so doing a step twice ends the same as doing it once.
- Every outside program and request has a time limit. The window, icon and daily check take turns through
  `networks.lock`, which the system frees if one dies.
- A second start takes over if the open window doesn't react within 4 seconds. A panic in one job doesn't close the window.
- The system runs the daily check. If it hasn't for 26 hours, the icon or window does.

## Behaviour
- Window: list of networks (SSID, organisation, account, good-until date, connected?), Renew, Remove, Share, and "+".
- "+": paste an enrollment link. Validate https and host under `.arubanetworks.com`.
  The default browser opens it, the user signs in and clicks "I already have the app"; the portal opens an
  `arubadp:` link, which the OS gives to Onramp. Single instance: a second launch hands the link to the open window.
  Schools share the server's host, so the host says little. After a first click Onramp signs in and shows the organisation,
  wifi name and account; only a second click saves anything. Being cut off between the two means signing in again.
- Share link: only the public enrollment URL (plus display name). Never tokens.
- Identify a network by organisation/config endpoint + SSID + account, so two accounts or two schools never collide,
  including two organisations with the same SSID. Store one directory per network, files 0600 / user-only ACL.
- Renew when the server's `refresh_at` passes or under 60 days remain (a third of its life for short certificates),
  whichever is first. macOS needs the user for every renewal, so there the daily check only reminds. On failure notify weekly,
  daily in the last 14 days. Skip quietly when offline. If the access token is rejected, say "sign in again".
- Renewal writes the new key+cert beside the old, updates the OS wifi profile IN PLACE, and only then drops the old
  ones. A failed renewal must leave the working wifi untouched. Never drop the current connection.
- Never touch wifi profiles Onramp did not create. If one for the same SSID exists, leave it, give ours higher
  priority and tell the user.
- Privacy: never call `events_endpoint`. Send no hostname, OS version, kernel, model, MAC or machine ID. If the server
  wants a device ID, use a random UUID generated per network and stored locally. User-Agent `Onramp/<version>`; only if
  the server refuses that, the minimum compatible form, documented in the README.
- Security: verify TLS always. Reject endpoints in server responses that are not https under the same parent domain as
  the config endpoint. Pin the EAP server check to `server_trust_ca` and the domain in `recommended_identity` (the school's RADIUS certificate has that as its DNS name; its CN is the SSID). Private keys never leave the
  device or appear in logs. Treat `arubadp:` links as hostile input (any web page can send one).
- README must say plainly: unofficial; account still tied to the cert; network still sees traffic; follow local rules.

## Server exchange (observed in a renewal)
All https. Start from `config_endpoint`; every other URL comes from its JSON, so hard-code none.
1. `arubadp:/provision?data=<percent-encoded base64 JSON {"token": "CBT1....", "config_endpoint": "https://..."}>`.
2. GET config_endpoint (302, follow; no auth) -> JSON: config_endpoint, est_endpoint, events_endpoint,
   passpoint_endpoint, reauth_url, token_endpoint, userinfo_endpoint, self_service_endpoint.
3. First sign-in only: POST token_endpoint, empty body, header `X-Cloudguest-Api-Key: <token from the link>`
   -> {"access_token": "CBT1..."}. Captured, with secrets removed, in `docs/first-signin.txt`.
4. GET userinfo_endpoint -> organization_name, username, display_name.
5. POST passpoint_endpoint, empty body -> organization_name, ssid, friendly_name, domain_name, realm,
   auth_method "eap_tls", recommended_identity (anonymous@realm), username, password null, server_trust_ca (PEM),
   est_endpoint, est_token, dual_wired_network, refresh_at (ISO 8601).
   Steps 4-5 authenticate with header `X-Cloudguest-Api-Key: <access token>` (starts "CBT1.", three parts, 194 chars).
6. EST, RFC 7030, at est_endpoint: GET `cacerts` (base64 PKCS#7), GET `csrattrs` (base64 DER: challengePassword OID,
   ecdsa-with-SHA384, EC P-384), POST `simpleenroll` with `Authorization: Bearer <est_token>`,
   `Content-Type: application/pkcs10`, base64 CSR -> base64 PKCS#7 certificate.
Certificate lifetime is one year. The server ignores the CSR subject and sets its own (HPE sends a fixed dummy CN).

## OS wifi
- Linux: NetworkManager over D-Bus or nmcli. EAP-TLS, identity = recommended_identity, ca-cert = server_trust_ca,
  domain-suffix-match = domain of recommended_identity, connection.permissions = this user. Works on Fedora, Arch, Ubuntu if NetworkManager
  runs; otherwise say so. SELinux enforcing on Fedora. The profile HPE's app makes is a working reference.
- Windows 10/11: private key and cert in CurrentUser\My (non-exportable), the CA in CurrentUser\Root (Windows trusts it for
  websites too, so it goes when the last network that uses it does), WLAN profile for the current user, `arubadp` under HKCU\Software\Classes.
- macOS 12+: a .mobileconfig with identity + CA + wifi payloads. Apple makes the user approve each install, so renewal
  there ends in a prompt; say so. URL scheme needs a real .app bundle (Apple Events).

## Testing limits
Only a Fedora laptop on the real network is available. Windows and macOS can be built and unit tested (CI or
cross-compile) but not tried on real wifi here; the README must label them untested until someone does.
Linux is built in Ubuntu 22.04, the oldest system it promises to work on. A release (`packaging/release.sh`) has
all systems or doesn't come out at all.
Don't run repeated real enrollments: each one issues a certificate at the school. Use the mock server in `e2e/`.
