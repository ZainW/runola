//! A guess at how long a job has left, from how fast it has gone so far, steady enough to show:
//! it waits until there is enough to go on, follows a change of pace gradually, and doesn't
//! go up and down by a few seconds as reports come in.

/// The least time watched before a guess: the first moments (loading a model, say) say more
/// about starting than about how the job goes.
const WATCH_AT_LEAST: f64 = 20.0;
/// The least share of the work seen done before a guess.
const DONE_AT_LEAST: f64 = 0.03;
/// How fast the guess follows a change of pace: in this many seconds it moves about two thirds
/// of the way to where the pace now puts the finish.
const SETTLE: f64 = 30.0;
/// A later finish is shown only once it is this many seconds later than the one shown, so the
/// time left doesn't tick back up. An earlier one is shown at once.
const LATER_BY: f64 = 30.0;

/// Times are seconds on any clock that only goes forward.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimeLeft {
    /// When the job was first seen, and how much of it was done then: work done before (kept
    /// from an earlier try, say) took no time now.
    from: Option<(f64, f64)>,
    /// The last report, when it came and how much was done.
    last: Option<(f64, f64)>,
    /// When the job should finish, smoothed.
    finish: Option<f64>,
    /// When it is shown to finish.
    shown: Option<f64>,
}

impl TimeLeft {
    /// Takes in that `done` of the work (from 0 to 1) was done at `now`.
    pub fn observe(&mut self, now: f64, done: f64) {
        let mut done = done.clamp(0.0, 1.0);
        if let Some((_, before)) = self.last {
            if done + 0.01 < before {
                // Clearly less done than before is the job begun again: its pace so far says nothing.
                *self = Self::default();
            } else {
                done = done.max(before);
            }
        }
        let (since, done_then) = *self.from.get_or_insert((now, done));
        let previous = self.last.replace((now, done));
        if done >= 1.0 {
            // Nothing is left, so nothing is shown as left.
            (self.finish, self.shown) = (None, None);
            return;
        }
        let (watched, gained) = (now - since, done - done_then);
        if watched < WATCH_AT_LEAST || gained < DONE_AT_LEAST {
            return;
        }
        let guess = now + (1.0 - done) * watched / gained;
        let finish = match (self.finish, previous) {
            (Some(finish), Some((then, _))) => {
                let follow = 1.0 - (-(now - then).max(0.0) / SETTLE).exp();
                finish + (guess - finish) * follow
            }
            _ => guess,
        };
        self.finish = Some(finish);
        self.shown = Some(match self.shown {
            // A little later is held back, unless what is shown is about to run out.
            Some(shown) if finish > shown && finish < shown + LATER_BY && shown > now + LATER_BY => shown,
            _ => finish,
        });
    }

    /// Seconds left at `now`, once there is enough to go on. `None` before then, and once the
    /// guess has run out with the job still going: it was wrong, and a zero would say so.
    pub fn left(&self, now: f64) -> Option<f64> {
        self.shown.map(|finish| finish - now).filter(|left| *left > 0.0)
    }
}

/// "about 3 min left", "less than a minute left", "about 1 h 20 min left".
pub fn words(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round() as u64;
    match minutes {
        _ if seconds < 60.0 => "less than a minute left".to_owned(),
        0..=59 => format!("about {} min left", minutes.max(1)),
        // Past the hour, to the nearest five minutes: nobody needs more than that.
        _ => {
            let minutes = (minutes + 2) / 5 * 5;
            match minutes % 60 {
                0 => format!("about {} h left", minutes / 60),
                rest => format!("about {} h {rest} min left", minutes / 60),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reports from a job of about `seconds`, one for each piece of work done, the pieces taking
    /// from a fifth to nearly twice the usual time, as chunks of speech of uneven length do.
    fn uneven(seconds: f64, until: f64) -> Vec<(f64, Option<f64>)> {
        let mut estimate = TimeLeft::default();
        let mut seen = Vec::new();
        let (mut now, mut done, mut seed) = (0.0, 0.0, 7u64);
        let piece = 1.0 / 400.0;
        while now <= until && done < 1.0 {
            estimate.observe(now, done);
            seen.push((now, estimate.left(now)));
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let pace = 0.2 + 1.6 * (seed >> 33) as f64 / (1u64 << 31) as f64;
            now += seconds * piece * pace;
            done += piece;
        }
        seen
    }

    /// Reports every two seconds from a job of `seconds` going at a steady pace.
    fn steady(seconds: f64, until: f64) -> Vec<(f64, Option<f64>)> {
        let mut estimate = TimeLeft::default();
        let mut seen = Vec::new();
        let mut now = 0.0;
        while now <= until {
            estimate.observe(now, now / seconds);
            seen.push((now, estimate.left(now)));
            now += 2.0;
        }
        seen
    }

    #[test]
    fn nothing_is_guessed_until_there_is_enough_to_go_on() {
        let mut estimate = TimeLeft::default();
        estimate.observe(0.0, 0.0);
        estimate.observe(10.0, 0.2);
        assert_eq!(estimate.left(10.0), None, "ten seconds is too soon");
        let mut slow = TimeLeft::default();
        slow.observe(0.0, 0.0);
        slow.observe(40.0, 0.01);
        assert_eq!(slow.left(40.0), None, "a share of a percent is too little");
        estimate.observe(25.0, 0.25);
        let left = estimate.left(25.0).unwrap();
        assert!((left - 75.0).abs() < 0.01, "a quarter done in 25 s leaves 75 s: {left}");
    }

    #[test]
    fn a_steady_job_counts_down_to_about_when_it_ends() {
        let seen = steady(600.0, 590.0);
        let guesses: Vec<(f64, f64)> = seen.into_iter().filter_map(|(at, left)| Some((at, left?))).collect();
        assert!(guesses.first().unwrap().0 <= 24.0, "a guess as soon as there is enough to go on");
        for (at, left) in &guesses {
            assert!((at + left - 600.0).abs() < 1.0, "at {at} s: {left} s left");
        }
    }

    #[test]
    fn an_uneven_pace_never_sends_the_time_left_back_up_by_a_little() {
        let seen = uneven(900.0, 880.0);
        let guesses: Vec<(f64, f64)> = seen.into_iter().filter_map(|(at, left)| Some((at, left?))).collect();
        for pair in guesses.windows(2) {
            let ((then, before), (now, after)) = (pair[0], pair[1]);
            let (was, is) = (then + before, now + after);
            // Only in its last half minute may the finish move later by a little.
            let ending = was - now <= LATER_BY;
            assert!(
                is <= was + 0.001 || is >= was + LATER_BY || ending,
                "the finish moved later a little: {was} to {is}"
            );
        }
        // Shown as minutes, it only ever goes down.
        let minutes: Vec<String> = guesses.iter().map(|(_, left)| words(*left)).collect();
        let mut distinct = minutes.clone();
        distinct.dedup();
        let as_number = |w: &str| w.split(' ').nth(1).and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
        assert!(distinct.windows(2).all(|w| as_number(&w[1]) <= as_number(&w[0])), "{distinct:?}");
        let (at, left) = guesses[guesses.len() / 2];
        assert!((at + left - 900.0).abs() < 90.0, "still about right: {left} s left at {at} s");
        assert!(guesses.len() > 300, "and a guess nearly all the way: {}", guesses.len());
    }

    #[test]
    fn a_change_of_pace_is_followed_gradually_and_a_much_later_finish_is_shown() {
        let mut estimate = TimeLeft::default();
        // Ten minutes' work at a steady pace for two minutes, then half as fast.
        let mut done = 0.0;
        let mut now = 0.0;
        while now < 120.0 {
            estimate.observe(now, done);
            now += 2.0;
            done += 2.0 / 600.0;
        }
        let before = estimate.left(now - 2.0).unwrap();
        assert!((before - 482.0).abs() < 1.0, "on pace: {before}");
        let mut lefts = Vec::new();
        while now < 300.0 {
            estimate.observe(now, done);
            lefts.push(estimate.left(now).unwrap());
            now += 2.0;
            done += 1.0 / 600.0;
        }
        let jumps: Vec<f64> = lefts.windows(2).map(|w| w[1] - w[0]).filter(|step| *step > 0.0).collect();
        assert!(!jumps.is_empty(), "the slower pace is shown in the end");
        assert!(jumps.iter().all(|step| *step >= LATER_BY - 2.0), "and only ever in a clear step: {jumps:?}");
        // Halfway through, two thirds of the work remains at the new pace: about 13 minutes,
        // which the guess approaches from the old one without going past it.
        let last = *lefts.last().unwrap();
        assert!(last > 480.0 - 180.0 && last < 900.0, "{last}");
    }

    #[test]
    fn work_done_before_doesnt_count_as_fast_progress() {
        let mut estimate = TimeLeft::default();
        // Picked up at 60%, from an earlier try.
        estimate.observe(0.0, 0.6);
        estimate.observe(30.0, 0.7);
        let left = estimate.left(30.0).unwrap();
        assert!((left - 90.0).abs() < 0.01, "10% in 30 s leaves 30% in 90 s: {left}");
    }

    #[test]
    fn starting_again_forgets_the_old_pace() {
        let mut estimate = TimeLeft::default();
        estimate.observe(0.0, 0.0);
        estimate.observe(30.0, 0.5);
        assert!(estimate.left(30.0).is_some());
        estimate.observe(32.0, 0.495);
        assert!(estimate.left(32.0).is_some(), "a hair less is the same job, reported unevenly");
        estimate.observe(34.0, 0.1);
        assert_eq!(estimate.left(34.0), None, "begun again: nothing to go on yet");
    }

    #[test]
    fn a_guess_that_runs_out_says_nothing_rather_than_zero() {
        let mut estimate = TimeLeft::default();
        estimate.observe(0.0, 0.0);
        estimate.observe(30.0, 0.5);
        assert!(estimate.left(59.0).is_some());
        assert_eq!(estimate.left(61.0), None);
    }

    #[test]
    fn nothing_is_left_once_it_is_all_done() {
        let mut estimate = TimeLeft::default();
        estimate.observe(0.0, 0.0);
        estimate.observe(30.0, 0.5);
        assert!(estimate.left(30.0).is_some());
        estimate.observe(35.0, 1.0);
        assert_eq!(estimate.left(35.0), None);
    }

    #[test]
    fn time_left_in_words() {
        assert_eq!(words(20.0), "less than a minute left");
        assert_eq!(words(61.0), "about 1 min left");
        assert_eq!(words(150.0), "about 3 min left");
        assert_eq!(words(59.0 * 60.0), "about 59 min left");
        assert_eq!(words(3600.0), "about 1 h left");
        assert_eq!(words(80.0 * 60.0 + 40.0), "about 1 h 20 min left");
        assert_eq!(words(119.0 * 60.0), "about 2 h left");
    }
}
