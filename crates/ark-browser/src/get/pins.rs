//! Written by scripts/browser-pins.mjs. Do not edit by hand.

use super::{Pin, Platform};

/// The day the pins were measured.
pub const PINNED_ON: &str = "2026-12-28";

pub const PINS: [Pin; 4] = [
    // Download 201509367 bytes, 395011977 bytes unpacked.
    Pin {
        platform: Platform::MacArm64,
        version: "159.0.8154.112",
        sha256: "5e17989f49537c43cc79c976d395f59fdae24d3e5c819922fd7ead662d9ad743",
        bytes: 201509367,
        exe: "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
    },
    // Download 213195981 bytes, 405720593 bytes unpacked.
    Pin {
        platform: Platform::MacX64,
        version: "159.0.8154.112",
        sha256: "01d22a50096e9d46979845ec0b71ae54c2bc13334a474575ef7c7bd3f6c3a2dd",
        bytes: 213195981,
        exe: "chrome-mac-x64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing",
    },
    // Download 209036698 bytes, 432772500 bytes unpacked.
    Pin {
        platform: Platform::Linux64,
        version: "159.0.8154.112",
        sha256: "6b10f4a9d82f26bff4c2ad4884f3ff955245de7cd8c9ec0745eee485fdd2f4eb",
        bytes: 209036698,
        exe: "chrome-linux64/chrome",
    },
    // Download 218390088 bytes, 476170167 bytes unpacked.
    Pin {
        platform: Platform::Win64,
        version: "159.0.8154.112",
        sha256: "15213afbf51b58d415731ad42d53fac7e2151b534c4325c2b14c5899e9ca9f31",
        bytes: 218390088,
        exe: "chrome-win64/chrome.exe",
    },
];
