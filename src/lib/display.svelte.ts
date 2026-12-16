// Display preferences (persisted): how dates, times and sizes are shown across the app.
// Kept apart from the ingest settings so format.ts can use them without importing the store.

export type DateFormat = "iso" | "dmy-dot" | "dmy-slash" | "mdy-slash" | "dmy-long";
export type TimeFormat = "24" | "12";
export type SizeUnits = "si" | "iec";
export type Theme = "system" | "light" | "dark";

export interface Display {
  date: DateFormat;
  time: TimeFormat;
  units: SizeUnits;
  theme: Theme;
}

export const DATE_FORMATS: { value: DateFormat; label: string }[] = [
  { value: "iso", label: "yyyy-mm-dd" },
  { value: "dmy-dot", label: "dd.mm.yyyy" },
  { value: "dmy-slash", label: "dd/mm/yyyy" },
  { value: "mdy-slash", label: "mm/dd/yyyy" },
  { value: "dmy-long", label: "d mmm yyyy" },
];

const DEFAULTS: Display = { date: "iso", time: "24", units: "si", theme: "system" };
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

/** Apply the theme to the page (data-theme) and the native window chrome; follows the OS in "system". */
export function applyTheme() {
  if (typeof window === "undefined" || !window.matchMedia) return;
  const mq = window.matchMedia("(prefers-color-scheme: light)");
  const set = () => {
    const light = display.theme === "light" || (display.theme === "system" && mq.matches);
    document.documentElement.dataset.theme = light ? "light" : "dark";
  };
  mq.addEventListener("change", set);
  $effect.root(() => {
    $effect(() => {
      void display.theme;
      set();
      // Title bar / traffic lights: null = follow the system.
      import("@tauri-apps/api/window")
        .then(({ getCurrentWindow }) => getCurrentWindow().setTheme(display.theme === "system" ? null : display.theme))
        .catch(() => {});
    });
  });
}
