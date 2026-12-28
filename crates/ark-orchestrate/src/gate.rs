//! Whether new work may start, for a process that is about to restart itself.
//!
//! Two atomics and no lock: a flag that says "closing" and a count of callers between "I want
//! to start work" and "the work counts as running". Every way work comes in calls
//! [`Admission::enter`] first and holds the [`Ticket`] until the work is registered. A restart
//! checks that nothing runs, sets the flag, and checks again. Both sides use `SeqCst`, so an
//! `enter` either sees the flag and backs out, or the restart sees its count (or its work).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// See the module docs.
pub struct Admission {
    closed: AtomicBool,
    entering: AtomicUsize,
}

/// Held by work that is being admitted. Dropping it ends the admission.
#[must_use = "work is admitted only while its ticket is held"]
pub struct Ticket<'a>(&'a Admission);

impl Admission {
    pub const fn new() -> Self {
        Self {
            closed: AtomicBool::new(false),
            entering: AtomicUsize::new(0),
        }
    }

    /// A place in the process for new work, or `None` while the process closes to restart.
    pub fn enter(&self) -> Option<Ticket<'_>> {
        self.entering.fetch_add(1, Ordering::SeqCst);
        if self.closed.load(Ordering::SeqCst) {
            self.entering.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(Ticket(self))
    }

    /// How many callers hold a ticket.
    pub fn entering(&self) -> usize {
        self.entering.load(Ordering::SeqCst)
    }

    /// Run `restart` only when `quiet` is true with the gate closed and no ticket held. False:
    /// nothing was closed and `restart` did not run. `restart` ends the process, so the gate
    /// stays closed until then; it opens again only if `restart` returns (a test).
    pub fn restart_when(&self, quiet: impl Fn() -> bool, restart: impl FnOnce()) -> bool {
        if !quiet() {
            return false;
        }
        self.closed.store(true, Ordering::SeqCst);
        if self.entering.load(Ordering::SeqCst) > 0 || !quiet() {
            self.closed.store(false, Ordering::SeqCst);
            return false;
        }
        restart();
        self.closed.store(false, Ordering::SeqCst);
        true
    }
}

impl Default for Admission {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.0.entering.fetch_sub(1, Ordering::SeqCst);
    }
}

static PROCESS: Admission = Admission::new();

/// The process's one gate, shared by every orchestrator and the host.
pub fn admission() -> &'static Admission {
    &PROCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn a_ticket_counts_until_it_drops() {
        let gate = Admission::new();
        assert_eq!(gate.entering(), 0);
        let ticket = gate.enter().unwrap();
        assert_eq!(gate.entering(), 1);
        drop(ticket);
        assert_eq!(gate.entering(), 0);
    }

    #[test]
    fn an_enter_after_the_gate_closed_is_refused_and_leaves_no_count() {
        let gate = Admission::new();
        let ran = gate.restart_when(
            || true,
            || {
                assert!(gate.enter().is_none());
                assert_eq!(gate.entering(), 0);
            },
        );
        assert!(ran);
        assert!(gate.enter().is_some(), "it opens again if restart returns");
    }

    #[test]
    fn a_held_ticket_or_work_that_runs_stops_the_restart() {
        let gate = Admission::new();
        let ticket = gate.enter().unwrap();
        assert!(!gate.restart_when(|| true, || panic!("restarted with a ticket held")));
        drop(ticket);
        assert!(!gate.restart_when(|| false, || panic!("restarted with work running")));
        assert!(gate.enter().is_some(), "a refused restart closes nothing");
    }

    #[test]
    fn work_that_appears_while_the_gate_closes_stops_the_restart() {
        let gate = Admission::new();
        let calls = AtomicUsize::new(0);
        let quiet = || calls.fetch_add(1, Ordering::SeqCst) == 0;
        assert!(!gate.restart_when(quiet, || panic!("restarted over new work")));
        assert!(gate.enter().is_some());
    }

    /// Threads admit work in a loop while another restarts in a loop. The work is "registered"
    /// by a counter that stands for the host's running count. At the moment `restart` runs, and
    /// for as long as it stays closed, none may be registered.
    #[test]
    fn nothing_is_admitted_after_the_check_that_let_the_restart_run() {
        let gate = Admission::new();
        let registered = AtomicUsize::new(0);
        let stop = AtomicBool::new(false);
        let restarts = AtomicUsize::new(0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    while !stop.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                        if let Some(ticket) = gate.enter() {
                            std::thread::yield_now();
                            registered.fetch_add(1, Ordering::SeqCst);
                            drop(ticket);
                            std::thread::yield_now();
                            registered.fetch_sub(1, Ordering::SeqCst);
                        }
                        std::thread::sleep(std::time::Duration::from_micros(50));
                    }
                });
            }
            let mut ran = 0;
            while ran < 200 && std::time::Instant::now() < deadline {
                let did = gate.restart_when(
                    || registered.load(Ordering::SeqCst) == 0,
                    || {
                        for _ in 0..2000 {
                            assert_eq!(
                                registered.load(Ordering::SeqCst),
                                0,
                                "work was admitted after the restart's check"
                            );
                            std::hint::spin_loop();
                        }
                    },
                );
                if did {
                    ran += 1;
                }
                std::thread::yield_now();
            }
            restarts.store(ran, Ordering::SeqCst);
            stop.store(true, Ordering::SeqCst);
        });
        assert!(restarts.load(Ordering::SeqCst) > 0, "no restart ever ran");
    }
}
