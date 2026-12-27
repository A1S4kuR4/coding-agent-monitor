/**
 * Formats an estimated USD cost for display. `null` (unknown price) stays
 * `null` so the caller can hide it — an unknown price must never render as
 * "$0.00". Non-finite values are treated as unknown too.
 */
export function formatUsd(costUsd: number | null): string | null {
  if (costUsd === null || !Number.isFinite(costUsd) || costUsd < 0) return null;
  // Worker charges use nanoUSD. Sub-cent values remain independently verifiable.
  if (costUsd > 0 && costUsd < 0.000000001) return "< $0.000000001";
  if (costUsd > 0 && costUsd < 0.01) return `$${costUsd.toFixed(9).replace(/0+$/, "")}`;
  return `$${costUsd.toFixed(2)}`;
}