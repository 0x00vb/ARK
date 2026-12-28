#!/usr/bin/env node
// Measures the Chrome for Testing pins in crates/ark-browser/src/get/pins.rs and prints the new file.
//
//   node scripts/browser-pins.mjs <scratch>   scratch: a folder that does not exist yet, or is empty
//   node scripts/browser-pins.mjs --age       how old the pins in the tree are
//
// For each platform it downloads the Stable archive twice, into two new folders under scratch.
// A pin is printed only when both sha256 agree, the size equals Content-Length and the md5
// equals the object's x-goog-hash. The md5 comes from the same host as the archive, so it
// catches a broken transfer, not a hostile host: the sha256 reviewed in the commit is the
// trust anchor. The archives are deleted before the script ends.
import { createHash } from "node:crypto";
import { createWriteStream } from "node:fs";
import { mkdir, open, readdir, readFile, rm, stat } from "node:fs/promises";
import { dirname, join } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { fileURLToPath } from "node:url";

const FEED = "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json";
const BASE = "https://storage.googleapis.com/chrome-for-testing-public";
const PINS_RS = join(dirname(fileURLToPath(import.meta.url)), "..", "crates/ark-browser/src/get/pins.rs");

const PLATFORMS = [
  ["MacArm64", "mac-arm64", "chrome-mac-arm64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"],
  ["MacX64", "mac-x64", "chrome-mac-x64/Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing"],
  ["Linux64", "linux64", "chrome-linux64/chrome"],
  ["Win64", "win64", "chrome-win64/chrome.exe"],
];

const log = (...a) => console.error(...a);
const fail = (why) => {
  log(`browser-pins: ${why}`);
  process.exit(1);
};

async function pinnedOn() {
  const text = await readFile(PINS_RS, "utf8").catch(() => "");
  return /PINNED_ON: &str = "(\d{4}-\d{2}-\d{2})"/.exec(text)?.[1];
}

const days = (from) => Math.floor((Date.now() - Date.parse(from)) / 86_400_000);

/// Downloads `url` into `file`. Returns its sha256, md5, size and the headers that vouch for it.
async function download(url, file) {
  const response = await fetch(url, { redirect: "error" });
  if (!response.ok) fail(`${url}: HTTP ${response.status}`);
  const length = Number(response.headers.get("content-length"));
  const sha = createHash("sha256");
  const md5 = createHash("md5");
  let bytes = 0;
  const hashing = async function* (source) {
    for await (const chunk of source) {
      sha.update(chunk);
      md5.update(chunk);
      bytes += chunk.length;
      yield chunk;
    }
  };
  await pipeline(Readable.fromWeb(response.body), hashing, createWriteStream(file));
  const googleMd5 = /md5=([^,\s]+)/.exec(response.headers.get("x-goog-hash") ?? "")?.[1];
  if (!length || bytes !== length) fail(`${url}: ${bytes} bytes read, Content-Length ${length}`);
  if (!googleMd5) fail(`${url}: no md5 in x-goog-hash`);
  return { sha256: sha.digest("hex"), md5: md5.digest("hex"), bytes, googleMd5Hex: Buffer.from(googleMd5, "base64").toString("hex") };
}

/// The names and uncompressed sizes in a zip's central directory. Zip64 is refused.
async function entries(file) {
  const handle = await open(file, "r");
  try {
    const { size } = await handle.stat();
    const tailLength = Math.min(size, 65_557);
    const tail = Buffer.alloc(tailLength);
    await handle.read(tail, 0, tailLength, size - tailLength);
    const end = tail.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]));
    if (end < 0) fail(`${file}: not a zip`);
    const count = tail.readUInt16LE(end + 10);
    const directorySize = tail.readUInt32LE(end + 12);
    const directoryAt = tail.readUInt32LE(end + 16);
    if (count === 0xffff || directorySize === 0xffffffff || directoryAt === 0xffffffff) fail(`${file}: zip64 is not supported`);
    const directory = Buffer.alloc(directorySize);
    await handle.read(directory, 0, directorySize, directoryAt);
    const found = [];
    for (let at = 0, n = 0; n < count; n++) {
      if (directory.readUInt32LE(at) !== 0x02014b50) fail(`${file}: broken central directory`);
      const uncompressed = directory.readUInt32LE(at + 24);
      const nameLength = directory.readUInt16LE(at + 28);
      const extraLength = directory.readUInt16LE(at + 30);
      const commentLength = directory.readUInt16LE(at + 32);
      if (uncompressed === 0xffffffff) fail(`${file}: zip64 entry`);
      found.push({ name: directory.toString("utf8", at + 46, at + 46 + nameLength), uncompressed });
      at += 46 + nameLength + extraLength + commentLength;
    }
    return found;
  } finally {
    await handle.close();
  }
}

async function empty(folder) {
  const names = await readdir(folder).catch((e) => (e.code === "ENOENT" ? [] : fail(`${folder}: ${e.message}`)));
  if (names.length) fail(`${folder} is not empty: use a new folder`);
}

if (process.argv[2] === "--age") {
  const on = await pinnedOn();
  console.log(on ? `pinned on ${on}, ${days(on)} days ago` : "no pins yet"); // vstack-ok: the script's own output
  process.exit(0);
}

const scratch = process.argv[2];
if (!scratch) fail("usage: node scripts/browser-pins.mjs <scratch folder> | --age");
await empty(scratch);
const before = await pinnedOn();
if (before) log(`current pins: pinned on ${before}, ${days(before)} days ago`);

const feed = await (await fetch(FEED)).json();
const stable = feed.channels?.Stable;
if (!stable?.version) fail("the feed has no Stable channel");
const version = stable.version;
log(`Stable ${version}`);

const rows = [];
for (const [variant, platform, exe] of PLATFORMS) {
  const url = `${BASE}/${version}/${platform}/chrome-${platform}.zip`;
  const listed = stable.downloads.chrome.find((d) => d.platform === platform)?.url;
  if (listed !== url) fail(`${platform}: the feed lists ${listed}, ARK builds ${url}`);
  const runs = [];
  let unpacked = 0;
  for (const run of ["a", "b"]) {
    const folder = join(scratch, `${platform}-${run}`);
    await mkdir(folder, { recursive: true });
    const file = join(folder, "archive.zip");
    log(`${platform} ${run}: downloading`);
    const got = await download(url, file);
    if (got.md5 !== got.googleMd5Hex) fail(`${platform} ${run}: md5 ${got.md5} is not x-goog-hash ${got.googleMd5Hex}`);
    if (run === "a") {
      const names = await entries(file);
      if (!names.some((e) => e.name === exe)) fail(`${platform}: ${exe} is not in the archive`);
      unpacked = names.reduce((sum, e) => sum + e.uncompressed, 0);
    }
    runs.push(got);
    await rm(file);
  }
  if (runs[0].sha256 !== runs[1].sha256) fail(`${platform}: two downloads gave different sha256`);
  if (runs[0].bytes !== runs[1].bytes) fail(`${platform}: two downloads gave different sizes`);
  log(`${platform}: ${runs[0].bytes} bytes, unpacked ${unpacked} bytes, sha256 ${runs[0].sha256}`);
  rows.push({ variant, exe, bytes: runs[0].bytes, unpacked, sha256: runs[0].sha256 });
}
await rm(scratch, { recursive: true });

const today = new Date().toISOString().slice(0, 10);
const pins = rows
  .map(
    (r) => `    // Download ${r.bytes} bytes, ${r.unpacked} bytes unpacked.
    Pin {
        platform: Platform::${r.variant},
        version: "${version}",
        sha256: "${r.sha256}",
        bytes: ${r.bytes},
        exe: "${r.exe}",
    },`,
  )
  .join("\n");
process.stdout.write(`//! Written by scripts/browser-pins.mjs. Do not edit by hand.

use super::{Pin, Platform};

/// The day the pins were measured.
pub const PINNED_ON: &str = "${today}";

pub const PINS: [Pin; ${rows.length}] = [
${pins}
];
`);
