// A `localhost:N` of a chat on another computer opens here through the link (ADR 0164). Only
// for the window of this computer, and only when that computer says it carries ports.

const LOOPBACK = /^(localhost|127(\.\d{1,3}){3}|0\.0\.0\.0|\[::1\])$/;

/// The port of a web address on "this computer", or null.
export function loopbackPort(url) {
  let u;
  try { u = new URL(url); } catch { return null; }
  if (!/^https?:$/.test(u.protocol) || !LOOPBACK.test(u.hostname)) return null;
  return Number(u.port || (u.protocol === "https:" ? 443 : 80));
}

/// `url` as it opens here. `offered`: ARK showed it, the person did not click or type it.
export async function hereUrl(url, { location, call, offered = false, toast }) {
  const port = loopbackPort(url);
  if (!port) return url;
  const open = await call("port_open", { runtime: location.runtime, port, offered });
  const u = new URL(url);
  u.hostname = "localhost";
  u.port = String(open.port);
  if (open.port !== port) toast?.(`${port} is in use here. Opened as localhost:${open.port}.`);
  return u.href;
}
