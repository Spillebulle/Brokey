//! What the setup window says and offers at every step, and the wait for
//! Brokey to be gone. No window and no process in it, so every step can be
//! read in a test. The words are STYLE-GUIDE §18.5's, the same in every app
//! of the house; what Brokey adds to them is said where it is added.

use std::time::Duration;

/// Why setup is running. The two do the same thing to the machine; an update
/// was asked for already and starts at once, and a first install was double
/// clicked by somebody who has agreed to nothing yet and waits for Install.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Install,
    Update,
}

impl Purpose {
    /// The heading inside the window.
    pub fn heading(self, version: &str) -> String {
        match self {
            Self::Install => format!("Install Brokey {version}"),
            Self::Update => format!("Updating Brokey to {version}"),
        }
    }

    /// The title bar, which is also the name on the taskbar.
    pub fn caption(self) -> String {
        match self {
            Self::Install => "Install Brokey".to_string(),
            Self::Update => "Brokey update".to_string(),
        }
    }
}

/// How far it has got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// A first install, waiting for its button.
    Ready,
    /// The Brokey that started this is still closing.
    WaitingForBrokey,
    /// That one is gone and something else still has Brokey's files open.
    WaitingForAnother,
    /// Windows' question is up, or about to be.
    AskingPermission,
    /// msiexec is running.
    Installing,
    /// In place, and the new Brokey is being started.
    Starting,
    /// All of it done: the window closes by itself.
    Finished,
    /// In place, with something to say about it.
    Installed(String),
    /// It did not work, and why.
    Failed(String),
}

/// What a button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Install,
    /// Give up waiting. Nothing has been touched.
    Cancel,
    Again,
    Releases,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Button {
    pub label: &'static str,
    pub act: Act,
    /// The one filled with the accent, and the one Enter presses.
    pub primary: bool,
}

const fn button(label: &'static str, act: Act, primary: bool) -> Button {
    Button {
        label,
        act,
        primary,
    }
}

impl Step {
    /// The sentence in the window.
    pub fn line(&self) -> String {
        match self {
            Self::Ready => "Brokey will be installed for everyone on this machine, so Windows \
                            will ask for permission once."
                .to_string(),
            Self::WaitingForBrokey => "Waiting for Brokey to close...".to_string(),
            Self::WaitingForAnother => "Waiting for another Brokey to close...".to_string(),
            Self::AskingPermission => "Asking Windows for permission to install...".to_string(),
            Self::Installing => "Installing...".to_string(),
            Self::Starting => "Starting the new version...".to_string(),
            Self::Finished => "Done.".to_string(),
            Self::Installed(said) | Self::Failed(said) => said.clone(),
        }
    }

    /// A second sentence, in quieter text, where one helps.
    ///
    /// The one for another Brokey is Brokey's own: it can be open in a
    /// terminal or for another user, which nobody would think of.
    pub fn note(&self) -> Option<&'static str> {
        match self {
            Self::WaitingForAnother => Some(
                "Brokey is still open in another window, for another user or in a terminal. \
                 Close it and this goes on by itself.",
            ),
            Self::AskingPermission => Some(
                "Windows will ask whether to allow the installation. Brokey installs for \
                 everyone on this machine, so it needs that permission.",
            ),
            _ => None,
        }
    }

    /// Whether there is a bar at all: only while something is going on.
    pub fn has_bar(&self) -> bool {
        self.holds_work()
    }

    /// How full the bar is, or `None` for an empty one.
    ///
    /// **A mark stands for the steps that are finished**: the download, for an
    /// update; then Brokey has closed; then the package is in. Nothing says how long a program takes to close, and
    /// nothing comes out of a silent msiexec but its exit code, so the bar is
    /// empty through both, and no figure is ever written beside it.
    pub fn progress(&self, purpose: Purpose) -> Option<f32> {
        match self {
            Self::WaitingForBrokey | Self::WaitingForAnother => {
                (purpose == Purpose::Update).then_some(0.1)
            }
            Self::AskingPermission => Some(0.25),
            Self::Starting => Some(0.95),
            Self::Finished => Some(1.0),
            _ => None,
        }
    }

    /// Whether something is going on, so that the window may not be closed.
    pub fn holds_work(&self) -> bool {
        !matches!(
            self,
            Self::Ready | Self::Finished | Self::Installed(_) | Self::Failed(_)
        )
    }

    /// Whether setup may still be given up: it has only been waiting.
    pub fn can_cancel(&self) -> bool {
        matches!(self, Self::WaitingForBrokey | Self::WaitingForAnother)
    }

    /// The buttons, leftmost first and the one that carries the window last.
    ///
    /// Cancel while it waits is Brokey's own: another Brokey somewhere can
    /// hold the wait for as long as it likes. It means that nothing is
    /// installed.
    pub fn buttons(&self) -> Vec<Button> {
        match self {
            Self::Ready => vec![
                button("Cancel", Act::Close, false),
                button("Install", Act::Install, true),
            ],
            step if step.can_cancel() => vec![button("Cancel", Act::Cancel, false)],
            Self::Failed(_) => vec![
                button("Open the releases page", Act::Releases, false),
                button("Try again", Act::Again, false),
                button("Close", Act::Close, true),
            ],
            Self::Installed(_) => vec![button("Close", Act::Close, true)],
            _ => Vec::new(),
        }
    }
}

/// How long after the first Brokey has gone something else may hold the files
/// before it is called another Brokey: its helper takes a moment longer than
/// its window.
const GRACE: Duration = Duration::from_secs(3);

/// How often the wait looks.
pub const LOOK_EVERY: Duration = Duration::from_millis(250);

/// Wait until no Brokey is left, however long that takes. `false` when it was
/// given up.
///
/// **There is no time after which it goes ahead anyway.** A silent msiexec
/// that finds a program using the files it replaces may close that program,
/// and a Brokey in another window can be in the middle of a change. Waiting
/// costs nothing, says what it is waiting for, and can be cancelled.
pub fn wait_until_free(
    mut first_is_open: impl FnMut() -> bool,
    mut files_are_open: impl FnMut() -> bool,
    given_up: impl Fn() -> bool,
    mut say: impl FnMut(Step),
    mut pause: impl FnMut(Duration),
) -> bool {
    let mut since_gone = Duration::ZERO;
    let mut said: Option<Step> = None;
    loop {
        if given_up() {
            return false;
        }
        let step = if first_is_open() {
            since_gone = Duration::ZERO;
            Step::WaitingForBrokey
        } else if !files_are_open() {
            return true;
        } else {
            since_gone += LOOK_EVERY;
            if since_gone > GRACE {
                Step::WaitingForAnother
            } else {
                Step::WaitingForBrokey
            }
        };
        if said.as_ref() != Some(&step) {
            say(step.clone());
            said = Some(step);
        }
        pause(LOOK_EVERY);
    }
}

/// How msiexec ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    Installed {
        restart: bool,
    },
    /// Why it did not install.
    Not(String),
}

/// msiexec's exit code. The ones named are the ones somebody installing
/// Brokey meets; any other is the number and a place to look, which is more
/// use than a guess.
pub fn ended(code: u32) -> Ended {
    let why = match code {
        0 => return Ended::Installed { restart: false },
        3010 => return Ended::Installed { restart: true },
        1602 => "The installation was cancelled.".to_string(),
        1618 => "Another installation is already running on this machine. Wait for it to finish \
                 first."
            .to_string(),
        1638 => "Another version of Brokey is already installed and this package will not \
                 replace it. Remove the installed copy through Add or remove programs first."
            .to_string(),
        1925 => "Windows Installer did not get the administrator rights it needs. Brokey \
                 installs for everyone on this machine, so choose Yes when Windows asks."
            .to_string(),
        other => format!(
            "Windows Installer stopped with code {other}. It writes the reason into the \
             Application event log as an MsiInstaller entry."
        ),
    };
    Ended::Not(why)
}

/// What Windows answered no to.
pub const DECLINED: &str = "Windows did not allow the installation to start. It may have been \
                            declined at the permission prompt.";

/// A failure and where it leaves the user. `old_is_there` is looked up after
/// the failure, not assumed: the sentence that says the old version is there
/// is the one somebody acts on.
pub fn failure(why: &str, purpose: Purpose, old_is_there: bool) -> Step {
    let and_now = match (purpose, old_is_there) {
        (Purpose::Update, true) => "Brokey is still the version you had.",
        (Purpose::Update, false) => {
            "Brokey is not in its folder now. Choose Try again, or take the setup program from \
             the releases page."
        }
        // There was no Brokey, and nothing to say about one.
        (Purpose::Install, _) => return Step::Failed(why.to_string()),
    };
    Step::Failed(format!("{why} {and_now}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn every_step() -> Vec<Step> {
        vec![
            Step::Ready,
            Step::WaitingForBrokey,
            Step::WaitingForAnother,
            Step::AskingPermission,
            Step::Installing,
            Step::Starting,
            Step::Finished,
            Step::Installed("Brokey 0.2.0 is installed.".into()),
            failure(DECLINED, Purpose::Update, true),
        ]
    }

    #[test]
    fn the_window_says_what_it_is_for() {
        assert_eq!(Purpose::Update.heading("0.2.0"), "Updating Brokey to 0.2.0");
        assert_eq!(Purpose::Install.heading("0.2.0"), "Install Brokey 0.2.0");
        assert_eq!(Purpose::Update.caption(), "Brokey update");
        assert_eq!(Purpose::Install.caption(), "Install Brokey");
    }

    #[test]
    fn only_a_first_install_waits_for_a_button() {
        let asks: Vec<Step> = every_step()
            .into_iter()
            .filter(|s| s.buttons().iter().any(|b| b.act == Act::Install))
            .collect();
        assert_eq!(asks, vec![Step::Ready]);
    }

    /// A window that could be closed while msiexec runs would leave it
    /// running with nothing on the screen; one that could not be closed and
    /// had no button would be a trap.
    #[test]
    fn the_window_holds_exactly_while_something_goes_on() {
        for step in every_step() {
            let buttons = step.buttons();
            assert_eq!(step.has_bar(), step.holds_work(), "{step:?}");
            if step.holds_work() {
                assert_eq!(!buttons.is_empty(), step.can_cancel(), "{step:?}");
            } else if step != Step::Finished {
                assert_eq!(
                    buttons.iter().filter(|b| b.primary).count(),
                    1,
                    "{step:?} has one button that carries it"
                );
            }
        }
        assert!(!Step::AskingPermission.can_cancel());
        assert!(!Step::Installing.can_cancel());
    }

    #[test]
    fn nothing_is_drawn_that_was_not_measured() {
        for step in every_step() {
            let marked = |purpose| step.progress(purpose).is_some();
            let brokey_is_closed = matches!(
                step,
                Step::AskingPermission | Step::Starting | Step::Finished
            );
            assert_eq!(marked(Purpose::Install), brokey_is_closed, "{step:?}");
            // Before that, an update has its download behind it.
            let downloaded = brokey_is_closed || step.can_cancel();
            assert_eq!(marked(Purpose::Update), downloaded, "{step:?}");
        }
    }

    #[test]
    fn a_failed_update_offers_again_and_the_releases_page() {
        let failed = failure(DECLINED, Purpose::Update, true);
        let acts: Vec<Act> = failed.buttons().iter().map(|b| b.act).collect();
        assert_eq!(acts, vec![Act::Releases, Act::Again, Act::Close]);
        let line = failed.line();
        assert!(line.contains("still the version you had"), "{line}");
        // A first install has no version to speak of.
        assert_eq!(failure(DECLINED, Purpose::Install, false).line(), DECLINED,);
        // And never says so without having looked.
        let line = failure("It stopped.", Purpose::Update, false).line();
        assert!(!line.contains("still the version you had"), "{line}");
    }

    #[test]
    fn only_a_finished_install_counts_as_one() {
        assert_eq!(ended(0), Ended::Installed { restart: false });
        assert_eq!(ended(3010), Ended::Installed { restart: true });
        for code in [1602u32, 1603, 1618, 1638, 1641, 1925, 1] {
            let Ended::Not(why) = ended(code) else {
                panic!("{code} is not an install");
            };
            assert!(why.ends_with('.'), "{code} answers a sentence: {why}");
        }
        assert!(matches!(ended(1603), Ended::Not(why) if why.contains("1603")));
    }

    #[test]
    fn nothing_it_says_claims_a_signature() {
        for step in every_step() {
            let said = format!("{} {:?}", step.line(), step.note()).to_lowercase();
            for word in ["verif", "signed", "signature", "secure", "authentic"] {
                assert!(!said.contains(word), "{said}");
            }
            assert!(!said.contains('\u{2014}'), "no em dash: {said}");
        }
    }

    /// Runs the wait against a made-up machine: how many looks the first
    /// Brokey stays, and how many the files stay open after the start.
    fn wait(first: u32, files: u32, give_up_at: u32) -> (bool, Vec<Step>, u32) {
        let looks = Cell::new(0u32);
        let said = RefCell::new(Vec::new());
        let free = wait_until_free(
            || looks.get() < first,
            || looks.get() < files,
            || looks.get() >= give_up_at,
            |step| said.borrow_mut().push(step),
            |_| looks.set(looks.get() + 1),
        );
        (free, said.into_inner(), looks.get())
    }

    #[test]
    fn nothing_open_means_no_wait() {
        assert_eq!(wait(0, 0, 9), (true, vec![], 0));
    }

    #[test]
    fn it_waits_for_brokey_and_for_the_helper_a_moment_longer() {
        let (free, said, looks) = wait(10, 14, 999);
        assert!(free);
        assert_eq!(said, vec![Step::WaitingForBrokey], "no word of another one");
        assert_eq!(looks, 14);
    }

    #[test]
    fn another_brokey_is_named_and_waited_for_without_an_end() {
        let (free, said, looks) = wait(4, 100_000, 999_999);
        assert!(free);
        assert_eq!(said, vec![Step::WaitingForBrokey, Step::WaitingForAnother]);
        assert_eq!(looks, 100_000, "seven hours, and it did not go ahead");
    }

    #[test]
    fn a_wait_that_is_given_up_goes_no_further() {
        let (free, _, looks) = wait(1000, 1000, 7);
        assert!(!free);
        assert_eq!(looks, 7);
    }
}
