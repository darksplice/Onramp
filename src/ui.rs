use crate::{check_if_overdue, error::{Context, Error, Result, fail}, flow, link::{SignIn, check_url}, os::{self, Now, Problem}, setup, store::{self, Network, Store}, tray::{self, Watch}, update};
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel, Weak};
use std::{fs, panic::{AssertUnwindSafe, catch_unwind}, path::Path, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}, mpsc::{self, Sender}}, thread, time::{Duration, Instant}};

slint::include_modules!();

enum Job {
    Refresh,
    Setup,
    Tray,
    SignIn(String),
    Confirm,
    Renew(String),
    Remove(String),
    Connect(String),
    Update,
}

/// What the user still has to agree to: first the link, then the network it turned out to be for.
#[derive(Clone)]
enum Asked {
    Link(SignIn),
    Network(Box<Network>),
}

type Pending = Arc<Mutex<Option<Asked>>>;

/// Held by whoever waits for sign-ins: the window, or `onramp add` in a terminal. A second start leaves the link in the inbox.
pub const LOCK: &str = "window.lock";
pub const INBOX: &str = "pending-link";

pub fn run(link: Option<String>) -> Result<()> {
    let store = Store::open(os::data_dir())?;
    let inbox = store.root.join(INBOX);
    let lock = fs::File::create(store.root.join(LOCK)).context("Couldn't create a lock file")?;
    if store::taken(&lock) && hand_over(&inbox, link.as_deref().unwrap_or_default(), &lock)? {
        return Ok(());
    }

    // Asking the system takes about as long as making the window, so do both at once.
    let (answer, first_look) = mpsc::channel();
    thread::spawn(move || answer.send(os::look()));
    // Ties the window to its menu entry and icon.
    let _ = slint::set_xdg_app_id("onramp");
    let window = AppWindow::new().context("Couldn't open a window")?;
    window.set_version(update::VERSION.into());
    window.set_can_update(update::available());
    window.set_can_connect(cfg!(not(target_os = "macos")));
    show_settings(&window, &store);

    let system = first_look.recv_timeout(Duration::from_millis(60)).ok();
    let rows = rows(&store, system.as_ref());
    window.set_networks(ModelRc::new(VecModel::from(rows)));

    let (jobs, queue) = mpsc::channel();
    let pending = Pending::default();
    let (worker_store, asked, weak) = (store.clone(), pending.clone(), window.as_weak());
    let closed = Arc::new(AtomicBool::new(false));
    let unseen = closed.clone();
    let worker = thread::spawn(move || {
        for job in queue {
            if let Some(text) = work(&worker_store, job, &asked, &weak) && unseen.load(Relaxed) {
                os::notify("Onramp", &text);
            }
        }
    });
    if system.is_none() {
        let _ = jobs.send(Job::Refresh);
    }
    let _ = jobs.send(Job::Setup);
    check_if_overdue(&store);
    let weak = window.as_weak();
    thread::spawn(move || {
        if os::less_motion() {
            let _ = weak.upgrade_in_event_loop(|window| window.global::<Theme>().set_motion(0.0));
        }
    });

    connect_buttons(&window, &store, &jobs, &pending);
    #[cfg(target_os = "macos")]
    let link = link.or_else(os::opened_link);
    let mut last = link.or_else(|| recent(&inbox));
    receive(&window, &pending, last.clone());
    let _ = fs::remove_file(&inbox);

    let (weak, mut waiting) = (window.as_weak(), None);
    let links = Timer::default();
    links.start(TimerMode::Repeated, Duration::from_millis(250), move || {
        let Some(window) = weak.upgrade() else { return };
        if let Some(link) = incoming(&inbox) {
            come_forward(&window);
            // The browser may send the same link again while it's being used. Opening Onramp again sends an empty one.
            let again = window.get_busy() && pending.lock().unwrap().is_some() && last.as_ref() == Some(&link);
            if !link.is_empty() && !again {
                last = Some(link.clone());
                waiting = Some(link);
            }
        }
        // A link that arrives during other work waits its turn.
        if !window.get_busy() {
            receive(&window, &pending, waiting.take());
        }
    });
    let (mut watch, refresh, weak) = (Watch::default(), jobs.clone(), window.as_weak());
    watch.changed(&store);
    let changes = Timer::default();
    changes.start(TimerMode::Repeated, Duration::from_secs(3), move || {
        if watch.changed(&store) {
            // A terminal may have changed them, and the next switch here saves all three.
            if let Some(window) = weak.upgrade() {
                show_settings(&window, &store);
            }
            let _ = refresh.send(Job::Refresh);
        }
    });

    window.window().on_close_requested(move || {
        closed.store(true, Relaxed);
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    let shown = window.show().and_then(|_| slint::run_event_loop_until_quit()).context("The window closed unexpectedly");
    // Closing the window doesn't cut off work in progress. A new window may open meanwhile.
    let _ = window.hide();
    let _ = lock.unlock();
    drop((links, changes, window, jobs));
    let _ = worker.join();
    shown
}

/// Gives the link to the window that's already open. False if that window is gone or stuck, so this one should open.
fn hand_over(inbox: &Path, link: &str, lock: &fs::File) -> Result<bool> {
    store::write_private(inbox, link.as_bytes())?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(4) {
        thread::sleep(Duration::from_millis(50));
        if !inbox.exists() {
            return Ok(true);
        }
        if !store::taken(lock) {
            break;
        }
    }
    Ok(false)
}

/// A sign-in that an earlier window never got to.
fn recent(inbox: &Path) -> Option<String> {
    let age = fs::metadata(inbox).ok()?.modified().ok()?.elapsed().ok()?;
    fs::read_to_string(inbox).ok().filter(|_| age < Duration::from_secs(900))
}

fn incoming(inbox: &Path) -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Some(link) = os::opened_link() {
        return Some(link);
    }
    let text = fs::read_to_string(inbox).ok()?;
    fs::remove_file(inbox).ok()?;
    Some(text)
}

/// Wayland doesn't let a window raise itself, but a newly shown one appears in front.
fn come_forward(window: &AppWindow) {
    window.window().set_minimized(false);
    if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
        let _ = window.hide();
        let _ = window.show();
    }
}

fn connect_buttons(window: &AppWindow, store: &Store, jobs: &Sender<Job>, pending: &Pending) {
    // Every slow thing works the same: say what's happening, then leave it to the worker.
    let begin = {
        let (weak, jobs) = (window.as_weak(), jobs.clone());
        move |text: &str, job: Job| {
            if let Some(window) = weak.upgrade() {
                window.set_busy(true);
                say(&window, text, false);
                let _ = jobs.send(job);
            }
        }
    };
    let start = begin.clone();
    window.on_renew(move |id| start("Renewing...", Job::Renew(id.into())));
    let start = begin.clone();
    window.on_remove(move |id| start("Removing...", Job::Remove(id.into())));
    let start = begin.clone();
    window.on_connect(move |id| start("Connecting...", Job::Connect(id.into())));
    let start = begin.clone();
    window.on_update(move || start("Looking for an update...", Job::Update));
    let start = begin.clone();
    let weak = window.as_weak();
    window.on_add(move |text| match check_url(&text) {
        Ok(url) => start("Opening your browser...", Job::SignIn(url.into())),
        Err(e) => drop(weak.upgrade().map(|window| say(&window, &e.to_string(), true))),
    });
    let agreed = pending.clone();
    window.on_confirm(move || {
        let known = matches!(*agreed.lock().unwrap(), Some(Asked::Network(_)));
        begin(if known { "Setting up your wifi..." } else { "Signing in..." }, Job::Confirm);
    });
    let refused = pending.clone();
    window.on_cancel(move || drop(refused.lock().unwrap().take()));
    window.on_is_link(|text| check_url(&text).is_ok());

    let (weak, store, jobs) = (window.as_weak(), store.clone(), jobs.clone());
    window.on_settings_changed(move || {
        let Some(window) = weak.upgrade() else { return };
        let saved = store.change_settings(|s| {
            s.updates = window.get_updates();
            s.notifications = window.get_notifications();
            s.tray = window.get_tray();
        });
        match saved {
            Ok(()) => drop(jobs.send(Job::Tray)),
            Err(e) => say(&window, &e.to_string(), true),
        }
    });
}

fn show_settings(window: &AppWindow, store: &Store) {
    let settings = store.settings();
    window.set_updates(settings.updates);
    window.set_notifications(settings.notifications);
    window.set_tray(settings.tray);
}

fn say(window: &AppWindow, text: &str, problem: bool) {
    window.set_problem(problem);
    window.set_status(text.into());
}

/// Shows who the link is from. Nothing is sent until the user agrees.
fn receive(window: &AppWindow, pending: &Pending, link: Option<String>) {
    let Some(link) = link.filter(|l| !l.is_empty()) else { return };
    // The page already asks about a network. Its link is used up, so another one, or the same one twice, must not replace it.
    if matches!(*pending.lock().unwrap(), Some(Asked::Network(_))) {
        return say(window, "You're already signed in. To use another account, cancel this and sign in again.", false);
    }
    match SignIn::parse(&link) {
        Ok(sign_in) => {
            window.set_confirm_host(sign_in.host().into());
            window.set_confirm_ssid("".into());
            say(window, "", false);
            window.set_page(Page::Confirm);
            pending.lock().unwrap().replace(Asked::Link(sign_in));
        }
        Err(e) => say(window, &e.to_string(), true),
    }
}

/// Runs everything slow, one job at a time, away from the window. Returns what the user should know.
fn work(store: &Store, job: Job, pending: &Pending, window: &Weak<AppWindow>) -> Option<String> {
    if let Job::Setup | Job::Tray = job {
        let done = if let Job::Setup = job { setup(store, false) } else { tray::apply(store) };
        let icon_problem = os::tray_problem().unwrap_or_default();
        let _ = window.upgrade_in_event_loop(move |window| {
            window.set_tray_problem(icon_problem.into());
            if let Err(e) = done {
                say(&window, &format!("Setup isn't complete: {e}"), true);
            }
        });
        return None;
    }
    let (quiet, stay) = (matches!(job, Job::Refresh), matches!(job, Job::Update | Job::SignIn(_)));
    let signing_in = matches!(job, Job::Confirm) && matches!(*pending.lock().unwrap(), Some(Asked::Link(_)));
    // A bug in one job must not take the window down with it.
    let result = catch_unwind(AssertUnwindSafe(|| perform(store, job, pending))).unwrap_or_else(|_| fail("Something went wrong inside Onramp. Please try again."));
    // Once signed in, the page asks about the network. If only the connection failed, the link is still good for another try.
    let stay = stay || signing_in && result.as_ref().err().is_none_or(Error::passes);
    let found = match &*pending.lock().unwrap() {
        Some(Asked::Network(n)) => Some((n.ssid.clone(), about(n))),
        _ => None,
    };
    let rows = rows(store, Some(&os::look()));
    let (text, problem) = result.map_or_else(|e| (e.to_string(), true), |text| (text, false));
    let told = text.clone();
    let _ = window.upgrade_in_event_loop(move |window| {
        show(&window, rows);
        if quiet {
            return;
        }
        window.set_busy(false);
        say(&window, &text, problem);
        if let Some((ssid, about)) = found {
            window.set_confirm_ssid(ssid.into());
            window.set_confirm_about(about.into());
        }
        if !stay {
            window.invoke_cancel();
            window.set_page(Page::List);
        }
    });
    (!told.is_empty()).then_some(told)
}

fn perform(store: &Store, job: Job, pending: &Pending) -> Result<String> {
    let get = |id: &str| store.get(id).map_or_else(|| fail("That network is already gone."), Ok);
    match job {
        Job::Refresh | Job::Setup | Job::Tray => Ok(String::new()),
        Job::SignIn(url) => {
            // The page can only come back to us if the link handler is in place, but other parts of the setup may have failed.
            let done = setup(store, true);
            os::open_url(&url)?;
            done.or_else(|e| fail(format!("Sign in in your browser. Setup isn't complete, so it may not get back to Onramp: {e}")))?;
            Ok("Sign in in your browser. If it asks, say you already have the app, then let it open Onramp.".into())
        }
        Job::Confirm => {
            let asked = pending.lock().unwrap().clone();
            match asked {
                Some(Asked::Link(link)) => {
                    let network = flow::sign_in(&flow::Web::new(), &link)?;
                    pending.lock().unwrap().replace(Asked::Network(network.into()));
                    Ok(String::new())
                }
                Some(Asked::Network(network)) => flow::enroll(&flow::Web::new(), store, &os::System, *network).map(|n| ready(&n)),
                None => Ok(String::new()),
            }
        }
        Job::Renew(id) => {
            let network = get(&id)?;
            match flow::renew(&flow::Web::new(), store, &os::System, &network) {
                Err(Error::SignInAgain) if !network.portal.is_empty() => {
                    os::open_url(&network.portal)?;
                    fail("The server wants you to sign in again. The page is open in your browser.")
                }
                result => result.map(|n| ready(&n)),
            }
        }
        Job::Connect(id) => get(&id).and_then(|n| os::connect(&n)),
        Job::Remove(id) => get(&id).and_then(|n| flow::remove(store, &os::System, &n).map(|_| format!("{} removed.", n.ssid))),
        Job::Update => update::install(store).map(|new| match new {
            Some(version) => format!("Updated to {version}. It starts the next time you open Onramp."),
            None => "You have the newest version.".into(),
        }),
    }
}

fn ready(n: &Network) -> String {
    let next = if cfg!(target_os = "macos") {
        "Approve the profile in System Settings to finish."
    } else {
        "If it doesn't connect by itself, pick it in your wifi menu."
    };
    format!("{} is ready, good until {}. {next}", n.ssid, flow::show_date(n.expires))
}

/// Changes only the cards that differ, so the others stay put while one slides in or out.
fn show(window: &AppWindow, new: Vec<Row>) {
    let model = window.get_networks();
    let Some(cards) = model.as_any().downcast_ref::<VecModel<Row>>() else { return };
    for (i, old) in cards.iter().enumerate() {
        if !new.iter().any(|row| row.id == old.id) {
            cards.set_row_data(i, Row { leaving: true, ..old });
        }
    }
    let mut at = 0;
    for row in new {
        match cards.iter().position(|card| card.id == row.id) {
            Some(i) => {
                if cards.row_data(i).as_ref() != Some(&row) {
                    cards.set_row_data(i, row);
                }
                at = i + 1;
            }
            None => {
                cards.insert(at, Row { entering: true, ..row });
                at += 1;
            }
        }
    }
    let after = |wait: u64, change: fn(&VecModel<Row>)| {
        let model = model.clone();
        Timer::single_shot(Duration::from_millis(wait), move || {
            if let Some(cards) = model.as_any().downcast_ref() {
                change(cards);
            }
        });
    };
    after(20, |cards| {
        for (i, card) in cards.iter().enumerate().filter(|(_, card)| card.entering) {
            cards.set_row_data(i, Row { entering: false, ..card });
        }
    });
    after(300, |cards| {
        for i in (0..cards.row_count()).rev().filter(|i| cards.row_data(*i).is_some_and(|card| card.leaving)) {
            cards.remove(i);
        }
    });
}

/// Whose network it is, and which account.
pub fn about(n: &Network) -> String {
    [n.organization.as_str(), &n.username].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub fn rows(store: &Store, system: Option<&Now>) -> Vec<Row> {
    store.list().iter().map(|n| row(n, flow::now(), system)).collect()
}

fn row(n: &Network, now: i64, system: Option<&Now>) -> Row {
    let days = n.days_left(now);
    let date = flow::show_date(n.expires);
    let connected = system.is_some_and(|s| s.connected(n));
    let problem = system.unwrap_or(&Now::default()).problem(n, now);
    let until = match problem {
        Some(Problem::Unfinished) => "You're signed in, but setting it up didn't finish.".into(),
        Some(Problem::ClockBehind) => "Your computer's clock is behind, so this wifi won't work. Fix the date and time.".into(),
        Some(Problem::Removed) => "Its wifi profile was removed from your system. Renew puts it back.".into(),
        Some(Problem::Unapproved) => "Approve it in System Settings to finish. If it isn't there anymore, renew it.".into(),
        Some(Problem::Expired) => format!("Expired {date}"),
        Some(Problem::Soon(0)) => format!("Good until {date} (today)"),
        Some(Problem::Soon(1)) => format!("Good until {date} (1 day left)"),
        Some(Problem::Soon(_)) | None => format!("Good until {date} ({days} days left)"),
    };
    Row {
        id: n.id.as_str().into(),
        ssid: n.ssid.as_str().into(),
        about: about(n).into(),
        until: until.into(),
        portal: n.portal.as_str().into(),
        connected,
        can_connect: system.is_some() && !connected && !matches!(problem, Some(Problem::Unfinished | Problem::Removed)) && days >= 0,
        unfinished: n.unfinished(),
        problem: problem.is_some(),
        entering: false,
        leaving: false,
    }
}
