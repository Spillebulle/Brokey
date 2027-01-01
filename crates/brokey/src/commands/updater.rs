//! One update of Brokey by itself, on Windows: the thread that downloads, the
//! countdown, and the moment Brokey starts its setup program and closes.
//!
//! `brokey_core::selfupdate::flow` decides what may happen and what is shown;
//! this moves it along and sends every screen to the page. What touches the
//! machine is behind [`Machine`], so a whole update, and every way it can go
//! wrong, is tested without a download, a process or a window.
//!
//! **Brokey closes only when something will carry on.** In this order, each
//! a reason to stay open: no change is running and none can start any more
//! (`AppState::begin_closing`); setup has started and its window is there;
//! then Brokey closes. Until then the old version is running and nothing on
//! the machine has changed.

use crate::state::AppState;
use brokey_core::selfupdate::fetch::{Ended, LEFT_AS_IT_WAS, Wanted};
use brokey_core::selfupdate::flow::{CLOSE_DELAY, Flow, Screen, Stage};
use brokey_core::selfupdate::{Remedy, SelfUpdate};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The event the page's dialog listens on.
pub const SCREEN_EVENT: &str = "self-update://screen";

/// A setup program that was downloaded and compared, ready to be started.
pub trait Ready: Send {
    /// Start it, and come back once it has its window. `Err` is the sentence
    /// to show, and Brokey then stays open.
    fn start(&mut self) -> Result<(), String>;
}

/// What an update does to the machine.
pub trait Machine: Send + Sync {
    fn download(
        &self,
        wanted: &Wanted,
        stop: &dyn Fn() -> bool,
        report: &mut dyn FnMut(Stage),
    ) -> Result<Box<dyn Ready>, Ended>;
    fn show(&self, screen: &Screen);
    fn close_brokey(&self);
}

#[derive(Clone)]
pub struct Updater {
    machine: Arc<dyn Machine>,
    delay: Duration,
    inner: Arc<Mutex<Inner>>,
}

#[derive(Default)]
struct Inner {
    flow: Flow,
    /// The stop flag of the download that is running, one for each.
    stop: Arc<AtomicBool>,
    ready: Option<Box<dyn Ready>>,
}

impl Updater {
    pub fn new(machine: Arc<dyn Machine>) -> Updater {
        Updater::with_delay(machine, CLOSE_DELAY)
    }

    fn with_delay(machine: Arc<dyn Machine>, delay: Duration) -> Updater {
        Updater {
            machine,
            delay,
            inner: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Change the flow and show what came of it, under one lock, so two
    /// screens never reach the page in the wrong order.
    fn turn<R>(&self, change: impl FnOnce(&mut Inner) -> R) -> R {
        let mut inner = self.lock();
        let answer = change(&mut inner);
        self.machine.show(&inner.flow.screen(Instant::now()));
        answer
    }

    pub fn screen(&self) -> Screen {
        self.lock().flow.screen(Instant::now())
    }

    /// "Update now": download on a thread of its own, then count down.
    pub fn begin(&self, state: &AppState) -> Result<(), String> {
        if state.change_running() {
            return Err(crate::state::CHANGE_RUNNING.to_string());
        }
        let wanted = wanted(
            state
                .cached_self_update(crate::state::SELF_UPDATE_MAX_AGE)
                .map_or_else(|| state.check_self_update(false), Ok)?,
        )?;
        let stop = Arc::new(AtomicBool::new(false));
        let begun = self.turn(|inner| {
            let begun = inner.flow.begin();
            if begun {
                inner.stop = stop.clone();
                inner.ready = None;
            }
            begun
        });
        if !begun {
            // A second press, or a page that missed a screen. The screen it
            // should be on has just been sent again.
            return Ok(());
        }
        let (me, state) = (self.clone(), state.clone());
        let spawned = std::thread::Builder::new()
            .name("self-update".into())
            .spawn(move || me.work(&state, &wanted, &stop));
        if let Err(e) = spawned {
            self.turn(|inner| {
                inner.flow.failed(format!(
                    "Brokey could not start the download: {e}. {LEFT_AS_IT_WAS}"
                ))
            });
        }
        Ok(())
    }

    fn work(&self, state: &AppState, wanted: &Wanted, stop: &AtomicBool) {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.machine
                .download(wanted, &|| stop.load(Ordering::SeqCst), &mut |stage| {
                    self.turn(|inner| inner.flow.stage(stage))
                })
        }))
        .unwrap_or_else(|_| {
            Err(Ended::Failed(format!(
                "Brokey could not finish the download. {LEFT_AS_IT_WAS}"
            )))
        });
        match outcome {
            Ok(ready) => {
                self.turn(|inner| {
                    inner.ready = Some(ready);
                    inner.flow.finished(Instant::now(), self.delay);
                    // With a change running there is nothing to count down
                    // to: the screen is the one after Cancel from the start.
                    if state.change_running() {
                        inner.flow.cancel_countdown();
                    }
                });
                self.count_down(state);
            }
            Err(Ended::Stopped) => self.turn(|inner| inner.flow.stopped()),
            Err(Ended::Failed(why)) => self.turn(|inner| inner.flow.failed(why)),
        }
    }

    /// Show every new second and close at the end, unless it was cancelled or
    /// "Close Brokey now" got there first. A change that begins meanwhile ends
    /// it as Cancel does.
    fn count_down(&self, state: &AppState) {
        let mut shown = None;
        loop {
            let now = Instant::now();
            if state.change_running() {
                self.stay();
                return;
            }
            {
                let inner = self.lock();
                if inner.flow.due(now) {
                    drop(inner);
                    if let Err(why) = self.close(state) {
                        log::warn!("the update did not close Brokey: {why}");
                    }
                    return;
                }
                let screen = inner.flow.screen(now);
                if !matches!(
                    screen,
                    Screen::Done {
                        seconds: Some(_),
                        ..
                    }
                ) {
                    return;
                }
                if shown.as_ref() != Some(&screen) {
                    self.machine.show(&screen);
                    shown = Some(screen);
                }
            }
            std::thread::sleep(Duration::from_millis(50).min(self.delay));
        }
    }

    /// Start setup and close Brokey. `Err` is the sentence, and Brokey is
    /// still open.
    pub fn close(&self, state: &AppState) -> Result<(), String> {
        // Taken out first, so that the countdown and the button, arriving
        // together, start one setup between them.
        let Some(mut ready) = self.turn(|inner| {
            inner.flow.cancel_countdown();
            inner.ready.take()
        }) else {
            return Ok(());
        };
        if let Err(why) = state.begin_closing() {
            self.lock().ready = Some(ready);
            return Err(why);
        }
        if let Err(why) = ready.start() {
            state.stay_open();
            self.turn(|inner| inner.flow.failed(why.clone()));
            return Err(why);
        }
        self.machine.close_brokey();
        Ok(())
    }

    /// Ask the download to stop. Its own answer decides the screen.
    pub fn stop(&self) {
        self.turn(|inner| {
            if inner.flow.request_stop() {
                inner.stop.store(true, Ordering::SeqCst);
            }
        });
    }

    /// Cancel the countdown. What was downloaded stays ready.
    pub fn stay(&self) {
        self.turn(|inner| inner.flow.cancel_countdown());
    }

    pub fn again(&self) {
        self.turn(|inner| inner.flow.reoffer());
    }
}

/// What to fetch, for the one installation that is updated this way.
fn wanted(update: SelfUpdate) -> Result<Wanted, String> {
    match update.remedy {
        Some(Remedy::RunSetup {
            asset,
            url,
            size,
            sha256,
            ..
        }) => Ok(Wanted {
            name: asset,
            url,
            size,
            sha256,
        }),
        Some(other) => Err(other.sentence().to_string()),
        None => Err("Brokey is up to date. There is nothing to apply.".to_string()),
    }
}

/// The machine Brokey runs on. The handle arrives when the application has
/// been built, which is after the commands that use this have to be there.
#[derive(Default)]
pub struct Real(std::sync::OnceLock<tauri::AppHandle>);

impl Real {
    pub fn is(&self, app: tauri::AppHandle) {
        let _ = self.0.set(app);
    }
}

impl Machine for Real {
    #[cfg(windows)]
    fn download(
        &self,
        wanted: &Wanted,
        stop: &dyn Fn() -> bool,
        report: &mut dyn FnMut(Stage),
    ) -> Result<Box<dyn Ready>, Ended> {
        use brokey_core::selfupdate::{fetch, stored};
        // The asset's name becomes a file name, so it is one and no more.
        if wanted.name.contains(['/', '\\', ':']) || wanted.name.contains("..") {
            return Err(Ended::Failed(format!(
                "GitHub calls the setup program {}, which is not a file name. {LEFT_AS_IT_WAS}",
                wanted.name
            )));
        }
        let checked = fetch::fetch(&fetch::client(), wanted, stop, report)?;
        report(Stage::Storing);
        let under = stored::folder();
        let stored = stored::store(&checked, &wanted.name, &under).map_err(|e| {
            Ended::Failed(format!(
                "Brokey could not write the setup program under {}: {e}. Check that there is \
                 room on the drive. {LEFT_AS_IT_WAS}",
                under.display()
            ))
        })?;
        Ok(Box::new(Setup(stored)))
    }

    /// Never reached: no other platform is offered this remedy.
    #[cfg(not(windows))]
    fn download(
        &self,
        _wanted: &Wanted,
        _stop: &dyn Fn() -> bool,
        _report: &mut dyn FnMut(Stage),
    ) -> Result<Box<dyn Ready>, Ended> {
        Err(Ended::Failed(
            "Brokey updates itself this way on Windows only.".to_string(),
        ))
    }

    fn show(&self, screen: &Screen) {
        use tauri::Emitter;
        if let Some(app) = self.0.get()
            && let Err(e) = app.emit(SCREEN_EVENT, screen)
        {
            log::warn!("could not send {SCREEN_EVENT} to the page: {e}");
        }
    }

    fn close_brokey(&self) {
        if let Some(app) = self.0.get() {
            app.exit(0);
        }
    }
}

#[cfg(windows)]
struct Setup(brokey_core::selfupdate::stored::Stored);

#[cfg(windows)]
impl Ready for Setup {
    fn start(&mut self) -> Result<(), String> {
        self.0.start(&brokey_core::selfupdate::handover::Handover {
            wait_for: Some(std::process::id()),
            start: std::env::current_exe().ok(),
        })
    }
}

/// Clear away the setup programs of earlier updates. The one that started
/// this very Brokey may still be closing its window, so what would not go is
/// tried once more after a while.
#[cfg(windows)]
pub fn sweep_earlier_updates() {
    use brokey_core::selfupdate::stored;
    let left = stored::sweep(&stored::folder());
    if !left.is_empty() {
        std::thread::sleep(Duration::from_secs(30));
        for folder in left {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::selfupdate_adapter;
    use brokey_core::{Event, Plan, Store};
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc;

    /// A machine that is told how each step goes and writes down what it was
    /// asked to do.
    struct Fake {
        /// What a download comes to. Run with the stop flag and the report.
        download: Box<Downloads>,
        setup: Result<(), String>,
        screens: Mutex<Vec<Screen>>,
        setups: Arc<AtomicUsize>,
        closed: AtomicUsize,
    }

    type Downloads =
        dyn Fn(&dyn Fn() -> bool, &mut dyn FnMut(Stage)) -> Result<(), Ended> + Send + Sync;

    struct FakeSetup(Arc<AtomicUsize>, Result<(), String>);

    impl Ready for FakeSetup {
        fn start(&mut self) -> Result<(), String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            self.1.clone()
        }
    }

    impl Machine for Fake {
        fn download(
            &self,
            _wanted: &Wanted,
            stop: &dyn Fn() -> bool,
            report: &mut dyn FnMut(Stage),
        ) -> Result<Box<dyn Ready>, Ended> {
            (self.download)(stop, report)?;
            Ok(Box::new(FakeSetup(self.setups.clone(), self.setup.clone())))
        }
        fn show(&self, screen: &Screen) {
            self.screens.lock().unwrap().push(screen.clone());
        }
        fn close_brokey(&self) {
            self.closed.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn fake(download: Box<Downloads>, setup: Result<(), String>) -> Arc<Fake> {
        Arc::new(Fake {
            download,
            setup,
            screens: Mutex::default(),
            setups: Arc::default(),
            closed: AtomicUsize::new(0),
        })
    }

    fn arrives() -> Box<Downloads> {
        Box::new(|_, report| {
            report(Stage::Downloading {
                received: 1,
                total: 2,
            });
            report(Stage::Checking);
            Ok(())
        })
    }

    fn setup_remedy() -> Remedy {
        Remedy::RunSetup {
            asset: "brokey-setup-9.9.9-x64.exe".into(),
            url: "https://github.com/x/brokey-setup-9.9.9-x64.exe".into(),
            size: 2,
            sha256: "ab".repeat(32),
            sentence: "Brokey will download it.".into(),
        }
    }

    fn state_with(remedy: Option<Remedy>) -> AppState {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let state = AppState::with_store(
            std::env::temp_dir().join(format!("brokey-updater-{nanos}.conf")),
            Store {
                system: brokey_core::system::from_os_release(""),
                sources: Vec::new(),
            },
        );
        state.store_self_update(SelfUpdate {
            remedy,
            ..selfupdate_adapter::unchecked()
        });
        state
    }

    fn running_change(state: &AppState) {
        state.add_plan(Plan {
            id: "p1".into(),
            ops: Vec::new(),
            steps: Vec::new(),
            rebuilds: Vec::new(),
        });
    }

    fn finish_change(state: &AppState) {
        state.push_event(
            "p1",
            Event::PlanFinished {
                plan: "p1".into(),
                ok: true,
                message: String::new(),
            },
        );
    }

    /// Wait for what a worker thread brings about, and say so if it does not.
    fn until(what: &str, mut is: impl FnMut() -> bool) {
        let give_up = Instant::now() + Duration::from_secs(10);
        while !is() {
            assert!(Instant::now() < give_up, "waited for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    const SHORT: Duration = Duration::from_millis(40);
    const LONG: Duration = Duration::from_secs(600);

    #[test]
    fn update_now_downloads_counts_down_starts_setup_and_closes() {
        let machine = fake(arrives(), Ok(()));
        let state = state_with(Some(setup_remedy()));
        let updater = Updater::with_delay(machine.clone(), SHORT);
        updater.begin(&state).unwrap();
        until("the close", || machine.closed.load(Ordering::SeqCst) == 1);
        assert_eq!(machine.setups.load(Ordering::SeqCst), 1);
        assert!(
            state.admit_plan(a_plan()).is_err(),
            "nothing starts while Brokey closes"
        );
        let screens = machine.screens.lock().unwrap();
        let phases: Vec<&str> = screens
            .iter()
            .map(|s| match s {
                Screen::Offer => "offer",
                Screen::Working { .. } => "working",
                Screen::Stopped => "stopped",
                Screen::Done { .. } => "done",
                Screen::Failed { .. } => "failed",
            })
            .collect();
        assert_eq!(phases.first(), Some(&"working"));
        assert_eq!(phases.last(), Some(&"done"));
        assert!(!phases.contains(&"failed"));
    }

    fn a_plan() -> Plan {
        Plan {
            id: "late".into(),
            ops: Vec::new(),
            steps: Vec::new(),
            rebuilds: Vec::new(),
        }
    }

    #[test]
    fn cancel_on_the_countdown_keeps_brokey_open_and_the_update_ready() {
        let machine = fake(arrives(), Ok(()));
        let state = state_with(Some(setup_remedy()));
        let updater = Updater::with_delay(machine.clone(), LONG);
        updater.begin(&state).unwrap();
        until("the countdown", || {
            matches!(
                updater.screen(),
                Screen::Done {
                    seconds: Some(_),
                    ..
                }
            )
        });
        updater.stay();
        assert_eq!(
            updater.screen(),
            Screen::Done {
                seconds: None,
                left: None
            }
        );
        assert_eq!(machine.setups.load(Ordering::SeqCst), 0, "nothing waits");
        assert!(state.admit_plan(a_plan()).is_ok(), "Brokey is in use again");
        state.push_event(
            "late",
            Event::PlanFinished {
                plan: "late".into(),
                ok: true,
                message: String::new(),
            },
        );
        // And later, by the button.
        updater.close(&state).unwrap();
        assert_eq!(machine.closed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn brokey_never_closes_in_the_middle_of_a_change() {
        let machine = fake(arrives(), Ok(()));
        let state = state_with(Some(setup_remedy()));
        let updater = Updater::with_delay(machine.clone(), SHORT);

        // Before: "Update now" does not start.
        running_change(&state);
        let why = updater.begin(&state).unwrap_err();
        assert!(why.contains("making a change"), "{why}");
        assert_eq!(updater.screen(), Screen::Offer);

        // During: a change that begins meanwhile ends the countdown.
        finish_change(&state);
        let updater = Updater::with_delay(machine.clone(), LONG);
        updater.begin(&state).unwrap();
        until("the countdown", || {
            matches!(updater.screen(), Screen::Done { .. })
        });
        running_change(&state);
        until("its end", || {
            matches!(updater.screen(), Screen::Done { seconds: None, .. })
        });
        assert!(updater.close(&state).is_err(), "nor by the button");
        assert_eq!(machine.setups.load(Ordering::SeqCst), 0);
        assert_eq!(machine.closed.load(Ordering::SeqCst), 0);
        // The countdown has ended for good, and the button works afterwards.
        assert_eq!(
            updater.screen(),
            Screen::Done {
                seconds: None,
                left: None
            }
        );
    }

    /// The change began while it was downloading.
    #[test]
    fn a_change_that_runs_when_the_download_is_done_means_no_countdown() {
        let state = state_with(Some(setup_remedy()));
        let busy = state.clone();
        let machine = fake(
            Box::new(move |_, _| {
                running_change(&busy);
                Ok(())
            }),
            Ok(()),
        );
        let updater = Updater::with_delay(machine.clone(), SHORT);
        updater.begin(&state).unwrap();
        until("the last screen", || {
            matches!(updater.screen(), Screen::Done { .. })
        });
        let screens = machine.screens.lock().unwrap().clone();
        assert!(
            screens.iter().all(|s| !matches!(
                s,
                Screen::Done {
                    seconds: Some(_),
                    ..
                }
            )),
            "no second was ever counted: {screens:?}"
        );
        finish_change(&state);
        updater.close(&state).unwrap();
        assert_eq!(machine.closed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn setup_that_does_not_start_leaves_brokey_open_and_says_why() {
        let machine = fake(arrives(), Err("Setup is gone.".into()));
        let state = state_with(Some(setup_remedy()));
        let updater = Updater::with_delay(machine.clone(), SHORT);
        updater.begin(&state).unwrap();
        until("the failure", || {
            matches!(updater.screen(), Screen::Failed { .. })
        });
        assert_eq!(
            updater.screen(),
            Screen::Failed {
                message: "Setup is gone.".into()
            }
        );
        assert_eq!(machine.closed.load(Ordering::SeqCst), 0);
        assert!(state.admit_plan(a_plan()).is_ok(), "changes start again");
        updater.again();
        assert_eq!(updater.screen(), Screen::Offer);
    }

    #[test]
    fn the_button_and_the_countdown_start_one_setup_between_them() {
        let machine = fake(arrives(), Ok(()));
        let state = state_with(Some(setup_remedy()));
        let updater = Updater::with_delay(machine.clone(), LONG);
        updater.begin(&state).unwrap();
        until("the countdown", || {
            matches!(updater.screen(), Screen::Done { .. })
        });
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| updater.close(&state));
            }
        });
        assert_eq!(machine.setups.load(Ordering::SeqCst), 1);
        assert_eq!(machine.closed.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn cancel_stops_the_download_and_nothing_is_started() {
        let (reached, at_half) = mpsc::channel();
        let reached = Mutex::new(reached);
        let machine = fake(
            Box::new(move |stop, report| {
                report(Stage::Downloading {
                    received: 1,
                    total: 2,
                });
                reached.lock().unwrap().send(()).unwrap();
                while !stop() {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(Ended::Stopped)
            }),
            Ok(()),
        );
        let state = state_with(Some(setup_remedy()));
        let updater = Updater::with_delay(machine.clone(), SHORT);
        updater.begin(&state).unwrap();
        at_half.recv().unwrap();
        updater.begin(&state).expect("a second press is harmless");
        updater.stop();
        until("the stop", || updater.screen() == Screen::Stopped);
        assert_eq!(machine.setups.load(Ordering::SeqCst), 0);
        assert!(at_half.try_recv().is_err(), "one download, not two");
    }

    #[test]
    fn a_download_that_fails_or_panics_is_a_sentence() {
        let failing: [Box<Downloads>; 2] = [
            Box::new(|_, _| Err(Ended::Failed("It broke off.".into()))),
            Box::new(|_, _| panic!("a bug")),
        ];
        for download in failing {
            let machine = fake(download, Ok(()));
            let updater = Updater::with_delay(machine.clone(), SHORT);
            updater.begin(&state_with(Some(setup_remedy()))).unwrap();
            until("the failure", || {
                matches!(updater.screen(), Screen::Failed { .. })
            });
            assert_eq!(machine.closed.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn a_copy_updated_another_way_is_told_how_and_downloads_nothing() {
        let machine = fake(arrives(), Ok(()));
        let updater = Updater::with_delay(machine.clone(), SHORT);
        let why = updater
            .begin(&state_with(Some(Remedy::Sentence {
                sentence: "Update it the way it was installed.".into(),
            })))
            .unwrap_err();
        assert_eq!(why, "Update it the way it was installed.");
        assert!(updater.begin(&state_with(None)).is_err());
        assert!(machine.screens.lock().unwrap().is_empty());
    }
}
