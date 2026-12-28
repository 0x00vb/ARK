// Text another computer or the team gave: shown as text, never trusted (ADR 0147).

/// Text from another computer: no control characters, at most `max` letters.
export function cap(text, max) {
  const letters = [...String(text ?? "").replace(/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/g, " ")];
  return letters.length > max ? `${letters.slice(0, max - 1).join("").trimEnd()}…` : letters.join("");
}

/// Text to compare, with no case and no accents, as `ark_os::text::plain`.
export const plain = (text) => text.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
