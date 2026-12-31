//! The live state of one chat turn. A turn is born running; it lets go of its chat when it
//! ends (the next message may start), and then says so to the windows. A turn that dies is
//! ended by its supervisor instead. The slot of a chat and this cell outlive each other: the
//! slot is freed before the announcement, and the cell survives a poisoned slot lock.
//!
//! [`transition`] is the one place that says which event takes which state to which, and
//! [`end`] is the one writer of the slot and of the cell after the turn began
//! (`Host::start_turn_with` fills the slot).

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, MutexGuard};

use super::Running;

/// Where a turn is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TurnState {
    /// It runs and holds its chat's slot.
    Running,
    /// It let go of the slot; the windows are not told yet.
    Released,
    /// The windows were told it ended, or its supervisor told them it crashed.
    Ended,
}

impl TurnState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Released => "released",
            Self::Ended => "ended",
        }
    }

    fn bits(self) -> u8 {
        match self {
            Self::Running => 0,
            Self::Released => 1,
            Self::Ended => 2,
        }
    }

    fn of(bits: u8) -> Self {
        match bits {
            0 => Self::Running,
            1 => Self::Released,
            _ => Self::Ended,
        }
    }
}

/// What happens to a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TurnEvent {
    /// It finished its work and frees its chat, under the lock that moves the windows.
    Release,
    /// The windows were told it ended.
    Announce,
    /// Its task died before it said so.
    Crash,
}

/// A change no row of [`transition`] allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TurnRefused {
    pub(super) from: TurnState,
    pub(super) event: TurnEvent,
}

impl std::fmt::Display for TurnRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "a turn that is {} cannot take {:?}",
            self.from.as_str(),
            self.event
        )
    }
}

impl TurnRefused {
    /// A refusal at a call site that has no one to tell: log it and keep the state. Never call
    /// it while a lock is held, so the `debug_assert` cannot poison it.
    pub(super) fn report(&self, session: &str) {
        tracing::error!(session, state = self.from.as_str(), event = ?self.event, "turn change refused");
        debug_assert!(false, "turn of {session}: {self}");
    }
}

/// The one place that says how a turn moves. A crash after the announcement changes nothing:
/// the turn had said it ended.
pub(super) fn transition(from: TurnState, event: TurnEvent) -> Result<TurnState, TurnRefused> {
    use TurnEvent as E;
    use TurnState as S;
    match (from, event) {
        (S::Running, E::Release) => Ok(S::Released),
        (S::Released, E::Announce) => Ok(S::Ended),
        (S::Running | S::Released | S::Ended, E::Crash) => Ok(S::Ended),
        _ => Err(TurnRefused { from, event }),
    }
}

/// A turn's state, shared by its slot, its task and its supervisor. Atomic, so it moves while
/// the slot's lock is poisoned.
#[derive(Debug)]
pub(super) struct TurnCell(AtomicU8);

impl TurnCell {
    pub(super) fn new() -> Self {
        Self(AtomicU8::new(TurnState::Running.bits()))
    }

    #[cfg(test)]
    fn state(&self) -> TurnState {
        TurnState::of(self.0.load(Ordering::SeqCst))
    }

    /// Move by `event`; the state it was in, or the refusal with the state unchanged.
    fn apply(&self, event: TurnEvent) -> Result<TurnState, TurnRefused> {
        self.0
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |bits| {
                transition(TurnState::of(bits), event)
                    .ok()
                    .map(TurnState::bits)
            })
            .map(TurnState::of)
            .map_err(|bits| TurnRefused {
                from: TurnState::of(bits),
                event,
            })
    }
}

/// Apply `event` to `turn` and, under the chat's slot lock, free the slot if it holds this
/// turn (a release or a crash; a new turn that took the slot meanwhile keeps it). The lock is
/// dropped before this returns: report a refusal after it. Returns the state the turn was in,
/// so a crash can tell it had already ended.
pub(super) fn end(
    turn: &Arc<TurnCell>,
    event: TurnEvent,
    mut slot: MutexGuard<'_, Option<Running>>,
) -> Result<TurnState, TurnRefused> {
    let was = turn.apply(event)?;
    let holds = slot.as_ref().is_some_and(|r| Arc::ptr_eq(&r.state, turn));
    if holds && matches!(event, TurnEvent::Release | TurnEvent::Crash) {
        *slot = None;
    }
    Ok(was)
}

/// A chat with a turn that has not left it, and without.
#[cfg(test)]
pub(super) fn occupy(slot: &std::sync::Mutex<Option<Running>>, held: bool) {
    *slot.lock().unwrap() = held.then(|| Running {
        ctl: super::TurnControl::new(),
        input: "hi".into(),
        state: Arc::new(TurnCell::new()),
        peer: false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_interact::TurnControl;
    use std::sync::Mutex;
    use TurnEvent as E;
    use TurnState as S;

    #[test]
    fn a_turn_moves_one_way() {
        let rows = [
            (S::Running, E::Release, Ok(S::Released)),
            (S::Released, E::Announce, Ok(S::Ended)),
            (S::Running, E::Crash, Ok(S::Ended)),
            (S::Released, E::Crash, Ok(S::Ended)),
            (S::Ended, E::Crash, Ok(S::Ended)),
            (
                S::Running,
                E::Announce,
                Err(TurnRefused {
                    from: S::Running,
                    event: E::Announce,
                }),
            ),
            (
                S::Released,
                E::Release,
                Err(TurnRefused {
                    from: S::Released,
                    event: E::Release,
                }),
            ),
            (
                S::Ended,
                E::Release,
                Err(TurnRefused {
                    from: S::Ended,
                    event: E::Release,
                }),
            ),
            (
                S::Ended,
                E::Announce,
                Err(TurnRefused {
                    from: S::Ended,
                    event: E::Announce,
                }),
            ),
        ];
        for (from, event, to) in rows {
            assert_eq!(transition(from, event), to, "{from:?} {event:?}");
        }
    }

    #[test]
    #[should_panic(expected = "a turn that is ended cannot take Release")]
    fn a_reported_refusal_stops_a_debug_build() {
        transition(S::Ended, E::Release).unwrap_err().report("s1");
    }

    fn running(cell: &Arc<TurnCell>) -> Running {
        Running {
            ctl: TurnControl::new(),
            input: "hi".into(),
            state: cell.clone(),
            peer: false,
        }
    }

    fn slot_of(cell: &Arc<TurnCell>) -> Mutex<Option<Running>> {
        Mutex::new(Some(running(cell)))
    }

    #[test]
    fn a_turn_that_ends_in_order_frees_its_slot_once() {
        let cell = Arc::new(TurnCell::new());
        let slot = slot_of(&cell);
        assert_eq!(end(&cell, E::Release, slot.lock().unwrap()), Ok(S::Running));
        assert!(slot.lock().unwrap().is_none());
        assert_eq!(cell.state(), S::Released);
        assert_eq!(
            end(&cell, E::Announce, slot.lock().unwrap()),
            Ok(S::Released)
        );
        assert_eq!(cell.state(), S::Ended);
    }

    #[test]
    fn a_crash_while_running_frees_the_slot() {
        let cell = Arc::new(TurnCell::new());
        let slot = slot_of(&cell);
        assert_eq!(end(&cell, E::Crash, slot.lock().unwrap()), Ok(S::Running));
        assert!(slot.lock().unwrap().is_none());
        assert_eq!(cell.state(), S::Ended);
    }

    #[test]
    fn a_crash_after_the_release_leaves_the_turn_that_took_the_slot() {
        let cell = Arc::new(TurnCell::new());
        let slot = slot_of(&cell);
        end(&cell, E::Release, slot.lock().unwrap()).unwrap();
        let next = Arc::new(TurnCell::new());
        *slot.lock().unwrap() = Some(running(&next));
        assert_eq!(end(&cell, E::Crash, slot.lock().unwrap()), Ok(S::Released));
        assert!(
            slot.lock()
                .unwrap()
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&r.state, &next)),
            "the new turn keeps its slot"
        );
        assert_eq!(cell.state(), S::Ended);
        assert_eq!(next.state(), S::Running);
    }

    #[test]
    fn a_crash_after_the_announcement_says_it_was_over() {
        let cell = Arc::new(TurnCell::new());
        let slot = slot_of(&cell);
        end(&cell, E::Release, slot.lock().unwrap()).unwrap();
        end(&cell, E::Announce, slot.lock().unwrap()).unwrap();
        assert_eq!(end(&cell, E::Crash, slot.lock().unwrap()), Ok(S::Ended));
    }

    #[test]
    fn a_refused_event_changes_neither_the_cell_nor_the_slot() {
        let cell = Arc::new(TurnCell::new());
        let slot = slot_of(&cell);
        let refused = end(&cell, E::Announce, slot.lock().unwrap()).unwrap_err();
        assert_eq!(refused.from, S::Running);
        assert_eq!(cell.state(), S::Running);
        assert!(slot.lock().unwrap().is_some());
    }

    #[test]
    fn a_poisoned_slot_still_ends_the_turn() {
        let cell = Arc::new(TurnCell::new());
        let slot = Arc::new(slot_of(&cell));
        let held = slot.clone();
        let _ = std::thread::spawn(move || {
            let _guard = held.lock().unwrap();
            panic!("a window died holding the slot");
        })
        .join();
        let guard = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(end(&cell, E::Crash, guard), Ok(S::Running));
        assert!(slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none());
    }
}
