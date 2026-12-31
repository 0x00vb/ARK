//! A place among the running tasks: there is one while this computer has memory for it
//! ([`ark_os::memory::room`]), first come first served. The person's own turn never waits.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ark_os::memory::Room;
use tokio::sync::Notify;
use tokio::time::Instant;

/// How long a task that just started is counted on top of what the computer says is free: its
/// programs take a moment to show there.
const SETTLE: Duration = Duration::from_secs(10);

/// How often the first in line looks again.
const LOOK: Duration = Duration::from_millis(500);

pub(super) struct Places {
    room: Room,
    /// Held by the first in line; the rest wait for it in turn.
    line: tokio::sync::Mutex<()>,
    /// The places taken, each with when.
    taken: Mutex<(u64, HashMap<u64, Instant>)>,
    freed: Notify,
}

/// Held while a task runs.
pub(super) struct Place {
    places: Arc<Places>,
    number: u64,
}

impl Drop for Place {
    fn drop(&mut self) {
        self.places.taken.lock().unwrap().1.remove(&self.number);
        self.places.freed.notify_one();
    }
}

impl Places {
    pub(super) fn new(room: Room) -> Arc<Self> {
        Arc::new(Places {
            room,
            line: Default::default(),
            taken: Default::default(),
            freed: Notify::new(),
        })
    }

    /// A place whatever the memory: the person is waiting.
    pub(super) fn take_now(self: &Arc<Self>) -> Place {
        self.add(&mut self.taken.lock().unwrap())
    }

    /// A place, when nothing is in line and there is memory for it.
    pub(super) fn try_take(self: &Arc<Self>) -> Option<Place> {
        let _first = self.line.try_lock().ok()?;
        self.fitting()
    }

    /// Wait in line for a place.
    pub(super) async fn take(self: &Arc<Self>) -> Place {
        let _first = self.line.lock().await;
        loop {
            if let Some(place) = self.fitting() {
                return place;
            }
            tokio::select! {
                _ = self.freed.notified() => {}
                _ = tokio::time::sleep(LOOK) => {}
            }
        }
    }

    /// With nothing running there is always one, so work never stops for good.
    fn fitting(self: &Arc<Self>) -> Option<Place> {
        let mut taken = self.taken.lock().unwrap();
        let new = taken.1.values().filter(|t| t.elapsed() < SETTLE).count();
        (taken.1.is_empty() || (self.room)() > new as i64).then(|| self.add(&mut taken))
    }

    fn add(self: &Arc<Self>, taken: &mut (u64, HashMap<u64, Instant>)) -> Place {
        taken.0 += 1;
        taken.1.insert(taken.0, Instant::now());
        Place {
            places: self.clone(),
            number: taken.0,
        }
    }
}
