use std::collections::HashMap;

use runola_core::capture::{CALL_DROPPED, MIC_DROPPED, MIC_STREAM_STOPPED, NO_MIC_AUDIO};

const STOPPED: &str = "Recording stopped:";
const SAVE_FAILED: Alert<'static> = Alert {
    title: "Recording stopped: the audio couldn’t be saved",
    body: "Neither side is being recorded now. The audio saved so far is safe. Check that the recording folder is writable before starting again.",
};

/// An alert's title doubles as its identity, independent of changing error or disk details.
#[derive(Debug)]
pub struct Alert<'a> {
    pub title: &'a str,
    pub body: &'a str,
}

impl<'a> Alert<'a> {
    pub fn for_problem(problem: &'a str) -> Option<Self> {
        // Muting or listening through a noise gate is ordinary. The card can still show
        // silent samples, but only a broken microphone stream calls for a notification.
        if matches!(problem, MIC_DROPPED | NO_MIC_AUDIO) {
            return None;
        }
        let (title, body) = if problem.starts_with("Recording stopped: the disk is full") {
            (
                "Recording stopped: the disk is full",
                "Neither side is being recorded now. The audio saved so far is safe. Free up disk space before starting again.",
            )
        } else if problem.starts_with(STOPPED) {
            return Some(SAVE_FAILED);
        } else if problem.starts_with("Disk space is running low:") {
            (
                "Disk space is running low",
                "Recording is still running, but both tracks will stop if the disk fills up. Free up space to keep recording.",
            )
        } else if problem.starts_with("The chosen microphone") {
            (
                "Your chosen microphone isn’t connected",
                "Runola is using the default microphone and still recording the call. Reconnect your chosen microphone and check the input in Recording settings.",
            )
        } else if problem == MIC_STREAM_STOPPED || problem.starts_with("The microphone is not being recorded") {
            (
                "Your microphone isn’t being recorded",
                "The call can still be recorded, but your microphone isn’t being saved. Check that it’s connected and selected in Recording settings.",
            )
        } else if problem == CALL_DROPPED || problem.starts_with("System audio is not being recorded") {
            (
                if problem == CALL_DROPPED { CALL_DROPPED } else { "The call isn’t being recorded" },
                "Your microphone can still be recorded, but Runola hasn’t heard the call. Check your call’s output device and volume.",
            )
        } else if problem.starts_with("macOS isn't letting Runola hear system audio") {
            ("The call isn’t being recorded", problem)
        } else if problem.starts_with("Saving the audio fell behind") {
            (
                "Some audio was missed",
                "Recording is still running. The missing audio is kept as silence. Check that the drive holding your recordings is responding.",
            )
        } else {
            (problem, "Open Runola to check which parts of the recording are still being saved.")
        };
        Some(Self { title, body })
    }
}

/// Notification history for one recording, using times relative to its start.
#[derive(Default)]
pub struct RecordingAlerts {
    last: Option<f64>,
    clear_since: HashMap<String, Option<f64>>,
}

impl RecordingAlerts {
    pub fn next<'a>(
        &mut self,
        time: f64,
        seen_by_user: bool,
        problems: &'a [String],
        failed: bool,
    ) -> Option<Alert<'a>> {
        if failed {
            // The capture can fail between reading its problems and reading its failure flag.
            return (!seen_by_user).then(|| {
                problems
                    .iter()
                    .find(|p| p.starts_with(STOPPED))
                    .and_then(|p| Alert::for_problem(p))
                    .unwrap_or(SAVE_FAILED)
            });
        }
        let alerts: Vec<_> = problems
            .iter()
            .filter(|problem| !problem.starts_with(STOPPED))
            .filter_map(|problem| Alert::for_problem(problem))
            .collect();
        for (title, clear_since) in &mut self.clear_since {
            if !alerts.iter().any(|alert| alert.title == title) {
                if clear_since.is_none() {
                    *clear_since = Some(time);
                }
            } else if clear_since.is_some_and(|since| time - since < 60.0) {
                *clear_since = None;
            }
        }
        self.clear_since.retain(|_, since| since.is_none_or(|since| time - since < 60.0));
        if time < 10.0 || seen_by_user || self.last.is_some_and(|last| time - last < 30.0) {
            return None;
        }
        let alert = alerts.into_iter().find(|alert| !self.clear_since.contains_key(alert.title))?;
        self.last = Some(time);
        self.clear_since.insert(alert.title.to_owned(), None);
        Some(alert)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(state: &mut RecordingAlerts, time: f64, showing: bool, problems: &[&str]) -> Option<String> {
        let problems = problems.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        state.next(time, showing, &problems, false).map(|a| a.title.to_owned())
    }

    #[test]
    fn the_first_ten_seconds_are_quiet() {
        let mut state = RecordingAlerts::default();
        assert_eq!(next(&mut state, 9.99, false, &["A"]), None);
        assert_eq!(next(&mut state, 10.0, false, &["A"]).as_deref(), Some("A"));
    }

    const DISK_FULL: &str = "Recording stopped: the disk is full";

    fn terminal(state: &mut RecordingAlerts, time: f64, showing: bool) -> Option<String> {
        state.next(time, showing, &[DISK_FULL.into()], true).map(|a| a.title.to_owned())
    }

    #[test]
    fn a_terminal_failure_is_announced_in_the_first_ten_seconds() {
        assert_eq!(terminal(&mut RecordingAlerts::default(), 3.0, false).as_deref(), Some(DISK_FULL));
    }

    #[test]
    fn a_terminal_failure_is_announced_five_seconds_after_another_alert() {
        let mut state = RecordingAlerts::default();
        assert!(next(&mut state, 10.0, false, &[MIC_STREAM_STOPPED]).is_some());
        assert_eq!(terminal(&mut state, 15.0, false).as_deref(), Some(DISK_FULL));
    }

    #[test]
    fn a_terminal_failure_is_quiet_if_the_person_can_see_it() {
        assert_eq!(terminal(&mut RecordingAlerts::default(), 20.0, true), None);
    }

    #[test]
    fn a_failed_capture_is_announced_even_without_a_problem_snapshot() {
        let mut state = RecordingAlerts::default();
        assert_eq!(state.next(3.0, false, &[], true).unwrap().title, SAVE_FAILED.title);
    }

    #[test]
    fn muted_samples_do_not_notify_but_a_broken_stream_does() {
        let mut state = RecordingAlerts::default();
        assert_eq!(next(&mut state, 60.0, false, &[NO_MIC_AUDIO]), None);
        assert_eq!(next(&mut state, 120.0, false, &[MIC_DROPPED]), None);
        assert_eq!(
            next(&mut state, 121.0, false, &[MIC_STREAM_STOPPED]).as_deref(),
            Some("Your microphone isn’t being recorded"),
        );
        assert_eq!(next(&mut state, 151.0, false, &[CALL_DROPPED]).as_deref(), Some(CALL_DROPPED));
    }
    #[test]
    fn an_open_recording_needs_no_notification_until_you_look_away() {
        let mut state = RecordingAlerts::default();
        assert_eq!(next(&mut state, 10.0, true, &["A"]), None);
        assert_eq!(next(&mut state, 11.0, false, &["A"]).as_deref(), Some("A"));
    }

    #[test]
    fn distinct_problems_are_announced_at_least_thirty_seconds_apart() {
        let mut state = RecordingAlerts::default();
        assert_eq!(next(&mut state, 10.0, false, &["A", "B"]).as_deref(), Some("A"));
        assert_eq!(next(&mut state, 39.99, false, &["A", "B"]), None);
        assert_eq!(next(&mut state, 40.0, false, &["A", "B"]).as_deref(), Some("B"));
        assert_eq!(next(&mut state, 600.0, false, &["A", "B"]), None);
    }

    #[test]
    fn a_problem_must_be_clear_for_a_full_minute_before_returning() {
        let mut state = RecordingAlerts::default();
        assert!(next(&mut state, 10.0, false, &["A"]).is_some());
        assert_eq!(next(&mut state, 20.0, false, &[]), None);
        assert_eq!(next(&mut state, 79.99, false, &["A"]), None);
        assert_eq!(next(&mut state, 80.0, false, &[]), None);
        assert_eq!(next(&mut state, 140.0, false, &["A"]).as_deref(), Some("A"));
    }

    #[test]
    fn a_changing_amount_of_free_space_is_still_the_same_problem() {
        let mut state = RecordingAlerts::default();
        assert!(next(&mut state, 10.0, false, &["Disk space is running low: 7 MB left"]).is_some());
        assert_eq!(next(&mut state, 45.0, false, &["Disk space is running low: 5 MB left"]), None);
    }
}
