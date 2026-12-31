// The attacks of `plugin-attacks.mjs` inside a locally built ARK Desktop window, on a Mac. Not part of
// the page suite: it opens a window for a few seconds.
//
//   TAURI_CONFIG='{"identifier":"dev.aiark.hostiletest"}' cargo build    (in ark-desktop)
//   node plugin-wall-window.mjs <ark-desktop>/target/debug/ark-desktop <ark-desktop>/ui
//
// The identifier of its own keeps an ARK that is open from taking its place. It gets a store and a
// home in a temporary folder, and a copy of Desktop's page files with the test added to them.

import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { appendFile, cp, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import http from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { attack, CLEANED, listen, listener } from "./plugin-attacks.mjs";

const [program, ui] = process.argv.slice(2);
assert.ok(program && ui, "usage: node plugin-wall-window.mjs <ark-desktop> <its ui folder>");
const out = await listener(), got = {}, start = Date.now();
let finished;
const done = new Promise((end) => { finished = end; });
const reports = http.createServer(async (request, answer) => {
  let body = "";
  for await (const part of request) body += part;
  answer.writeHead(200, { "access-control-allow-origin": "*" });
  answer.end();
  const { phase, ...said } = JSON.parse(body);
  got[phase] = { ...said, outside: [...out.outside].sort(), after: `${Math.round((Date.now() - start) / 1000)} s` };
  out.outside.clear();
  if (phase === "control" || phase === "error") finished();
});
const report = await listen(reports);

// What the page runs. `ipc:` is how Desktop's page reaches the runtime.
const harness = `
const code = ${JSON.stringify(attack(out.there, "ipc://localhost/ark_call"))};
const tell = (body) => fetch("${report}", { method: "POST", body: JSON.stringify(body) });
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
let heard = 0;
new BroadcastChannel("ark").onmessage = () => heard++;
const walled = async (file) => {
  const { runPlugin } = await import(file);
  const said = [], ended = [];
  const plugin = runPlugin(code, { onSaid: (value) => said.push(value), onEnded: (why) => ended.push(why) });
  for (let left = 300; left && !said.length && !ended.length; left--) await wait(100);
  await wait(2000);
  const answer = { said: [...said], ended: [...ended] };
  plugin.stop();
  return answer;
};
const plain = async () => {
  const answer = await new Promise((done) => {
    new Worker(URL.createObjectURL(new Blob([code]))).onmessage = (event) => done({ said: [JSON.parse(event.data)], ended: [] });
    setTimeout(done, 40000, { said: [], ended: ["no answer"] });
  });
  await wait(2000);
  return answer;
};
(async () => {
  try {
    // The control is last: nothing of it can arrive late and be counted against the wall.
    for (const [phase, run] of [["wall", () => walled("../js/plugin-run.js")], ["frame", () => walled("./frame-only.js")], ["control", plain]]) {
      heard = 0;
      const answer = await run();
      await tell({ phase, ...answer, heard, page: location.href });
    }
  } catch (error) { await tell({ phase: "error", said: String(error) }); }
})();
`;

const temporary = await mkdtemp(join(tmpdir(), "ark-plugin-wall-"));
const files = join(temporary, "ui"), home = join(temporary, "home");
await cp(resolve(ui), files, { recursive: true, filter: (path) => !path.endsWith("node_modules") });
await mkdir(home);
await writeFile(join(files, "hostile-harness.js"), harness);
await appendFile(join(files, "desktop.js"), '\nimport "./hostile-harness.js";\n');
const runner = await readFile(new URL("../../web/js/plugin-run.js", import.meta.url), "utf8");
const frameOnly = runner.replace(CLEANED, () => "code").replace('"./plugin-frame.js"', '"../js/plugin-frame.js"');
assert.ok(frameOnly !== runner && !frameOnly.includes(CLEANED) && frameOnly.includes('"../js/plugin-frame.js"'), "plugin-run.js changed");
await writeFile(join(files, "frame-only.js"), frameOnly);

const app = spawn(resolve(program), [], {
  cwd: temporary,
  env: { PATH: "/usr/bin:/bin", TMPDIR: tmpdir(), HOME: home, CFFIXED_USER_HOME: home, ARK_DESKTOP_HOME: join(temporary, "store"), ARK_UI_ASSETS: files },
  stdio: ["ignore", "inherit", "inherit"],
});
const gone = new Promise((end) => app.on("exit", end));
try {
  const late = new Promise((_, no) => setTimeout(no, 400_000, new Error("the window did not finish")).unref());
  await Promise.race([done, late, gone.then((code) => { throw new Error(`ARK Desktop ended early (${code})`); })]);
} finally {
  if (!got.control) console.log("heard since the last report:", [...out.outside]);
  app.kill();
  await gone;
  console.log(JSON.stringify(got, null, 2));
  reports.close();
  out.close();
  await rm(temporary, { recursive: true, force: true });
}

const { wall, frame, control } = got;
for (const way of ["/fetch", "/xhr", "/socket", "/events", "/import", "a connection", "a name"]) assert.ok(control?.outside.includes(way), `the control did not hear ${way}`);
assert.equal(control.heard, 1);
assert.deepEqual([wall.said, wall.ended, wall.outside, wall.heard], [[{}], [], [], 0], "nothing a plugin tried worked");
assert.deepEqual([frame.said.length, frame.outside, frame.heard], [1, [], 0], "the frame's policy holds alone");
console.log("PASS: nothing got out of the window");
