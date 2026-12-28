#![cfg_attr(windows, windows_subsystem = "windows")]

mod crypto;
mod error;
mod flow;
mod link;
mod os;
mod store;
mod terminal;
#[cfg(test)]
mod tests;
mod tray;
mod ui;
mod update;

use error::{Context, Error, Result, fail};
use std::{fs, panic::{AssertUnwindSafe, catch_unwind}, thread, time::Duration};
use store::{Network, Store};

const HELP: &str = "\
onramp                     open the window
onramp add <link>          add a network with your school or company's link,
                           or the arubadp: link you get after signing in
onramp list                show your networks
onramp renew [name]        renew one network, or all of them
onramp renew --if-due      renew only what is due (the daily check runs this)
onramp connect <name>      switch to a network now
onramp remove <name>       remove a network and its wifi profile
onramp share <name>        show the link others at the same place can add
onramp settings            show the settings
onramp settings <name> on|off
onramp update              install a newer version if there is one
onramp tray                show the icon in the top bar (starts by itself at login)
onramp setup | uninstall   add or remove the menu entry, link handler, icon and daily check
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        [] | ["open"] => ui::run(None).inspect_err(|e| os::notify("Onramp couldn't open", &e.to_string())),
        ["open", link] => ui::run(Some(link.to_string())).inspect_err(|e| os::notify("Onramp couldn't open", &e.to_string())),
        ["tray"] => tray::run(),
        _ => {
            os_console();
            command(&args)
        }
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn os_console() {
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
}

fn command(args: &[&str]) -> Result<()> {
    if let ["help" | "--help" | "-h"] = args {
        print!("{HELP}");
        return Ok(());
    }
    let store = Store::open(os::data_dir())?;
    let get = |name: &str| terminal::find(store.list(), name);
    match *args {
        ["list"] => {
            terminal::list(&store);
            Ok(())
        }
        ["add", link] => terminal::add(&store, link),
        ["renew"] => renew(&store, store.list(), false),
        ["renew", "--if-due"] => {
            let _ = store::write_private(&store.root.join(CHECKED), b"");
            // After waking up, the system and the icon may both start this.
            let lock = fs::File::create(store.root.join("check.lock"));
            if lock.as_ref().is_ok_and(store::taken) {
                return Ok(());
            }
            // A bug in here must not keep the update that fixes it away.
            let result = catch_unwind(AssertUnwindSafe(|| {
                let (now, system) = (flow::now(), if MAC { os::look() } else { Default::default() });
                let due = store.list().into_iter().filter(|n| n.is_due(now) || system.problem(n, now) == Some(os::Problem::Unapproved)).collect();
                renew(&store, due, true)
            }))
            .unwrap_or_else(|_| fail("Something went wrong inside Onramp."));
            // The certificates go first. Right after waking up there may be no connection yet, so this gets a few tries too.
            // Together with the waits in `renew` that normally stays under the 30 minutes the system allows.
            let mut waits = [30, 60, 120, 240].into_iter();
            while store.settings().updates && let Err(e) = update(&store) {
                let Some(wait) = waits.next().filter(|_| e.passes()) else {
                    eprintln!("{e}");
                    break;
                };
                thread::sleep(Duration::from_secs(wait));
            }
            result
        }
        ["renew", name] => renew(&store, vec![get(name)?], false),
        ["update"] => update(&store),
        ["connect", name] => os::connect(&get(name)?).map(|said| println!("{said}")),
        ["remove", name] => {
            let network = get(name)?;
            flow::remove(&store, &os::System, &network)?;
            println!("{} removed.", network.ssid);
            Ok(())
        }
        ["share", name] => {
            let link = get(name)?.portal;
            if link.is_empty() {
                return fail("There's no link to share for this network.");
            }
            println!("{link}");
            Ok(())
        }
        ["settings"] => terminal::settings(&store, None),
        ["settings", name, value @ ("on" | "off")] => terminal::settings(&store, Some((name, value))),
        ["setup"] => setup(&store, true),
        ["uninstall"] => {
            // The icon closes by itself when it sees this.
            store.change_settings(|s| s.tray = false)?;
            tray::apply(&store)?;
            let _ = fs::remove_file(store.root.join(SET_UP));
            if !store.list().is_empty() {
                println!("Your networks keep working until their certificates run out. To remove them too, download and open Onramp again, remove them there, then uninstall.");
            }
            os::unsetup()
        }
        _ => fail(HELP),
    }
}

fn update(store: &Store) -> Result<()> {
    match update::install(store)? {
        Some(version) => println!("Updated to {version}."),
        None => println!("No update needed."),
    }
    Ok(())
}

/// macOS has the user approve every renewal, so the daily check can only remind them there.
const MAC: bool = cfg!(target_os = "macos");
const CHECKED: &str = "checked";
const SET_UP: &str = "set-up";

fn older_than(store: &Store, file: &str, hours: u64) -> bool {
    let changed = fs::metadata(store.root.join(file)).and_then(|m| m.modified());
    !changed.is_ok_and(|t| t.elapsed().is_ok_and(|age| age < Duration::from_secs(hours * 3600)))
}

/// The system starts the daily check. If it stopped doing that, the icon and the window step in.
pub fn check_if_overdue(store: &Store) {
    if older_than(store, CHECKED, 26) && let Ok(exe) = os::installed() {
        let _ = os::launch(&exe.to_string_lossy(), &["renew", "--if-due"]);
    }
}

/// Puts the program, menu entry, link handler, daily check and icon in place.
/// That starts a dozen system tools, so unless `always` it's only done once a day or when this copy is new.
pub fn setup(store: &Store, always: bool) -> Result<()> {
    let current = std::env::current_exe().context("Couldn't find Onramp's own file")?;
    let target = os::installed()?;
    // Starting an old download must not undo an update.
    let keep = target.exists() && store.settings().installed.is_some_and(|v| update::newer(&v, update::VERSION));
    if current != target && !keep {
        let data = fs::read(&current).context("Couldn't read Onramp's own file")?;
        if fs::read(&target).ok().as_ref() != Some(&data) {
            update::put(&target, &data)?;
            store.change_settings(|s| s.installed = Some(update::VERSION.into()))?;
        }
    }
    let version = format!("{} {}", update::VERSION, target.display());
    let same = fs::read_to_string(store.root.join(SET_UP)).is_ok_and(|v| v == version);
    if same && !always && !older_than(store, SET_UP, 24) {
        return tray::start(store);
    }
    // The icon is a separate thing, so it's tried even if the rest failed.
    os::setup(&target).and(tray::apply(store))?;
    store::write_private(&store.root.join(SET_UP), version.as_bytes())
}

/// The daily check runs unseen, often just after waking up. So it waits for a connection and reports with notifications.
fn renew(store: &Store, mut todo: Vec<Network>, daily: bool) -> Result<()> {
    let web = flow::Web::new();
    let notify = daily && store.settings().notifications;
    let mut waits = if daily { vec![480, 240, 120, 60, 30] } else { vec![] };
    let mut failed = 0;
    while !todo.is_empty() {
        let wait = waits.pop();
        let mut again = vec![];
        for n in todo {
            let result = if daily && MAC {
                let button = if n.unfinished() { "Finish" } else { "Renew" };
                fail(format!("Open Onramp and click {button}, then approve the profile in System Settings."))
            } else {
                flow::renew(&web, store, &os::System, &n)
            };
            match result {
                Ok(new) => {
                    let text = format!("Good until {}.", flow::show_date(new.expires));
                    println!("{} renewed. {text}", new.ssid);
                    if notify {
                        os::notify(&format!("{} wifi certificate renewed", new.ssid), &text);
                    }
                }
                Err(e) if e.passes() && wait.is_some() => again.push(n),
                Err(e) => {
                    failed += 1;
                    eprintln!("{}: {e}", n.ssid);
                    let now = flow::now();
                    if notify && let Some(state) = warning(&n, now, &e) {
                        os::notify(&format!("{} wifi: {state}", n.ssid), &e.to_string());
                        let _ = store.change(&n.id, |n| n.warned = now);
                    }
                }
            }
        }
        todo = again;
        if !todo.is_empty() {
            thread::sleep(Duration::from_secs(wait.unwrap_or(0)));
        }
    }
    if failed > 0 { fail(format!("{failed} not renewed.")) } else { Ok(()) }
}

/// What the daily check says about a network it couldn't renew, if it's time to say something.
fn warning(n: &Network, now: i64, e: &Error) -> Option<String> {
    let days = n.days_left(now).max(0);
    if n.unfinished() {
        n.should_warn(now).then(|| "not set up yet".into())
    } else if !n.is_due(now) {
        // It was renewed, but the user didn't approve it. The certificate still in use may run out any day.
        Some("not approved yet".into())
    } else {
        // Being offline for a day is normal, unless time is running out.
        (n.should_warn(now) && (!e.passes() || days < 30)).then(|| format!("{days} days left"))
    }
}
