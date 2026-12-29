// The one test of what a password field is (ADR 0179): the snapshot, the refusal, the sign-in
// check and the fill all ask this. A field ARK filled stays one after "show password".
((el) => {
  if (!el || el.tagName !== "INPUT") return false;
  const kind = (el.getAttribute("type") || "").toLowerCase();
  const auto = (el.getAttribute("autocomplete") || "").toLowerCase().split(/\s+/);
  return kind === "password" || auto.includes("current-password") || auto.includes("new-password") || el.hasAttribute("data-ark-filled");
})
