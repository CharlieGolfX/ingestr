import { afterEach, describe, expect, it } from "vitest";
import { display } from "./display.svelte";
import { bytes, date, dateTime, shortDateTime } from "./format";

const d = new Date(2026, 11, 31, 14, 5).getTime();

afterEach(() => {
  display.date = "iso";
  display.time = "24";
  display.units = "si";
});

describe("dates", () => {
  it.each([
    ["iso", "2026-12-31 14:05", "12-31 14:05"],
    ["dmy-dot", "31.12.2026 14:05", "31.12. 14:05"],
    ["dmy-slash", "31/12/2026 14:05", "31/12 14:05"],
    ["mdy-slash", "12/31/2026 14:05", "12/31 14:05"],
    ["dmy-long", "31 Dec 2026 14:05", "31 Dec 14:05"],
  ] as const)("%s", (fmt, full, short) => {
    display.date = fmt;
    expect(dateTime(d)).toBe(full);
    expect(shortDateTime(d)).toBe(short);
  });

  it("12-hour clock", () => {
    display.time = "12";
    expect(dateTime(d)).toBe("2026-12-31 2:05 PM");
    expect(dateTime(new Date(2026, 0, 1, 0, 30).getTime())).toBe("2026-01-01 12:30 AM");
  });

  it("date without time", () => {
    display.date = "dmy-dot";
    expect(date(new Date(2026, 0, 5))).toBe("05.01.2026");
  });
});

describe("bytes", () => {
  it("decimal units by default", () => {
    expect(bytes(64e9)).toBe("64.0 GB");
    expect(bytes(999)).toBe("999 B");
    expect(bytes(0)).toBe("0 B");
  });
  it("binary units when chosen", () => {
    display.units = "iec";
    expect(bytes(64e9)).toBe("59.6 GiB");
  });
});
