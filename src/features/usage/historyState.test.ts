import { describe, expect, it } from "vitest";
import { e2eFixture } from "../../e2e/fixture";
import type { HistoryUsage } from "../../types/usage";
import { keepPin, validHistory, historyFreshness } from "./historyState";

function sample(end: number, zone = "America/New_York"): HistoryUsage {
  const summary = e2eFixture.snapshot!.summary;
  const days = Array.from({ length: 30 }, (_, i) => ({
    ...summary.today, date: new Date(Date.UTC(2026, 2, end - 29 + i)).toISOString().slice(0, 10),
  }));
  return {
    days, collectedAt: summary.collectedAt, estimatedCostUsd: null, coverage: summary.coverage,
    scope: { startDate: days[0].date, endDate: days[29].date, timeZone: zone },
  };
}

describe("history response boundaries", () => {
  it("accepts continuous calendar rows across a DST change", () => {
    expect(validHistory(sample(18))).toBe(true);
  });

  it.each(["short", "hole", "end", "start", "zone"])("rejects an invalid %s", (kind) => {
    const h = sample(18);
    if (kind === "short") h.days.pop();
    if (kind === "hole") h.days[13] = h.days[12];
    if (kind === "end") h.scope.endDate = h.days[28].date;
    if (kind === "start") h.scope.startDate = "2026-02-30";
    if (kind === "zone") h.scope.timeZone = "";
    expect(validHistory(h)).toBe(false);
  });

  it("matches actual days and both boundaries of each weekly pin", () => {
    const h = sample(18);
    const pin = h.days[7].date;
    const short = h.days[28].date;
    expect(keepPin(h, sample(19), h.days[0].date, "day")).toBeNull();
    expect(keepPin(h, sample(19), pin, "day")).toBe(pin);
    expect(keepPin(h, sample(18, "UTC"), pin, "day")).toBeNull();
    expect(keepPin(h, sample(19), pin, "week")).toBeNull();
    expect(keepPin(h, sample(25), pin, "week")).toBe(pin);
    expect(keepPin(h, sample(25), short, "week")).toBeNull();
    expect(keepPin(h, sample(18), short, "week")).toBe(short);
  });

  it("retains 600s freshness, detects expiry and clock errors", () => {
    const collected = "2026-03-19T09:00:00Z";
    const t = Date.parse(collected);
    expect(historyFreshness(collected, t + 600000)).toBe("current");
    expect(historyFreshness(collected, t + 601000)).toBe("expired");
    expect(historyFreshness(collected, t - 1)).toBe("clock");
    expect(historyFreshness("invalid", t)).toBe("clock");
  });
});
