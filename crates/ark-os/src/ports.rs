//! The TCP ports this runtime listens on itself, so that nothing forwards to them (ADR 0164).

use std::sync::Mutex;

static OURS: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// A listed port. Dropping it takes it off the list.
pub struct Held(u16);

pub fn hold(port: u16) -> Held {
    OURS.lock().unwrap_or_else(|e| e.into_inner()).push(port);
    Held(port)
}

pub fn ours(port: u16) -> bool {
    OURS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&port)
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut all = OURS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = all.iter().position(|p| *p == self.0) {
            all.swap_remove(i);
        }
    }
}
