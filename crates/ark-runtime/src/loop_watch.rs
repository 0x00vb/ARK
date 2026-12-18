//! Ends a run that goes in circles: the same call three times within ten steps, or the same
//! error text three times (ADR 0154). A change that worked, or a wait, starts the calls over:
//! what a repeat observes may be new.

/// Steps the last repeats are looked for in.
pub(crate) const LOOP_WINDOW: usize = 10;
/// Identical calls, or identical errors, in the window that end the run.
pub(crate) const LOOP_REPEATS: usize = 3;
const ERROR_CHARS: usize = 160;

#[derive(Default)]
pub(crate) struct LoopWatch {
    step: usize,
    calls: Vec<(usize, String, String)>,
    errors: Vec<(usize, String)>,
}

impl LoopWatch {
    /// A new step began (1-based).
    pub(crate) fn begin(&mut self, step: usize) {
        self.step = step;
        let from = step.saturating_sub(LOOP_WINDOW - 1);
        self.calls.retain(|(at, ..)| *at >= from);
        self.errors.retain(|(at, _)| *at >= from);
    }

    /// The model called `action` with the input `digest` names.
    pub(crate) fn call(&mut self, action: &str, digest: &str) {
        self.calls
            .push((self.step, action.to_string(), digest.to_string()));
    }

    /// A call failed with `text`.
    pub(crate) fn error(&mut self, text: &str) {
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            self.errors
                .push((self.step, text.chars().take(ERROR_CHARS).collect()));
        }
    }

    /// Something changed or time passed: earlier calls no longer repeat what they saw.
    pub(crate) fn fresh(&mut self) {
        self.calls.clear();
    }

    /// Why the run is going in circles, if it is.
    pub(crate) fn tripped(&self) -> Option<String> {
        for (_, action, digest) in &self.calls {
            let times = self.calls.iter().filter(|(_, _, d)| d == digest).count();
            if times >= LOOP_REPEATS {
                return Some(format!(
                    "the same call to {action} {times} times in the last {LOOP_WINDOW} steps"
                ));
            }
        }
        for (_, text) in &self.errors {
            let times = self.errors.iter().filter(|(_, t)| t == text).count();
            if times >= LOOP_REPEATS {
                return Some(format!("the same error {times} times: {text}"));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_identical_calls_in_ten_steps_trip() {
        let mut w = LoopWatch::default();
        for step in [1, 4, 9] {
            w.begin(step);
            assert!(w.tripped().is_none());
            w.call("look.read", "d1");
        }
        assert!(w.tripped().unwrap().contains("look.read 3 times"));
    }

    #[test]
    fn different_inputs_and_old_calls_do_not() {
        let mut w = LoopWatch::default();
        for (step, digest) in [(1, "a"), (2, "b"), (3, "c"), (4, "a"), (5, "b")] {
            w.begin(step);
            w.call("look.read", digest);
        }
        assert!(w.tripped().is_none());
        let mut w = LoopWatch::default();
        for step in [1, 5, 12] {
            w.begin(step);
            w.call("look.read", "a");
        }
        assert!(w.tripped().is_none(), "the first call left the window");
    }

    #[test]
    fn a_change_or_a_wait_starts_the_calls_over() {
        let mut w = LoopWatch::default();
        for step in 1..=3 {
            w.begin(step);
            w.call("page.snapshot", "d");
            if step == 2 {
                w.fresh();
            }
        }
        assert!(w.tripped().is_none());
    }

    #[test]
    fn the_same_error_three_times_trips_whatever_the_call() {
        let mut w = LoopWatch::default();
        for step in 1..=3 {
            w.begin(step);
            w.error("  connection   refused ");
        }
        assert!(w.tripped().unwrap().contains("connection refused"));
    }
}
