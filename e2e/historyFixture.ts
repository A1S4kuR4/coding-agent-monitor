import { e2eFixture } from "../src/e2e/fixture";
import type { HistoryUsage } from "../src/types/usage";

/** The mock responds for the same dates and timezone as the seven-day snapshot.
 * No real logs, time-dependent dates or system timezone changes. */
export function historyFixture(endDay = 25): HistoryUsage {
  const summary = e2eFixture.snapshot!.summary;
  const days = Array.from({ length: 30 }, (_, i) => ({
    ...structuredClone(summary.last7Days[(i + 5) % 7]),
    date: new Date(Date.UTC(2026, 7, endDay - 29 + i)).toISOString().slice(0, 10),
  }));
  return {
    days,
    scope: { startDate: days[0].date, endDate: days[29].date, timeZone: "UTC" },
    collectedAt: summary.collectedAt,
    coverage: summary.coverage,
    estimatedCostUsd: days.reduce((sum, day) => sum + (day.estimatedCostUsd ?? 0), 0),
  };
}
