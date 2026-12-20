import { beforeEach, describe, expect, it, vi } from "vitest";

const check = vi.fn();
const install = vi.fn();
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("./api", async (orig) => ({ ...(await orig<typeof import("./api")>()), api: { checkUpdate: check, installUpdate: install } }));

const found = { enabled: true, current: "0.1.0", version: "0.2.0", notes: "New" };
let m: typeof import("./updates.svelte");
let store: typeof import("./store.svelte");
beforeEach(async () => {
  vi.resetModules();
  check.mockReset().mockResolvedValue(found);
  install.mockReset();
  store = await import("./store.svelte");
  m = await import("./updates.svelte");
  store.ui.tools.updates = true;
  store.settings.updateCheck = true;
});

describe("updates", () => {
  it("looks for a new version at startup without installing it", async () => {
    await m.startUpdateChecks();
    expect(m.update.version).toBe("0.2.0");
    expect(install).not.toHaveBeenCalled();
  });
  it("stays offline when switched off, or when the build can't update itself", async () => {
    store.settings.updateCheck = false;
    await m.startUpdateChecks();
    store.settings.updateCheck = true;
    store.ui.tools.updates = false;
    await m.startUpdateChecks();
    expect(check).not.toHaveBeenCalled();
  });
  it("is silent about failed automatic checks, but answers when asked", async () => {
    check.mockRejectedValue("offline");
    await m.startUpdateChecks();
    expect(m.update.error).toBe("");
    await m.checkForUpdate();
    expect(m.update.error).toContain("offline");
  });
  it("shows why an install was refused and can be tried again", async () => {
    install.mockRejectedValue("Wait for the running ingests");
    await m.installUpdate();
    expect(m.update.error).toContain("Wait");
    expect(m.update.busy).toBe("");
  });
});
