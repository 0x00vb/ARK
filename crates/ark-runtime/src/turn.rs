//! How one stored turn ends. A turn is written when it begins and rewritten once, when it ends.
//! It is stored as six fields (`cancelled`, `incomplete`, `error`, `pid`, `pid_start`,
//! `ran_out`), and only six combinations of them were ever written: those are the
//! [`TurnOutcome`]s. [`classify`] reads any combination as one of them, in one order.
//! [`transition`] says which event takes which outcome to which, and `Turn::apply` (session.rs)
//! is the only code that writes the fields.

use serde_json::Value;

use crate::session::INTERRUPTED;

/// What a stored turn is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TurnOutcome {
    /// Begun by a process that has not ended it yet. `pid_start` tells that process from a
    /// later one with the same pid.
    Running { pid: u32, pid_start: Option<u64> },
    /// It answered.
    Done,
    /// It answered because it reached its step limit, not because the work was done.
    RanOut,
    /// The person stopped it.
    Stopped,
    /// The process stopped while it ran: the app closed, or it crashed.
    Interrupted,
    /// It ended in an error.
    Failed { error: String },
}

impl TurnOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Running { .. } => "running",
            Self::Done => "done",
            Self::RanOut => "ran out",
            Self::Stopped => "stopped",
            Self::Interrupted => "interrupted",
            Self::Failed { .. } => "failed",
        }
    }

    /// The outcome a stored turn (its JSON as read from the store) is in. It reads the raw
    /// value, so a damaged record reads the way it always did: a pid that is not a number is no
    /// pid, an error that is not text is still an error.
    pub fn of_stored(turn: &Value) -> TurnOutcome {
        classify(&stored(turn, true))
    }

    /// [`of_stored`](TurnOutcome::of_stored) for a turn the conversation already counted as
    /// ended: a pid it still carries is stale, so the other fields decide.
    pub fn of_counted(turn: &Value) -> TurnOutcome {
        classify(&stored(turn, false))
    }
}

fn stored(turn: &Value, with_pid: bool) -> Stored<'_> {
    Stored {
        cancelled: turn["cancelled"] == true,
        failed: turn["incomplete"] == true || !turn["error"].is_null(),
        error: turn["error"].as_str(),
        pid: turn["pid"]
            .as_u64()
            .and_then(|p| u32::try_from(p).ok())
            .filter(|_| with_pid),
        pid_start: turn["pid_start"].as_u64(),
        ran_out: turn["ran_out"] == true,
    }
}

/// What happens to a running turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutcomeEvent {
    /// The harness returned. `interrupted` wins over `cancelled`, which wins over `ran_out`.
    Finish {
        cancelled: bool,
        interrupted: bool,
        ran_out: bool,
    },
    /// The turn ended in an error.
    Fail(String),
    /// Its process is gone and it never ended.
    ProcessGone,
}

/// A change no row of [`transition`] allows.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a turn that is {} cannot take {event:?}", .from.as_str())]
pub struct TurnRefused {
    pub from: TurnOutcome,
    pub event: OutcomeEvent,
}

impl TurnRefused {
    /// A refusal at a call site that has no one to tell: log it and keep the turn as it was.
    /// Never call it while a lock is held, so the `debug_assert` cannot poison it.
    pub fn report(&self, turn: u32) {
        tracing::error!(turn, state = self.from.as_str(), event = ?self.event, "turn change refused");
        debug_assert!(false, "turn {turn}: {self}");
    }
}

/// The one place that says how a turn ends: only a running turn takes an event.
pub fn transition(from: &TurnOutcome, event: &OutcomeEvent) -> Result<TurnOutcome, TurnRefused> {
    use OutcomeEvent as E;
    use TurnOutcome as O;
    let to = match (from, event) {
        (
            O::Running { .. },
            E::Finish {
                interrupted: true, ..
            }
            | E::ProcessGone,
        ) => Some(O::Interrupted),
        (
            O::Running { .. },
            E::Finish {
                cancelled: true, ..
            },
        ) => Some(O::Stopped),
        (O::Running { .. }, E::Finish { ran_out: true, .. }) => Some(O::RanOut),
        (O::Running { .. }, E::Finish { .. }) => Some(O::Done),
        (O::Running { .. }, E::Fail(error)) => Some(O::Failed {
            error: error.clone(),
        }),
        _ => None,
    };
    to.ok_or_else(|| TurnRefused {
        from: from.clone(),
        event: event.clone(),
    })
}

/// The six stored fields, as read. `failed` is `incomplete` or any `error`.
pub(crate) struct Stored<'a> {
    pub(crate) cancelled: bool,
    pub(crate) failed: bool,
    pub(crate) error: Option<&'a str>,
    pub(crate) pid: Option<u32>,
    pub(crate) pid_start: Option<u64>,
    pub(crate) ran_out: bool,
}

/// What a failed turn with no stored reason reads as.
pub(crate) const UNKNOWN_REASON: &str = "unknown reason";

/// The one reading of the fields, in this order: a pid, the interrupted mark, cancelled,
/// failed, ran out, else done. A combination never written (cancelled and incomplete) reads as
/// the first that matches.
pub(crate) fn classify(s: &Stored) -> TurnOutcome {
    if let Some(pid) = s.pid {
        TurnOutcome::Running {
            pid,
            pid_start: s.pid_start,
        }
    } else if s.error == Some(INTERRUPTED) {
        TurnOutcome::Interrupted
    } else if s.cancelled {
        TurnOutcome::Stopped
    } else if s.failed {
        TurnOutcome::Failed {
            error: s.error.unwrap_or(UNKNOWN_REASON).to_string(),
        }
    } else if s.ran_out {
        TurnOutcome::RanOut
    } else {
        TurnOutcome::Done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use OutcomeEvent as E;
    use TurnOutcome as O;

    fn running() -> O {
        O::Running {
            pid: 4242,
            pid_start: Some(7),
        }
    }

    fn finish(cancelled: bool, interrupted: bool, ran_out: bool) -> E {
        E::Finish {
            cancelled,
            interrupted,
            ran_out,
        }
    }

    #[test]
    fn a_running_turn_ends_one_way_per_event() {
        let cases = [
            (finish(false, false, false), O::Done),
            (finish(false, false, true), O::RanOut),
            (finish(true, false, false), O::Stopped),
            (finish(false, true, false), O::Interrupted),
            (finish(true, true, true), O::Interrupted),
            (finish(true, false, true), O::Stopped),
            (E::ProcessGone, O::Interrupted),
            (
                E::Fail("boom".into()),
                O::Failed {
                    error: "boom".into(),
                },
            ),
        ];
        for (event, to) in cases {
            assert_eq!(transition(&running(), &event), Ok(to), "{event:?}");
        }
    }

    #[test]
    fn an_ended_turn_takes_nothing() {
        let ended = [
            O::Done,
            O::RanOut,
            O::Stopped,
            O::Interrupted,
            O::Failed { error: "x".into() },
        ];
        let events = [
            finish(false, false, false),
            finish(true, false, false),
            E::ProcessGone,
            E::Fail("again".into()),
        ];
        for from in &ended {
            for event in &events {
                let refused = transition(from, event).unwrap_err();
                assert_eq!(&refused.from, from);
                assert_eq!(&refused.event, event);
            }
        }
    }

    #[test]
    fn a_refusal_names_the_state_and_the_event() {
        let refused = transition(&O::Done, &E::ProcessGone).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "a turn that is done cannot take ProcessGone"
        );
    }

    #[test]
    #[should_panic(expected = "turn 3: a turn that is stopped cannot take ProcessGone")]
    fn a_reported_refusal_stops_a_debug_build() {
        transition(&O::Stopped, &E::ProcessGone)
            .unwrap_err()
            .report(3);
    }

    fn stored(f: impl FnOnce(&mut Value)) -> TurnOutcome {
        let mut v = serde_json::json!({"cancelled": false, "steered": []});
        f(&mut v);
        TurnOutcome::of_stored(&v)
    }

    #[test]
    fn a_stored_turn_reads_in_one_order() {
        assert_eq!(stored(|_| {}), O::Done);
        assert_eq!(stored(|v| v["ran_out"] = true.into()), O::RanOut);
        assert_eq!(stored(|v| v["cancelled"] = true.into()), O::Stopped);
        assert_eq!(
            stored(|v| {
                v["incomplete"] = true.into();
                v["error"] = "boom".into();
            }),
            O::Failed {
                error: "boom".into()
            }
        );
        assert_eq!(
            stored(|v| {
                v["incomplete"] = true.into();
                v["error"] = INTERRUPTED.into();
            }),
            O::Interrupted
        );
        assert_eq!(
            stored(|v| {
                v["incomplete"] = true.into();
                v["pid"] = 4242.into();
                v["pid_start"] = 7.into();
            }),
            running()
        );
    }

    #[test]
    fn a_combination_never_written_reads_by_the_order() {
        let both = |v: &mut Value| {
            v["cancelled"] = true.into();
            v["incomplete"] = true.into();
        };
        assert_eq!(stored(both), O::Stopped, "cancelled before failed");
        assert_eq!(
            stored(|v| {
                both(v);
                v["error"] = INTERRUPTED.into();
            }),
            O::Interrupted,
            "interrupted before cancelled"
        );
        assert_eq!(
            stored(|v| {
                v["ran_out"] = true.into();
                v["incomplete"] = true.into();
            }),
            O::Failed {
                error: UNKNOWN_REASON.into()
            },
            "failed before ran out, no reason stored"
        );
        assert_eq!(
            stored(|v| {
                v["pid"] = 1.into();
                v["cancelled"] = true.into();
            }),
            O::Running {
                pid: 1,
                pid_start: None
            },
            "a pid first"
        );
    }

    #[test]
    fn a_damaged_record_reads_as_it_always_did() {
        assert_eq!(
            stored(|v| v["error"] = serde_json::json!({"not": "text"})),
            O::Failed {
                error: UNKNOWN_REASON.into()
            },
            "an error that is not text is still an error"
        );
        assert_eq!(
            stored(|v| v["pid"] = u64::MAX.into()),
            O::Done,
            "a pid that does not fit is no pid"
        );
        assert_eq!(
            stored(|v| v["pid"] = "4242".into()),
            O::Done,
            "a pid that is not a number is no pid"
        );
    }
}
