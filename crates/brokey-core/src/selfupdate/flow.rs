//! What the update dialog is showing and what it may do next: Umber's
//! `update::flow`, ported. A model with no drawing, no socket and no window
//! in it, so a whole update, every failure and every cancel on the way is
//! tested without any of the three.
//!
//! Three rules its shape holds:
//!
//! 1. **The screens are one enum.** "Downloading" and "done" cannot both be
//!    true.
//! 2. **Only the worker decides how the work ended.** Cancel asks
//!    ([`Phase::Stopping`]); the worker answers.
//! 3. **A report that arrives late changes nothing.** A progress message
//!    queued behind a failure cannot put the bar back up.

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

/// How long the last screen waits before Brokey closes on its own: long
/// enough to read the sentence and reach Cancel.
pub const CLOSE_DELAY: Duration = Duration::from_secs(5);

/// Where an update has got to.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// A newer release exists, and here is what it says.
    Offer,
    /// The work, with the stage it is really in.
    Working(Stage),
    /// Cancel was pressed and the worker has not answered yet. Carries the
    /// stage it was stopped from, so the bar holds its reading.
    Stopping(Stage),
    /// Stopped before anything was changed.
    Stopped,
    /// The setup program is downloaded, checked and waiting for Brokey to
    /// close. The countdown runs unless it was cancelled.
    Done(Countdown),
    /// What went wrong, in a sentence for the user.
    Failed(String),
}

/// What the work is doing. Each is a stage that happens, in the order it
/// happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Contacting,
    /// `total` is the length GitHub reported, so the share is a real one.
    Downloading {
        received: u64,
        total: u64,
    },
    /// Comparing what arrived with GitHub's length and SHA-256. Not called
    /// verifying: Brokey does not sign its releases, and a word a reader
    /// takes for a signature would claim a guarantee there is none of.
    Checking,
    /// Writing it where it is started from. To the user this is the end of
    /// the check, a moment long; what it changes is that Cancel has gone.
    Storing,
}

impl Stage {
    /// How far along the bar sits, or `None` for an empty one.
    ///
    /// **A mark stands for the stages that are finished**, weighted by what
    /// they cost, and within the download for what has arrived of a length
    /// that is known. It is never a guess at how far something unseen has
    /// got, and no figure is written beside it. STYLE-GUIDE §18.5 has the
    /// marks.
    pub fn progress(self) -> Option<f32> {
        match self {
            Self::Contacting | Self::Downloading { total: 0, .. } => None,
            Self::Downloading { received, total } => {
                let share = (received as f64 / total as f64).clamp(0.0, 1.0) as f32;
                Some(0.05 + 0.80 * share)
            }
            Self::Checking | Self::Storing => Some(0.88),
        }
    }

    /// The line under the bar: a reading and not a sentence, so lower case and
    /// no full stop.
    pub fn label(self) -> String {
        match self {
            Self::Contacting => "contacting GitHub".to_string(),
            Self::Downloading { received, total: 0 } => {
                format!("downloading, {} so far", megabytes(received))
            }
            Self::Downloading { received, total } => format!(
                "downloading, {} of {} ({}%)",
                megabytes(received),
                megabytes(total),
                percent(received, total)
            ),
            Self::Checking | Self::Storing => {
                "checking the length and the SHA-256 against GitHub's figures".to_string()
            }
        }
    }

    /// Whether stopping now costs nothing. From [`Stage::Storing`] on a file
    /// is being written, so the button comes off the screen rather than being
    /// drawn and refused.
    pub fn can_stop(self) -> bool {
        !matches!(self, Self::Storing)
    }
}

/// The whole percent a download has reached, for the line and for deciding
/// whether a report is worth making.
pub fn percent(received: u64, total: u64) -> u64 {
    (received.min(total) as u128 * 100 / u128::from(total.max(1))) as u64
}

/// A size as somebody would say it.
fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb < 10.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{mb:.0} MB")
    }
}

/// The wait before Brokey closes. A deadline rather than a remainder, so it
/// is a pure function of the clock it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Countdown {
    deadline: Option<Instant>,
    length: Duration,
}

impl Countdown {
    pub fn started(now: Instant, length: Duration) -> Self {
        Self {
            deadline: Some(now + length),
            length,
        }
    }

    fn cancelled(self) -> Self {
        Self {
            deadline: None,
            ..self
        }
    }

    pub fn running(self) -> bool {
        self.deadline.is_some()
    }

    pub fn remaining(self, now: Instant) -> Option<Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// Whole seconds, rounded up, so it reads 5, 4, 3, 2, 1.
    pub fn seconds_left(self, now: Instant) -> Option<u64> {
        self.remaining(now)
            .map(|left| left.as_secs_f64().ceil() as u64)
    }

    /// Whether the wait is over. Never, for a cancelled one.
    pub fn elapsed(self, now: Instant) -> bool {
        self.remaining(now).is_some_and(|left| left.is_zero())
    }

    /// How much is left of it, 1 to 0, for the bar that empties. From the
    /// whole seconds the figure is made of, so the two cannot disagree.
    fn share_left(self, now: Instant) -> Option<f32> {
        let seconds = self.seconds_left(now)? as f32;
        let all = self.length.as_secs_f32();
        Some(if all > 0.0 {
            (seconds / all).min(1.0)
        } else {
            0.0
        })
    }
}

/// What the page draws: [`Phase`] with every decision made and every line
/// written, so the page decides nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Screen {
    Offer,
    Working {
        line: String,
        /// 0 to 1, or `None` for a bar with nothing in it.
        progress: Option<f32>,
        can_stop: bool,
    },
    Stopped,
    Done {
        /// The figure in "Brokey will close in"; `None` once cancelled.
        seconds: Option<u64>,
        /// 1 to 0, for the bar that empties.
        left: Option<f32>,
    },
    Failed {
        message: String,
    },
}

/// One update, from the offer to what it became.
#[derive(Clone, Debug, PartialEq)]
pub struct Flow {
    phase: Phase,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            phase: Phase::Offer,
        }
    }
}

impl Flow {
    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// Start the work. `false`, and nothing changed, if it has begun already
    /// or is done: a double click starts one download.
    pub fn begin(&mut self) -> bool {
        if self.holds_work() || matches!(self.phase, Phase::Done(_)) {
            return false;
        }
        self.phase = Phase::Working(Stage::Contacting);
        true
    }

    /// A report from the worker, ignored unless the work is running.
    pub fn stage(&mut self, stage: Stage) {
        if matches!(self.phase, Phase::Working(_)) {
            self.phase = Phase::Working(stage);
        }
    }

    /// Ask the worker to stop. `false` where stopping is not offered.
    pub fn request_stop(&mut self) -> bool {
        match self.phase {
            Phase::Working(stage) if stage.can_stop() => {
                self.phase = Phase::Stopping(stage);
                true
            }
            _ => false,
        }
    }

    /// The worker stopped without having changed anything.
    pub fn stopped(&mut self) {
        if self.holds_work() {
            self.phase = Phase::Stopped;
        }
    }

    /// The worker finished. Accepted out of [`Phase::Stopping`] too: a stop
    /// that came too late stopped nothing, and the screen says what is true.
    pub fn finished(&mut self, now: Instant, delay: Duration) {
        if self.holds_work() {
            self.phase = Phase::Done(Countdown::started(now, delay));
        }
    }

    /// It went wrong: while working, or when setup would not start as Brokey
    /// was about to close.
    pub fn failed(&mut self, message: String) {
        if self.holds_work() || matches!(self.phase, Phase::Done(_)) {
            self.phase = Phase::Failed(message);
        }
    }

    /// Back to the offer, after a stop or a failure and from nowhere else.
    pub fn reoffer(&mut self) -> bool {
        if !matches!(self.phase, Phase::Stopped | Phase::Failed(_)) {
            return false;
        }
        self.phase = Phase::Offer;
        true
    }

    /// Stop the countdown; Brokey goes on running.
    pub fn cancel_countdown(&mut self) -> bool {
        match self.phase {
            Phase::Done(countdown) if countdown.running() => {
                self.phase = Phase::Done(countdown.cancelled());
                true
            }
            _ => false,
        }
    }

    /// Whether the countdown has run out.
    pub fn due(&self, now: Instant) -> bool {
        matches!(self.phase, Phase::Done(countdown) if countdown.elapsed(now))
    }

    /// Whether a worker's answer is still expected, and so whether the dialog
    /// may not be dismissed.
    pub fn holds_work(&self) -> bool {
        matches!(self.phase, Phase::Working(_) | Phase::Stopping(_))
    }

    pub fn screen(&self, now: Instant) -> Screen {
        match &self.phase {
            Phase::Offer => Screen::Offer,
            Phase::Working(stage) => Screen::Working {
                line: stage.label(),
                progress: stage.progress(),
                can_stop: stage.can_stop(),
            },
            Phase::Stopping(stage) => Screen::Working {
                line: "stopping…".to_string(),
                progress: stage.progress(),
                can_stop: false,
            },
            Phase::Stopped => Screen::Stopped,
            Phase::Done(countdown) => Screen::Done {
                seconds: countdown.seconds_left(now),
                left: countdown.share_left(now),
            },
            Phase::Failed(message) => Screen::Failed {
                message: message.clone(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAGES: [Stage; 5] = [
        Stage::Contacting,
        Stage::Downloading {
            received: 5,
            total: 10,
        },
        Stage::Downloading {
            received: 5,
            total: 0,
        },
        Stage::Checking,
        Stage::Storing,
    ];

    fn done(now: Instant) -> Flow {
        let mut flow = Flow::default();
        assert!(flow.begin());
        flow.stage(Stage::Storing);
        flow.finished(now, CLOSE_DELAY);
        flow
    }

    #[test]
    fn an_update_runs_from_the_offer_to_the_moment_brokey_closes() {
        let t0 = Instant::now();
        let mut flow = Flow::default();
        assert_eq!(flow.screen(t0), Screen::Offer);
        assert!(flow.begin());
        let mut last = 0.0;
        for stage in STAGES {
            flow.stage(stage);
            if let Some(p) = stage.progress() {
                assert!(p >= last, "{stage:?} never moves the bar back");
                last = p;
            }
        }
        flow.finished(t0, CLOSE_DELAY);
        for (after, seconds) in [(0, 5), (1_001, 4), (4_001, 1)] {
            let now = t0 + Duration::from_millis(after);
            assert!(!flow.due(now));
            assert_eq!(
                flow.screen(now),
                Screen::Done {
                    seconds: Some(seconds),
                    left: Some(seconds as f32 / 5.0)
                }
            );
        }
        assert!(flow.due(t0 + CLOSE_DELAY));
    }

    #[test]
    fn a_second_press_starts_nothing() {
        let mut flow = Flow::default();
        assert!(flow.begin());
        assert!(!flow.begin());
        assert!(!done(Instant::now()).begin(), "nor once it is downloaded");
    }

    #[test]
    fn cancel_asks_and_the_worker_answers() {
        let t0 = Instant::now();
        let half = Stage::Downloading {
            received: 5,
            total: 10,
        };
        let mut flow = Flow::default();
        flow.begin();
        flow.stage(half);
        assert!(flow.request_stop());
        // The bar keeps its reading, and there is no second Cancel.
        assert_eq!(
            flow.screen(t0),
            Screen::Working {
                line: "stopping…".into(),
                progress: half.progress(),
                can_stop: false
            }
        );
        assert!(!flow.request_stop());
        let mut late = flow.clone();
        flow.stopped();
        assert_eq!(flow.screen(t0), Screen::Stopped);
        // The worker got there first: the screen says what happened.
        late.finished(t0, CLOSE_DELAY);
        assert!(matches!(late.screen(t0), Screen::Done { .. }));
    }

    #[test]
    fn cancel_is_offered_only_while_stopping_costs_nothing() {
        for stage in STAGES {
            let mut flow = Flow::default();
            flow.begin();
            flow.stage(stage);
            assert_eq!(flow.request_stop(), stage.can_stop(), "{stage:?}");
        }
        assert!(!Stage::Storing.can_stop());
    }

    #[test]
    fn a_late_report_does_not_put_the_bar_back() {
        let mut flow = Flow::default();
        flow.begin();
        flow.failed("No.".into());
        flow.stage(Stage::Checking);
        flow.stopped();
        flow.finished(Instant::now(), CLOSE_DELAY);
        assert_eq!(*flow.phase(), Phase::Failed("No.".into()));
    }

    #[test]
    fn a_cancelled_countdown_never_closes_brokey_and_can_still_be_used() {
        let t0 = Instant::now();
        let mut flow = done(t0);
        assert!(flow.cancel_countdown());
        assert!(!flow.cancel_countdown());
        let later = t0 + Duration::from_secs(3600);
        assert!(!flow.due(later));
        assert_eq!(
            flow.screen(later),
            Screen::Done {
                seconds: None,
                left: None
            }
        );
        assert!(!flow.holds_work(), "the dialog may be closed");
        assert!(!flow.reoffer(), "nothing is downloaded twice");
    }

    #[test]
    fn setup_that_would_not_start_is_a_failure_with_a_way_back() {
        let mut flow = done(Instant::now());
        flow.failed("Setup did not start.".into());
        assert!(matches!(flow.phase(), Phase::Failed(_)));
        assert!(flow.reoffer());
        assert!(flow.begin());
    }

    #[test]
    fn try_again_is_for_a_stop_or_a_failure_alone() {
        let mut flow = Flow::default();
        assert!(!flow.reoffer());
        flow.begin();
        assert!(!flow.reoffer());
        flow.stopped();
        assert!(flow.reoffer());
    }

    #[test]
    fn the_dialog_holds_while_work_is_going_on() {
        let mut flow = Flow::default();
        assert!(!flow.holds_work());
        flow.begin();
        assert!(flow.holds_work());
        flow.request_stop();
        assert!(flow.holds_work(), "the download runs until it has stopped");
        flow.stopped();
        assert!(!flow.holds_work());
    }

    #[test]
    fn an_unknown_length_draws_an_empty_bar() {
        let stage = Stage::Downloading {
            received: 3 * 1024 * 1024,
            total: 0,
        };
        assert_eq!(stage.progress(), None);
        assert_eq!(stage.label(), "downloading, 3.0 MB so far");
    }

    #[test]
    fn the_bar_is_empty_until_something_is_finished() {
        assert_eq!(Stage::Contacting.progress(), None);
        let begun = Stage::Downloading {
            received: 0,
            total: 10,
        };
        assert_eq!(begun.progress(), Some(0.05), "GitHub has answered");
    }

    #[test]
    fn the_line_names_sizes_and_the_share() {
        let stage = Stage::Downloading {
            received: 12 * 1024 * 1024,
            total: 31 * 1024 * 1024,
        };
        assert_eq!(stage.label(), "downloading, 12 MB of 31 MB (38%)");
        assert_eq!(percent(50, 10), 100, "never past the end");
        assert_eq!(percent(1, 0), 0);
    }

    /// Brokey does not sign its releases, so nothing it is doing may be
    /// called what a signature would be.
    #[test]
    fn no_stage_claims_more_than_it_checks() {
        for stage in STAGES {
            let line = stage.label().to_lowercase();
            for word in ["verif", "authentic", "secure", "signed", "signature"] {
                assert!(!line.contains(word), "{line}");
            }
        }
    }
}
