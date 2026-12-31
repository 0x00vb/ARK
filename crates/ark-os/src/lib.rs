//! # ark-os
//!
//! What differs between operating systems, behind one API, so the rest of ARK and the apps on
//! it never test for an OS (ADR 0022). Each function does the same thing everywhere and
//! documents what that takes on each system.
//!
//! | Module | For |
//! |---|---|
//! | [`dirs`] | the home, app data and Documents folders; paths as people read them |
//! | [`find`] | a program on `PATH` or where its installer puts it; an installed app |
//! | [`process`] | starting a program the same way everywhere; stopping it with everything it started; whether a process is alive; a windowed app's `PATH` and console; the runtime's own credentials kept out of a child's environment |
//! | [`open`] | a link or a file in the person's default app, never through a shell |
//! | [`ports`] | the TCP ports this runtime listens on itself |
//! | [`lock`] | a file lock that is let go at once when dropped |
//! | [`fs`] | replacing a file atomically; names every OS accepts; files only their owner reads; folders only their owner changes |
//! | [`git`] | asking git about a folder without its hooks or the runtime's environment |
//! | [`http`] | HTTP clients that share one reading of the computer's certificates (feature `http`) |
//! | [`memory`] | how much memory this process may use, a container's cap included |
//! | [`time`] | the current Unix time; the local UTC offset |
//! | [`region`] | the country the computer is set to, for how numbers are written |
//! | [`shell`] | the person's interactive shell, for a terminal |
//! | [`text`] | cutting text to a length for display |
//!
//! Supported: macOS, Windows, and other Unix systems (Linux) through the Unix code.

pub mod dirs;
pub mod find;
pub mod fs;
pub mod git;
#[cfg(feature = "http")]
pub mod http;
pub mod lock;
pub mod memory;
pub mod open;
pub mod ports;
pub mod process;
pub mod region;
pub mod shell;
pub mod text;
pub mod time;
