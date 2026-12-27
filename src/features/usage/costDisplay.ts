import type { CostUnknownReason } from "../../types/usage";
import type { Language } from "./i18n";
import { dictFor } from "./i18n";
import { formatUsd } from "./formatUsd";

export interface CostDisplay {
  kind: "value" | "partial" | "missing" | "unavailable" | "notApplicable";
  text: string;
  short: string;
}

export function costDisplay(
  costUsd: number | null,
  costUnknownReason: CostUnknownReason | null,
  hasUsage: boolean,
  lang: Language,
  knownCostUsd: number | null = null,
): CostDisplay {
  const d = dictFor(lang);
  if (!hasUsage) return { kind: "notApplicable", text: d.costNoUsage, short: d.costNoUsage };
  const formatted = formatUsd(costUsd);
  if (formatted !== null) {
    return { kind: "value", text: d.costValue(formatted), short: d.costValue(formatted) };
  }
  const known = formatUsd(knownCostUsd);
  if (known !== null) {
    return { kind: "partial", text: d.costPartial(known), short: d.costPartial(known) };
  }
  if (costUnknownReason === "missingModelPricing") {
    return { kind: "missing", text: d.costMissingPrices, short: d.costMissingShort };
  }
  return { kind: "unavailable", text: d.costUnavailable, short: d.costUnavailable };
}

/** Never round a partial share into 0% or 100%. */
export function pricedShareText(share: number | null | undefined): string | null {
  if (share == null || !Number.isFinite(share) || share < 0 || share > 1) return null;
  if (share === 0 || share === 1) return `${share * 100}%`;
  const pct = (share * 100).toFixed(1);
  return pct === "0.0" ? "< 0.1%" : pct === "100.0" ? "> 99.9%" : `${pct}%`;
}
