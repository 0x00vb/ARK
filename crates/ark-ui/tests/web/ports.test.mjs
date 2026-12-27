import assert from "node:assert/strict";
import { test } from "node:test";
import { hereUrl, loopbackPort } from "../../web/js/ports.js";

test("only an address of this computer has a port to forward", () => {
  assert.equal(loopbackPort("http://localhost:3000/a"), 3000);
  assert.equal(loopbackPort("https://127.0.0.1/"), 443);
  assert.equal(loopbackPort("http://[::1]:8080"), 8080);
  assert.equal(loopbackPort("http://0.0.0.0:5173"), 5173);
  for (const u of ["http://169.254.169.254/", "http://localhost.example.com:80", "http://box:3000", "file:///etc", "nonsense"]) {
    assert.equal(loopbackPort(u), null, u);
  }
});

test("the address opens at the port given here, and says when it moved", async () => {
  const asked = [];
  const said = [];
  const call = async (method, params) => (asked.push([method, params]), { port: 51000 });
  const url = await hereUrl("http://127.0.0.1:3000/x?y=1", { location: { runtime: "r" }, call, toast: (t) => said.push(t) });
  assert.equal(url, "http://localhost:51000/x?y=1");
  assert.deepEqual(asked, [["port_open", { runtime: "r", port: 3000, offered: false }]]);
  assert.match(said[0], /localhost:51000/);
  assert.equal(await hereUrl("https://example.com/", { call }), "https://example.com/");
});
