//! The icon in the top bar (Linux), taskbar (Windows) or menu bar (macOS).

use crate::{check_if_overdue, error::{Context, Result}, flow, os::{self, Now, Problem}, store::{Network, Store, taken}, ui::{Tray, TrayNetwork}};
use slint::{ModelRc, VecModel};
use std::{fs::File, thread, time::{Duration, Instant, SystemTime}};

/// Makes the icon match the setting: at login, and right now. A running icon notices by itself when it's turned off.
pub fn apply(store: &Store) -> Result<()> {
    os::tray_at_login(store.settings().tray)?;
    start(store)
}

/// Brings the icon back if it should be there and isn't.
pub fn start(store: &Store) -> Result<()> {
    let running = File::open(store.root.join("tray.lock")).is_ok_and(|lock| taken(&lock));
    if store.settings().tray && !running {
        os::launch(&os::installed()?.to_string_lossy(), &["tray"])?;
    }
    Ok(())
}

/// Notices cheaply when there may be something new to show, so nobody has to ask the system all the time.
#[derive(Default)]
pub struct Watch {
    seen: Option<(Vec<SystemTime>, String, i64)>,
    until: Option<Instant>,
}

impl Watch {
    pub fn changed(&mut self, store: &Store) -> bool {
        // Certificates run out even when nothing else changes, so also look once an hour.
        let now = Some((store.stamp(), os::wifi_stamp(), flow::now() / 3600));
        if now != self.seen {
            // Joining a network takes a while, so keep looking for half a minute.
            (self.seen, self.until) = (now, Some(Instant::now() + Duration::from_secs(30)));
        }
        self.until.is_some_and(|until| Instant::now() < until)
    }
}

pub fn run() -> Result<()> {
    let store = Store::open(os::data_dir())?;
    let lock = File::create(store.root.join("tray.lock")).context("Couldn't create a lock file")?;
    if !store.settings().tray || taken(&lock) {
        return Ok(());
    }
    // An update moves this file aside, so remember where it was.
    let exe = os::installed()?.to_string_lossy().into_owned();
    let version = store.settings().installed;

    let tray = Tray::new().context("Couldn't show the icon")?;
    tray.set_plain(os::plain_tray_icon());
    let open = exe.clone();
    tray.on_open(move || drop(os::launch(&open, &["open"])));
    tray.on_quit(|| drop(slint::quit_event_loop()));
    let connector = store.clone();
    tray.on_connect(move |id| {
        let store = connector.clone();
        thread::spawn(move || {
            if let Some(network) = store.get(&id) && let Err(e) = os::connect(&network) {
                os::notify(&network.ssid, &e.to_string());
            }
        });
    });
    tray.show().context("Couldn't show the icon")?;
    #[cfg(target_os = "macos")]
    os::hide_from_dock();

    let (weak, mut watch, mut checked) = (tray.as_weak(), Watch::default(), 0);
    let timer = slint::Timer::default();
    let mut look = move || {
        #[cfg(target_os = "macos")]
        if let Some(link) = os::opened_link() {
            let _ = os::launch(&exe, &["open", &link][..if link.is_empty() { 1 } else { 2 }]);
        }
        if !watch.changed(&store) {
            return;
        }
        // Once an hour is enough, also when a full disk keeps the check from noting that it ran.
        let hour = flow::now() / 3600;
        if checked != hour {
            checked = hour;
            check_if_overdue(&store);
        }
        let settings = store.settings();
        if settings.installed != version {
            // Let the updated program take over.
            let _ = lock.unlock();
            let _ = os::launch(&exe, &["tray"]);
        }
        if !settings.tray || settings.installed != version {
            let _ = slint::quit_event_loop();
            return;
        }
        let (weak, networks) = (weak.clone(), store.list());
        thread::spawn(move || {
            let system = os::look();
            let (rows, summary, alert) = describe(&networks, flow::now(), &system);
            let _ = weak.upgrade_in_event_loop(move |tray| {
                tray.set_networks(ModelRc::new(VecModel::from(rows)));
                tray.set_summary(summary.into());
                tray.set_alert(alert);
            });
        });
    };
    look();
    timer.start(slint::TimerMode::Repeated, Duration::from_secs(3), look);
    slint::run_event_loop_until_quit().context("The icon closed unexpectedly")
}

fn describe(networks: &[Network], now: i64, system: &Now) -> (Vec<TrayNetwork>, String, bool) {
    let mut summary = String::from("Onramp");
    let mut alert = false;
    let mut rows = vec![];
    for n in networks {
        let connected = system.connected(n);
        let problem = system.problem(n, now).map(|p| match p {
            Problem::Unfinished => "not set up yet".to_string(),
            Problem::ClockBehind => "clock is wrong".into(),
            Problem::Removed => "removed from your system".into(),
            Problem::Unapproved => "not approved yet".into(),
            Problem::Expired => "expired".into(),
            Problem::Soon(0) => "expires today".into(),
            Problem::Soon(1) => "1 day left".into(),
            Problem::Soon(days) => format!("{days} days left"),
        });
        alert |= problem.is_some();
        if connected {
            summary = format!("Connected to {}", n.ssid);
        }
        let action = if connected { "connected" } else { "connect" };
        let problem = problem.map(|p| format!(", {p}")).unwrap_or_default();
        rows.push(TrayNetwork { id: n.id.as_str().into(), title: format!("{}: {action}{problem}", n.ssid).into(), connected });
    }
    (rows, summary, alert)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_networks_and_warns_in_time() {
        let day = 86_400;
        let network = |ssid: &str, days: i64| Network { id: ssid.into(), ssid: ssid.into(), profile: ssid.into(), cert_ref: ssid.into(), expires: days * day, generation: 1, ..Default::default() };
        let system = Now { active: vec!["School".into()], ..Default::default() };
        let (rows, summary, alert) = describe(&[network("School", 300), network("Office", 100)], 0, &system);
        assert_eq!((rows[0].title.as_str(), rows[1].title.as_str()), ("School: connected", "Office: connect"));
        assert!(summary == "Connected to School" && !alert);
        let (rows, summary, alert) = describe(&[network("School", 1)], 0, &Now::default());
        assert_eq!((rows[0].title.as_str(), summary.as_str(), alert), ("School: connect, 1 day left", "Onramp", true));
        let (rows, _, alert) = describe(&[network("School", 300)], 0, &Now { known: Some(vec![]), ..Default::default() });
        assert_eq!((rows[0].title.as_str(), alert), ("School: connect, removed from your system", true));
        let (rows, _, alert) = describe(&[network("School", 300)], 0, &Now { approved: Some(String::new()), ..Default::default() });
        assert_eq!((rows[0].title.as_str(), alert), ("School: connect, not approved yet", true));
    }
}
