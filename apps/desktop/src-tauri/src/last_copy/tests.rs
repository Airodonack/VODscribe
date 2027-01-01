//! A start while the last copy of the app is still ending (last_copy.rs).

#[cfg(any(target_os = "linux", windows))]
use super::*;

/// The app the plugin's names are for, on the test's bus.
#[cfg(target_os = "linux")]
const NAME: &str = "app.vodscribe.SingleInstance";

/// A session bus of the test's own.
#[cfg(target_os = "linux")]
struct Bus {
    daemon: std::process::Child,
    address: String,
}

#[cfg(target_os = "linux")]
impl Bus {
    /// None on a computer without dbus-daemon.
    fn start() -> Option<Bus> {
        use std::io::BufRead;
        let mut run = std::process::Command::new("dbus-daemon");
        run.args(["--session", "--nofork", "--print-address"]).stdout(std::process::Stdio::piped());
        let mut daemon = match run.spawn() {
            Ok(daemon) => daemon,
            Err(e) => {
                vodscribe_core::testkit::real::skipped(&format!("no dbus-daemon: {e}"));
                return None;
            }
        };
        let mut address = String::new();
        std::io::BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
        Some(Bus { daemon, address: address.trim().into() })
    }
}

#[cfg(target_os = "linux")]
impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// Set for the next copy's process (`next_beside_a_copy`).
#[cfg(target_os = "linux")]
const NEXT: &str = "VODSCRIBE_TEST_NEXT_COPY";

/// Starts the app (`one_copy`, the plugin itself) in a process of its own,
/// spec `spec` run again there, beside a copy that has the plugin's name on a
/// bus of the test's. That one hears the call and answers it, or (not
/// `answers`) goes from the bus without: how the next one's process ended,
/// and what it said. None on a computer without dbus-daemon.
#[cfg(target_os = "linux")]
fn next_beside_a_copy(spec: &str, answers: bool) -> Option<(std::process::ExitStatus, String)> {
    use gtk::gio;
    use gtk::glib::{self, ToVariant};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    let bus = Bus::start()?;
    let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
    let last = gio::DBusConnection::for_address_sync(&bus.address, flags, None, gio::Cancellable::NONE).unwrap();
    let node = gio::DBusNodeInfo::for_xml(
        "<node><interface name='org.SingleInstance.DBus'><method name='ExecuteCallback'>\
         <arg type='as' direction='in'/><arg type='s' direction='in'/></method></interface></node>",
    )
    .unwrap();
    let interface = node.lookup_interface("org.SingleInstance.DBus").unwrap();
    let asked = Arc::new(AtomicBool::new(false));
    let heard = asked.clone();
    let called = move |_, _: &str, _: &str, _: &str, _: &str, _, call: gio::DBusMethodInvocation| {
        if answers {
            call.return_value(None);
        }
        heard.store(true, Ordering::SeqCst);
    };
    // Calls come where the object was put on the bus: in this thread's turns below.
    let turns = glib::MainContext::new();
    turns
        .with_thread_default(|| {
            let path = format!("/{}", NAME.replace('.', "/"));
            let none = |_, _: &str, _: &str, _: &str, _: &str| "".to_variant();
            last.register_object(&path, &interface, called, none, |_, _, _, _, _, _| false).unwrap();
        })
        .unwrap();
    let (daemon, name) = ("org.freedesktop.DBus", (NAME, 0u32).to_variant());
    let (none, never) = (gio::DBusCallFlags::NONE, gio::Cancellable::NONE);
    let path = "/org/freedesktop/DBus";
    last.call_sync(Some(daemon), path, daemon, "RequestName", Some(&name), None, none, 5000, never).unwrap();

    let this = format!("{}::{spec}", module_path!().split_once("::").unwrap().1);
    let mut next = std::process::Command::new(std::env::current_exe().unwrap());
    next.args(["--exact", &this]).env(NEXT, "1").env("DBUS_SESSION_BUS_ADDRESS", &bus.address);
    let next = std::thread::spawn(move || next.output().unwrap());
    let until = Instant::now() + Duration::from_secs(60);
    while !asked.load(Ordering::SeqCst) {
        assert!(!next.is_finished() && Instant::now() < until, "the next copy never asked");
        turns.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
    last.close_sync(never).unwrap();
    let next = next.join().unwrap();
    let said = [next.stdout, next.stderr].map(|s| String::from_utf8_lossy(&s).into_owned()).concat();
    Some((next.status, said))
}

/// The next copy, in the process `next_beside_a_copy` starts.
#[cfg(target_os = "linux")]
fn next_copy() -> tauri::App<Rt> {
    let mut context = tauri::test::mock_context(tauri::test::noop_assets());
    context.config_mut().identifier = "app.vodscribe".into();
    tauri::test::mock_builder().plugin(crate::one_copy()).build(context).expect("the next copy starts")
}

/// A copy that goes from the bus without having answered, as one killed
/// while the disk kept it does, leaves its place to the start that asked it
/// (last_copy.rs: "takes its place if it's gone"): that failed, and no
/// window opened.
#[cfg(target_os = "linux")]
#[test]
fn a_start_takes_the_place_of_a_copy_that_goes_without_answering() {
    if std::env::var_os(NEXT).is_some() {
        let app = next_copy();
        return gone(app.handle()).expect("it has the last one's place");
    }
    let spec = "a_start_takes_the_place_of_a_copy_that_goes_without_answering";
    let Some((_, said)) = next_beside_a_copy(spec, false) else { return };
    assert!(said.contains("1 passed"), "{said}");
}

/// Beside a copy that answers, a start ends, with no failure (last_copy.rs
/// `waited_for`: "this one then ends").
#[cfg(target_os = "linux")]
#[test]
fn a_start_beside_a_copy_that_answers_ends() {
    if std::env::var_os(NEXT).is_some() {
        next_copy();
        panic!("two copies run");
    }
    let Some((status, said)) = next_beside_a_copy("a_start_beside_a_copy_that_answers_ends", true) else { return };
    assert!(status.success() && !said.contains("1 passed"), "{status}: {said}");
}

/// A last copy that neither ends nor answers doesn't keep the start waiting
/// for good, nor end it without a word: the app is built, and its setup says
/// so (last_copy.rs `waited_for`, `gone`).
#[cfg(target_os = "linux")]
#[test]
fn a_last_copy_that_never_ends_is_said_to() {
    let within = Duration::from_millis(300);
    // One the bus says has gone, again and again; and one that hangs.
    let fails = || tauri::plugin::Builder::new("fails").setup(|_, _| Err("disconnected".into())).build();
    let hangs = || {
        let hang = tauri::plugin::Builder::new("hangs").setup(|_, _| {
            loop {
                std::thread::park();
            }
        });
        hang.build()
    };
    let context = || tauri::test::mock_context(tauri::test::noop_assets());
    for plugin in [waited_for(within, fails), waited_for(within, hangs)] {
        let app = tauri::test::mock_builder().plugin(plugin).build(context()).unwrap();
        let said = gone(app.handle()).unwrap_err().to_string();
        assert!(said.contains("doesn't answer"), "{said}");
    }
}

/// On Windows a start waits while the last copy's mutex is there and its
/// window doesn't answer, as in its quit (last_copy.rs `ended_or_answers`).
#[cfg(windows)]
#[test]
fn a_start_waits_for_the_last_copys_mutex() {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::HSTRING;
    let id = format!("vodscribe-test-{}", std::process::id());
    assert!(ended_or_answers(&id, Duration::ZERO), "no copy runs");
    // SAFETY: the handle is closed once.
    let held = unsafe { CreateMutexW(None, true, &HSTRING::from(format!("{id}-sim"))) }.unwrap();
    assert!(!ended_or_answers(&id, Duration::from_millis(200)), "it didn't wait for one that's ending");
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| ended_or_answers(&id, Duration::from_secs(10)));
        unsafe { CloseHandle(held) }.unwrap();
        assert!(waiting.join().unwrap(), "it didn't go on once that had ended");
    });
}
