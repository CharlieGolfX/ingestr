// Display preferences (persisted): how dates, times and sizes are shown across the app.
// Kept apart from the ingest settings so format.ts can use them without importing the store.

export type DateFormat = "iso" | "dmy-dot" | "dmy-slash" | "mdy-slash" | "dmy-long";
export type TimeFormat = "24" | "12";
export type SizeUnits = "si" | "iec";

export interface Display {
  date: DateFormat;
  time: TimeFormat;
  units: SizeUnits;
}

export const DATE_FORMATS: { value: DateFormat; label: string }[] = [
  { value: "iso", label: "yyyy-mm-dd" },
  { value: "dmy-dot", label: "dd.mm.yyyy" },
  { value: "dmy-slash", label: "dd/mm/yyyy" },
  { value: "mdy-slash", label: "mm/dd/yyyy" },
  { value: "dmy-long", label: "d mmm yyyy" },
];

const DEFAULTS: Display = { date: "iso", time: "24", units: "si" };
const KEY = "ingestr.display";

function load(): Display {
  try {
    return { ...DEFAULTS, ...JSON.parse(localStorage.getItem(KEY) || "{}") };
  } catch {
    return { ...DEFAULTS };
  }
}

export const display: Display = $state(load());

$effect.root(() => {
  $effect(() => {
    localStorage.setItem(KEY, JSON.stringify(display));
  });
});
