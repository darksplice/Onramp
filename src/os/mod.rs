//! Everything that differs between operating systems.

use crate::{crypto::Identity, error::{Context, Result, fail}, store::{Files, Network}};
use std::time::{Duration, Instant};

pub trait Wifi {
    /// Checks that this computer can use a certificate, before the server makes one. Windows also asks the user to trust
    /// the server's CA here. `all` are the networks already added.
    fn prepare(&self, _network: &mut Network, _all: &[Network], _ca_der: &[u8]) -> Result<()> {
        Ok(())
    }
    /// Creates the wifi profile, or switches the existing one to the new certificate without disconnecting.
    /// Doing it twice must end the same as doing it once.
    fn apply(&self, network: &mut Network, files: &Files, identity: &Identity, ca_der: &[u8]) -> Result<()>;
    fn remove(&self, network: &Network, all: &[Network]) -> Result<()>;
}

/// What the system says about its wifi profiles, asked once for all networks.
#[derive(Default)]
pub struct Now {
    pub active: Vec<String>,
    /// All profiles, if the system tells.
    pub known: Option<Vec<String>>,
    /// The profiles the user approved (macOS only).
    pub approved: Option<String>,
}

/// What's wrong with a network, for the window and the icon to put into words.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    Unfinished,
    ClockBehind,
    /// Someone removed the profile outside of Onramp.
    Removed,
    /// The user hasn't approved the profile yet (macOS only).
    Unapproved,
    Expired,
    /// Days left.
    Soon(i64),
}

impl Now {
    pub fn connected(&self, network: &Network) -> bool {
        self.active.contains(&network.profile)
    }

    pub fn problem(&self, network: &Network, now: i64) -> Option<Problem> {
        if network.unfinished() {
            Some(Problem::Unfinished)
        } else if network.clock_is_wrong(now) {
            Some(Problem::ClockBehind)
        } else if self.known.as_ref().is_some_and(|all| !all.contains(&network.profile)) {
            Some(Problem::Removed)
        } else if self.approved.as_ref().is_some_and(|all| !all.contains(&network.cert_ref)) {
            Some(Problem::Unapproved)
        } else {
            match network.days_left(now) {
                ..0 => Some(Problem::Expired),
                days @ 0..14 => Some(Problem::Soon(days)),
                _ => None,
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(any(windows, target_os = "macos", test))]
pub mod profiles;

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The reverse of `hex`. Skips what isn't hex.
pub fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2).filter_map(|i| u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
}

/// 32 or more hex digits as an ID in the usual form. 8 marks it as made up by an app.
#[cfg(any(not(windows), test))]
pub fn uuid(h: &str) -> String {
    format!("{}-{}-8{}-8{}-{}", &h[..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32])
}

/// Starts a program without waiting for it.
pub fn launch(program: &str, args: &[&str]) -> Result<()> {
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Its own group, so closing the terminal we were started from doesn't close it too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().context(&format!("Couldn't run {program}"))?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Runs a program and returns what it printed. A program that hangs is stopped, so it can't take us with it.
pub fn run(program: &str, args: &[&str]) -> Result<String> {
    let mut command = std::process::Command::new(program);
    command.args(args);
    finish(command, Duration::from_secs(20))
}

pub fn finish(mut command: std::process::Command, limit: Duration) -> Result<String> {
    use std::{io::Read, process::Stdio, sync::mpsc, thread};
    let program = command.get_program().to_string_lossy().into_owned();
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000); // no console window
    let mut child = command.spawn().context(&format!("Couldn't run {program}"))?;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let (send, text) = mpsc::channel();
        thread::spawn(move || {
            let mut all = vec![];
            let _ = pipe.map(|mut p| p.read_to_end(&mut all));
            let _ = send.send(String::from_utf8_lossy(&all).into_owned());
        });
        text
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as _));
    let err = read(child.stderr.take().map(|p| Box::new(p) as _));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().context(&format!("Couldn't run {program}"))? {
            break status;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            return fail(format!("{program} didn't answer."));
        }
        thread::sleep(Duration::from_millis(2));
    };
    // Something the program started may still hold the pipe open, so don't wait for that.
    let text = |pipe: mpsc::Receiver<String>| pipe.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    if status.success() { Ok(text(out)) } else { fail(format!("{program}: {}", text(err).trim())) }
}

/// Opens a page in the browser, and notices if there is none.
pub fn open_url(url: &str) -> Result<()> {
    let mut child = opener(url).spawn().context("Couldn't open your browser")?;
    for _ in 0..20 {
        match child.try_wait() {
            Ok(Some(status)) if !status.success() => return fail("Couldn't open your browser. Paste the link into it yourself."),
            Ok(Some(_)) => return Ok(()),
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    // It can stay open as long as the browser does.
    std::thread::spawn(move || child.wait());
    Ok(())
}
