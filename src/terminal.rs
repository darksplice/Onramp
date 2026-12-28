//! What the window does, for people who'd rather type.

use crate::{error::{Context, Result, fail}, flow, link::{SignIn, check_url}, os, setup, store::{self, Network, Store}, tray, ui};
use std::{env, fs, io::{self, IsTerminal, Write}, thread, time::{Duration, Instant}};

const WAIT: Duration = Duration::from_secs(900);

/// `link` is the school's sign-in page, or the `arubadp:` link that page hands over.
pub fn add(store: &Store, link: &str) -> Result<()> {
    let pasted = link.starts_with("arubadp:");
    // Windows doesn't let a program with a window ask questions in a terminal, so there the window takes over.
    if cfg!(windows) {
        return if pasted { ui::run(Some(link.into())) } else { os::open_url(check_url(link)?.as_str()) };
    }
    let (page, mut sign_in) = if pasted { (None, Some(SignIn::parse(link)?)) } else { (Some(check_url(link)?), None) };
    // The browser can only hand the sign-in over once this is in place, and the daily check comes with it.
    if let Err(e) = setup(store, true) {
        eprintln!("Setup isn't complete: {e}");
    }
    if let Some(page) = page {
        sign_in = from_browser(store, page.as_str())?;
    }
    let Some(sign_in) = sign_in else { return Ok(()) };

    let web = flow::Web::new();
    let network = flow::sign_in(&web, &sign_in)?;
    println!("\n{}\n{}\n", paint("1", &network.ssid), ui::about(&network));
    println!("Only if this is your school or company, and your account.");
    if !yes("Set up this wifi?")? {
        println!("Nothing was set up.");
        return Ok(());
    }
    println!("Setting up your wifi...");
    let network = flow::enroll(&web, store, &os::System, network)?;
    println!("{}", paint("32", &format!("{} is ready, good until {}.", network.ssid, flow::show_date(network.expires))));
    // The server picks the wifi's name, so don't put it in a command that people copy.
    let next = if cfg!(target_os = "macos") { "Approve the profile in System Settings to finish." } else { "Not connected yet? Run onramp connect with its name." };
    println!("{next}");
    Ok(())
}

/// Opens the sign-in page and waits for what it hands over, the way an open window does.
/// Nothing if a window or another terminal was first, because then that one gets it.
fn from_browser(store: &Store, page: &str) -> Result<Option<SignIn>> {
    let inbox = store.root.join(ui::INBOX);
    let lock = fs::File::create(store.root.join(ui::LOCK)).context("Couldn't create a lock file")?;
    let elsewhere = store::taken(&lock);
    if !elsewhere {
        let _ = fs::remove_file(&inbox);
    }
    if let Err(e) = os::open_url(page) {
        eprintln!("{e}\n{page}");
    }
    if elsewhere {
        println!("Onramp is already open in a window or another terminal, so finish there.");
        return Ok(None);
    }
    println!("Sign in on the page in your browser.\nIf it asks, say you have the app and let it open Onramp.");
    let start = Instant::now();
    // A forgotten terminal mustn't catch a sign-in that's meant for the window later.
    while start.elapsed() < WAIT {
        thread::sleep(Duration::from_millis(250));
        let Ok(link) = fs::read_to_string(&inbox) else { continue };
        if link.is_empty() {
            // Someone opened Onramp itself. Its window appears once we let go of the lock, and gets the sign-in from then on.
            println!("Onramp's window is open now, so finish there.");
            return Ok(None);
        }
        fs::remove_file(&inbox).context("Couldn't take the sign-in link")?;
        match SignIn::parse(&link) {
            Ok(sign_in) => return Ok(Some(sign_in)),
            Err(e) => eprintln!("{e}"),
        }
    }
    fail("No sign-in came back within 15 minutes. Run it again when you're ready.")
}

fn yes(question: &str) -> Result<bool> {
    // What was typed while the browser was open can't be an answer to this.
    #[cfg(unix)]
    unsafe {
        libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH);
    }
    loop {
        print!("{question} [y/n] ");
        let _ = io::stdout().flush();
        let mut answer = String::new();
        if io::stdin().read_line(&mut answer).context("Couldn't read your answer")? == 0 {
            println!();
            return Ok(false);
        }
        match answer.trim().to_lowercase().as_str() {
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => {}
        }
    }
}

pub fn list(store: &Store) {
    let networks = ui::rows(store, Some(&os::look()));
    if networks.is_empty() {
        println!("No networks yet. To add one, run: onramp add <link>");
    }
    for (i, n) in networks.iter().enumerate() {
        let gap = if i > 0 { "\n" } else { "" };
        let connected = if n.connected { paint("32", "  Connected") } else { String::new() };
        let until = if n.problem { paint("31", &n.until) } else { n.until.to_string() };
        println!("{gap}{}  {}{connected}\n{}\n{until}", paint("1", &n.ssid), n.id, n.about);
    }
}

/// Finds a network by its name or ID.
pub fn find(networks: Vec<Network>, name: &str) -> Result<Network> {
    let mut found = networks.into_iter().filter(|n| n.id == name || n.ssid == name);
    match (found.next(), found.next()) {
        (Some(network), None) => Ok(network),
        (None, _) => fail("There's no network with that name or ID. Run: onramp list"),
        _ => fail("You have more than one network with that name. Use the ID that onramp list shows."),
    }
}

pub fn settings(store: &Store, change: Option<(&str, &str)>) -> Result<()> {
    if let Some((name, value)) = change {
        let on = value == "on";
        let set: fn(&mut store::Settings, bool) = match name {
            "notifications" => |s, on| s.notifications = on,
            "icon" => |s, on| s.tray = on,
            "updates" => |s, on| s.updates = on,
            _ => return fail("The settings are notifications, icon and updates."),
        };
        store.change_settings(|s| set(s, on))?;
        if name == "icon" {
            tray::apply(store)?;
        }
    }
    let s = store.settings();
    for (name, on, about) in [
        ("notifications", s.notifications, "Tells you when a certificate was renewed, or couldn't be."),
        ("icon", s.tray, "Shows your networks in the top bar and lets you switch."),
        ("updates", s.updates, "Checks once a day and installs new versions."),
    ] {
        println!("{name:<14} {:<4} {about}", if on { "on" } else { "off" });
    }
    Ok(())
}

/// Colors only when someone is looking, so scripts get plain text.
fn paint(color: &str, text: &str) -> String {
    let plain = cfg!(windows) || !io::stdout().is_terminal() || env::var_os("NO_COLOR").is_some();
    if plain { text.into() } else { format!("\x1b[{color}m{text}\x1b[0m") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_by_name_or_id_but_never_guesses() {
        let network = |id: &str, ssid: &str| Network { id: id.into(), ssid: ssid.into(), ..Default::default() };
        let all = || vec![network("a1", "School"), network("b2", "eduroam"), network("c3", "eduroam")];
        assert_eq!(find(all(), "School").unwrap().id, "a1");
        assert_eq!(find(all(), "c3").unwrap().id, "c3");
        assert!(find(all(), "eduroam").unwrap_err().to_string().contains("more than one"));
        assert!(find(all(), "school").is_err() && find(all(), "").is_err());
    }
}
