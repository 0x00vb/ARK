// What the page shows that means a person must step in: its address, whether it asks for a
// password, its dialogs' text, its text when short enough to be a sign-in wall, captcha frames.
(() => {
  const dialogs = [...document.querySelectorAll('[role=dialog], [role=alertdialog], [aria-modal=true], dialog[open]')]
    .filter((d) => { const r = d.getBoundingClientRect(); return r.width > 0 && r.height > 0; })
    .map((d) => (d.innerText || "").replace(/\s+/g, " ").trim().slice(0, 1500));
  const frames = [...document.querySelectorAll('iframe')].map((f) => f.src || "").filter(Boolean);
  const password = [...document.querySelectorAll('input')].filter(__SECRET_FIELD__).some((i) => {
    const r = i.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  });
  const body = (document.body ? document.body.innerText : "").replace(/\s+/g, " ").trim();
  return { url: location.href, password, dialogs, frames, text: body.slice(0, 4000) };
})()
