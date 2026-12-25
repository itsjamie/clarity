//! One running Clarity per profile. It can be hidden in the notification area, so
//! opening Clarity again has to bring that one back instead of starting another,
//! which would be online twice under the same name. A link that Clarity was opened
//! with goes to that one, too.
use clarity_protocol::links::AppLink;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, mpsc::Sender},
    thread::JoinHandle,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{
        CreateEventW, CreateMutexW, INFINITE, ReleaseMutex, ResetEvent, SetEvent,
        WaitForMultipleObjects, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow},
};

/// Longer than a slow start of the other copy. One that has not answered by then
/// never will, and must not keep the person out.
const ANSWER: Duration = Duration::from_secs(30);

/// A named Windows object. Null when Windows refused it, which only costs the
/// protection against a second copy.
struct Handle(HANDLE);
// SAFETY: Windows allows any thread to use these handles.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned by this value and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Nobody owns a new one yet.
fn mutex(name: &str) -> Handle {
    // SAFETY: a null-terminated name.
    Handle(unsafe { CreateMutexW(std::ptr::null(), 0, wide(name).as_ptr()) })
}

/// Resets itself after one wait. Without a name it belongs to this copy alone.
fn event(name: Option<&str>) -> Handle {
    let name = name.map(wide);
    let name = name.as_ref().map_or(std::ptr::null(), Vec::as_ptr);
    // SAFETY: a null-terminated name that lives through the call, or none.
    Handle(unsafe { CreateEventW(std::ptr::null(), 0, 0, name) })
}

/// Where another copy leaves the link that it was opened with. What it says lets
/// somebody in, so it is gone as soon as it has been read.
struct LinkFile(PathBuf);

impl LinkFile {
    /// Without it the other copy only shows its window.
    fn leave(&self, link: &AppLink) {
        let _ = fs::write(&self.0, link.to_string());
    }

    fn take(&self) -> Option<AppLink> {
        let text = fs::read_to_string(&self.0);
        let _ = fs::remove_file(&self.0);
        AppLink::parse(&text.ok()?)
    }
}

/// The running copy owns the `lock` for as long as it has a window. Another one
/// leaves its link, sets `show` and waits. The running one sets `shown` when it has
/// taken the one and done the other.
///
/// A signal doesn't count how often it was set, and there is one file. So copies come
/// in one at a time, through the `door`. However many are opened while the first one
/// still starts, each gets its own answer, and no link replaces another.
struct Signals {
    door: Handle,
    lock: Handle,
    show: Handle,
    shown: Handle,
    link: LinkFile,
}

/// The right to be the running copy. Windows passes it on when this thread ends or
/// drops the value.
pub struct Running {
    signals: Arc<Signals>,
    /// Ends the watcher of this copy, and never that of one which runs beside it
    /// because it got no answer.
    leaving: Arc<Handle>,
    watcher: Option<JoinHandle<()>>,
}

/// Returns `None` when Clarity already runs with this profile. Unless this is a
/// background start, that copy has shown its window by then, and has the link.
pub fn claim(profile: &Path, background: bool, link: Option<&AppLink>) -> Option<Running> {
    // An installed Clarity has its own profile behind the same path.
    let package = windows::ApplicationModel::Package::Current()
        .and_then(|package| package.Id()?.FamilyName())
        .unwrap_or_default();
    let file = LinkFile(profile.join("opened-link"));
    let profile = std::path::absolute(profile).unwrap_or_else(|_| profile.to_owned());
    // Names have no backslash after the scope, and Windows paths ignore case.
    let profile = profile.to_string_lossy().replace('\\', "/").to_lowercase();
    let name = format!(r"Local\Clarity {package} {profile}");
    claim_named(&name, file, background, link)
}

fn claim_named(
    name: &str,
    file: LinkFile,
    background: bool,
    link: Option<&AppLink>,
) -> Option<Running> {
    let signals = Signals::new(name, file);
    signals
        .come_in(background, link)
        .then(|| Running::new(signals))
}

impl Signals {
    fn new(name: &str, link: LinkFile) -> Self {
        Self {
            door: mutex(&format!("{name} door")),
            lock: mutex(name),
            show: event(Some(&format!("{name} show"))),
            shown: event(Some(&format!("{name} shown"))),
            link,
        }
    }

    /// Returns true when this copy is the running one from now on. Otherwise that one
    /// was asked for its window and to follow the link, and has done it. It has not
    /// when it is just leaving or never answers, and then this copy runs after all.
    fn come_in(&self, background: bool, link: Option<&AppLink>) -> bool {
        // SAFETY: the handles live as long as `self`. This thread gives back the door,
        // and keeps the lock.
        unsafe {
            WaitForSingleObject(self.door.0, INFINITE);
            let mut runs = WaitForSingleObject(self.lock.0, 0) != WAIT_TIMEOUT;
            if !runs && !background {
                if let Some(link) = link {
                    self.link.leave(link);
                }
                // Windows lets the copy that a person just opened pass on the focus.
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(self.show.0);
                let wait = [self.shown.0, self.lock.0];
                let limit = ANSWER.as_millis() as u32;
                runs = WaitForMultipleObjects(2, wait.as_ptr(), 0, limit) != WAIT_OBJECT_0;
            }
            if runs {
                // What it asked for itself, or a copy that ended before anybody saw it.
                self.link.take();
                ResetEvent(self.show.0);
            }
            ReleaseMutex(self.door.0);
            runs
        }
    }
}

impl Running {
    fn new(signals: Signals) -> Self {
        Self {
            signals: Arc::new(signals),
            leaving: Arc::new(event(None)),
            watcher: None,
        }
    }

    /// Shows the window whenever another copy is opened, and sends the link that this
    /// one was opened with. A request from before this call is answered now. The window
    /// of a background start is `hidden` before that, so the request still shows it.
    pub fn show_on_request(&mut self, ctx: &egui::Context, hidden: bool, links: Sender<AppLink>) {
        if hidden {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        let (signals, leaving, ctx) = (self.signals.clone(), self.leaving.clone(), ctx.clone());
        self.watcher = std::thread::Builder::new()
            .name("clarity-instance".into())
            .spawn(move || {
                let wait = [leaving.0, signals.show.0];
                // SAFETY: the handles live as long as this thread.
                while unsafe { WaitForMultipleObjects(2, wait.as_ptr(), 0, INFINITE) }
                    == WAIT_OBJECT_0 + 1
                {
                    if let Some(link) = signals.link.take()
                        && links.send(link).is_err()
                    {
                        // The window has gone. The other copy runs once this one has, too.
                        return;
                    }
                    crate::tray::show(&ctx);
                    // SAFETY: as above.
                    unsafe { SetEvent(signals.shown.0) };
                }
            })
            .ok();
    }

    /// Lets the next copy run. Dropping does the same.
    pub fn leave(self) {}
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: the handles are still open. This thread took the lock in `claim`.
        unsafe { SetEvent(self.leaving.0) };
        if let Some(watcher) = self.watcher.take() {
            let _ = watcher.join();
        }
        unsafe { ReleaseMutex(self.signals.lock.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc::{self, Receiver, channel},
        thread,
    };

    /// What the copies of one test have in common.
    fn name(test: &str) -> String {
        format!("Clarity test {test} {}", std::process::id())
    }

    fn file(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    fn open(name: &str, background: bool, link: Option<&AppLink>) -> Option<Running> {
        let signals = format!(r"Local\{name}");
        claim_named(&signals, LinkFile(file(name)), background, link)
    }

    fn link() -> AppLink {
        AppLink::parse(&format!("https://clarity.example/join#{}", "7".repeat(32))).unwrap()
    }

    /// A lock belongs to a thread, so every copy needs its own. Runs until the
    /// returned sender is dropped.
    fn first_copy(
        name: &str,
        window: Option<(egui::Context, Sender<AppLink>)>,
    ) -> (mpsc::Sender<()>, JoinHandle<()>) {
        let (ready, started) = channel();
        let (quit, until) = channel::<()>();
        let name = name.to_owned();
        let copy = thread::spawn(move || {
            let mut running = open(&name, false, None).expect("nothing runs yet");
            if let Some((ctx, links)) = window {
                running.show_on_request(&ctx, false, links);
            }
            ready.send(()).unwrap();
            let _ = until.recv();
        });
        started.recv().unwrap();
        (quit, copy)
    }

    /// The same with a window, and what reaches that.
    fn with_window(name: &str) -> (egui::Context, Receiver<AppLink>, Sender<()>, JoinHandle<()>) {
        let (ctx, (links, opened)) = (egui::Context::default(), channel());
        let (quit, copy) = first_copy(name, Some((ctx.clone(), links)));
        (ctx, opened, quit, copy)
    }

    /// One that starts in the background, and what will reach its window. That exists
    /// once it was sent, and goes away with the sender.
    fn starting(name: &str) -> (Sender<egui::Context>, Receiver<AppLink>, JoinHandle<()>) {
        let (ready, started) = channel();
        let (attach, window) = channel::<egui::Context>();
        let (links, opened) = channel();
        let name = name.to_owned();
        let copy = thread::spawn(move || {
            let mut running = open(&name, true, None).expect("nothing runs yet");
            ready.send(()).unwrap();
            running.show_on_request(&window.recv().unwrap(), true, links);
            let _ = window.recv();
        });
        started.recv().unwrap();
        (attach, opened, copy)
    }

    /// Whether the window is in sight after what it was told since the last time.
    fn asked_to_show(ctx: &egui::Context) -> bool {
        let output = ctx.run_logic(&egui::RawInput::default(), |_| {});
        let mut commands = output.viewport_commands.into_values().flatten();
        let last = commands.rfind(|command| matches!(command, egui::ViewportCommand::Visible(_)));
        last == Some(egui::ViewportCommand::Visible(true))
    }

    #[test]
    fn opening_clarity_again_shows_the_running_copy() {
        let name = name("again");
        let (ctx, _opened, quit, first) = with_window(&name);
        assert!(!asked_to_show(&ctx));
        assert!(open(&name, false, None).is_none());
        assert!(asked_to_show(&ctx));
        // The next request is answered too.
        assert!(open(&name, false, None).is_none());
        assert!(asked_to_show(&ctx));
        drop(quit);
        first.join().unwrap();
        assert!(open(&name, false, None).is_some(), "it is free again");
    }

    #[test]
    fn a_link_goes_to_the_running_copy_once_and_leaves_nothing_behind() {
        let name = name("link");
        let (ctx, opened, quit, first) = with_window(&name);
        for _ in 0..2 {
            assert!(open(&name, false, Some(&link())).is_none());
            assert!(asked_to_show(&ctx));
            assert_eq!(opened.try_recv(), Ok(link()));
            assert!(!file(&name).exists());
        }
        // Opening Clarity without one follows nothing.
        assert!(open(&name, false, None).is_none());
        assert!(opened.try_recv().is_err());
        drop(quit);
        first.join().unwrap();
    }

    #[test]
    fn a_link_that_an_ended_copy_left_is_deleted_and_not_followed() {
        let name = name("left");
        fs::write(file(&name), link().to_string()).unwrap();
        let (_ctx, opened, quit, first) = with_window(&name);
        assert!(!file(&name).exists());
        assert!(open(&name, false, None).is_none());
        assert!(opened.try_recv().is_err());
        drop(quit);
        first.join().unwrap();
    }

    #[test]
    fn a_link_opened_while_the_last_copy_quits_stays_with_the_next_one() {
        let name = name("late link");
        let (_ctx, opened, quit, first) = with_window(&name);
        // Its window is gone, and it still ends its connections.
        drop(opened);
        let second = {
            let name = name.clone();
            thread::spawn(move || open(&name, false, Some(&link())).is_some())
        };
        thread::sleep(Duration::from_millis(200));
        assert!(!second.is_finished());
        drop(quit);
        first.join().unwrap();
        assert!(second.join().unwrap(), "it runs, and has the link itself");
        assert!(!file(&name).exists());
    }

    #[test]
    fn a_background_start_leaves_the_running_copy_alone() {
        let name = name("background");
        let (ctx, _opened, quit, first) = with_window(&name);
        assert!(open(&name, true, None).is_none());
        assert!(!asked_to_show(&ctx));
        drop(quit);
        first.join().unwrap();
        assert!(open(&name, true, None).is_some());
    }

    #[test]
    fn a_copy_opened_while_the_last_one_quits_runs_instead_of_it() {
        let name = name("quits");
        // It never answers, like one whose window is already gone.
        let (quit, first) = first_copy(&name, None);
        let second = {
            let name = name.clone();
            thread::spawn(move || open(&name, false, None).is_some())
        };
        thread::sleep(Duration::from_millis(200));
        assert!(!second.is_finished());
        drop(quit);
        first.join().unwrap();
        assert!(second.join().unwrap());
    }

    #[test]
    fn a_click_during_a_background_start_brings_back_the_window_that_it_hides() {
        let (name, ctx) = (name("start"), egui::Context::default());
        let (attach, opened, first) = starting(&name);
        let second = thread::spawn(move || open(&name, false, Some(&link())).is_none());
        thread::sleep(Duration::from_millis(100));
        assert!(!second.is_finished());
        attach.send(ctx.clone()).unwrap();
        assert!(second.join().unwrap());
        assert_eq!(opened.try_recv(), Ok(link()));
        drop(attach);
        first.join().unwrap();
        assert!(asked_to_show(&ctx));
    }

    #[test]
    fn copies_opened_during_the_start_all_get_an_answer_and_no_link_is_lost() {
        let name = name("many");
        let (attach, opened, first) = starting(&name);
        let others = [(); 3].map(|()| {
            let name = name.clone();
            thread::spawn(move || open(&name, false, Some(&link())).is_none())
        });
        thread::sleep(Duration::from_millis(100));
        attach.send(egui::Context::default()).unwrap();
        assert_eq!(others.map(|other| other.join().unwrap()), [true; 3]);
        assert_eq!(opened.try_iter().count(), 3);
        drop(attach);
        first.join().unwrap();
    }

    #[test]
    fn quitting_does_not_wait_for_a_copy_that_runs_beside_it() {
        let name = name("beside");
        let (_ctx, _opened, quit, first) = with_window(&name);
        let (done, ended) = channel();
        thread::spawn(move || {
            // It got no answer, so it runs without the lock.
            let signals = Signals::new(&format!(r"Local\{name}"), LinkFile(file(&name)));
            let mut running = Running::new(signals);
            running.show_on_request(&egui::Context::default(), false, channel().0);
            running.leave();
            done.send(()).unwrap();
        });
        assert!(ended.recv_timeout(Duration::from_secs(10)).is_ok());
        drop(quit);
        first.join().unwrap();
    }

    #[test]
    fn different_profiles_run_side_by_side() {
        let dir = std::env::temp_dir();
        let _one = claim(&dir.join("clarity one"), false, None).unwrap();
        let other = thread::spawn(move || {
            let same = claim(&dir.join("CLARITY ONE"), true, None).is_some();
            (same, claim(&dir.join("clarity two"), false, None).is_some())
        });
        assert_eq!(other.join().unwrap(), (false, true));
    }
}
