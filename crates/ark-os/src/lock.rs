//! A locked file that is unlocked, not only closed, when dropped.

use std::fs::File;

/// A file this process has locked. A program being started shares the open file until its exec,
/// so closing alone would leave the lock with it for a moment. Not for a lock a child is meant
/// to keep.
#[derive(Debug)]
pub struct Locked(pub File);

impl std::ops::Deref for Locked {
    type Target = File;

    fn deref(&self) -> &File {
        &self.0
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}
