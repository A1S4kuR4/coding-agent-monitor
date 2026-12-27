import type { HistoryUsage } from "../../types/usage";

// Day strings identify local calendar days. UTC is used only to walk their
// labels so DST and the machine running the test cannot change adjacency.
export function validHistory(h: HistoryUsage): boolean {
  if (!h?.scope?.timeZone || !Array.isArray(h.days) || h.days.length !== 30 ||
      h.days[29]?.date !== h.scope.endDate) return false;
  const day = new Date(h.scope.startDate + "T00:00:00Z");
  if (!Number.isFinite(day.getTime())) return false;
  for (const row of h.days) {
    if (day.toISOString().slice(0, 10) !== row?.date) return false;
    day.setUTCDate(day.getUTCDate() + 1);
  }
  return true;
}

export function keepPin(
  previous: HistoryUsage | null, next: HistoryUsage,
  selected: string | null | undefined, aggregation: "week" | "day",
): string | null {
  if (!previous || !selected || previous.scope.timeZone !== next.scope.timeZone) return null;
  const index = next.days.findIndex(d => d.date === selected);
  if (index < 0) return null;
  if (aggregation === "day") return selected;
  const oldIndex = previous.days.findIndex(d => d.date === selected);
  if (oldIndex < 0 || index % 7 !== 0 || oldIndex % 7 !== 0) return null;
  const last = (h: HistoryUsage, start: number) => h.days[Math.min(start + 6, h.days.length - 1)].date;
  return last(previous, oldIndex) === last(next, index) ? selected : null;
}

export function historyFreshness(collectedAt: string, now: number) {
  const age = now - Date.parse(collectedAt);
  if (!Number.isFinite(age) || age < 0) return "clock";
  return age > 600_000 ? "expired" : "current";
}
