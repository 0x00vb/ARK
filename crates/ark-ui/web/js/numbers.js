// How numbers are written and read: as in the country the computer is set to, in Latin digits.
// WebKit gives a page the person's language and drops the country, and "4.500" in Argentina is
// four thousand five hundred. Where ARK does not know it, the browser's own.
export const NUMBERS = (() => {
  const country = globalThis.document?.documentElement?.dataset.region;
  return /^[A-Z]{2}$/.test(country ?? "") ? `${new Intl.Locale(`und-${country}`).maximize().language}-${country}-u-nu-latn` : undefined;
})();
