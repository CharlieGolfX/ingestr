import { listen } from "@tauri-apps/api/event";
import { api } from "./api";
import { settings, ui } from "./store.svelte";

/** New versions: looked up at startup and once a day, installed only when the user asks. */
export const update = $state({
  current: "",
  /** newer version that can be installed */
  version: null as string | null,
  notes: "",
  busy: "" as "" | "checking" | "installing",
  error: "",
  checked: false,
  /** "Later": the message stays away until the next start (or a newer version) */
  later: "",
  got: 0,
  total: 0,
});

const DAY = 24 * 3600 * 1000;

export async function checkForUpdate(quiet = false) {
  if (update.busy) return;
  update.busy = "checking";
  update.error = "";
  try {
    const r = await api.checkUpdate();
    Object.assign(update, { current: r.current, version: r.version, notes: r.notes ?? "", checked: true });
  } catch (e) {
    // Being offline is no reason to bother anyone who didn't ask.
    if (!quiet) update.error = `Could not check for updates: ${e}`;
  }
  update.busy = "";
}

export async function installUpdate() {
  if (update.busy) return;
  Object.assign(update, { busy: "installing", error: "", got: 0, total: 0 });
  try {
    await api.installUpdate(); // restarts the app when done
  } catch (e) {
    update.error = String(e);
  }
  update.busy = "";
}

let started = false;
/** Call after boot(), when it is known whether this build can update itself. */
export async function startUpdateChecks() {
  if (started || !ui.tools.updates) return;
  started = true;
  await listen<[number, number | null]>("update-progress", (e) => {
    update.got = e.payload[0];
    update.total = e.payload[1] ?? 0;
  });
  const auto = () => settings.updateCheck && checkForUpdate(true);
  setInterval(auto, DAY);
  await auto();
}
