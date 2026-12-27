import type { AgentUsage, CostCoverage, DailyUsage, HistoryUsage, MissingPricingModel } from "../../types/usage";

function valid(value: number | null | undefined): value is number {
  return value != null && Number.isFinite(value) && value >= 0;
}

export function agentCost(agent: AgentUsage): CostCoverage {
  return {
    ...agent,
    missingPricingModels: agent.missingPricingModels?.map(modelName => ({ agentId: agent.id, modelName })),
  };
}

/** Sum unrounded estimates at one scope only. Missing or unreliable shares
 * invalidate the ratio, never the known dollars. Only explicit evidence can
 * identify missing prices (older snapshots can lack agent-level fields). */
function combine<Model extends string | MissingPricingModel>(
  rows: (CostCoverage<Model> & { tokens: number })[],
) {
  const missing = new Map<string, Model>();
  let known: number | null = null;
  let incomplete = false;
  let missingPrices = false;
  let tokens = 0;
  let pricedTokens: number | null = 0;
  for (const row of rows) {
    if (!row.tokens) continue;
    const complete = valid(row.estimatedCostUsd);
    const amount = complete ? row.estimatedCostUsd : row.knownCostUsd;
    if (valid(amount)) known = (known ?? 0) + amount;
    if (!complete) {
      incomplete = true;
      if (row.costUnknownReason === "missingModelPricing") missingPrices = true;
      for (const model of row.missingPricingModels ?? []) {
        const key = typeof model === "string" ? model : JSON.stringify([model.agentId, model.modelName]);
        missing.set(key, model);
      }
    }
    tokens += row.tokens;
    const share = row.pricedTokenShare;
    if (!valid(share) || share > 1) pricedTokens = null;
    else if (pricedTokens !== null) pricedTokens += row.tokens * share;
  }
  return {
    estimatedCostUsd: incomplete ? null : known,
    knownCostUsd: incomplete ? known : null,
    costUnknownReason: missingPrices || missing.size ? "missingModelPricing" as const : null,
    pricedTokenShare: tokens && pricedTokens !== null ? pricedTokens / tokens : null,
    missingPricingModels: [...missing.values()],
  };
}

export function combineAgentCosts(rows: AgentUsage[]) {
  return combine<string>(rows);
}

export function combineDailyCosts(days: DailyUsage[]) {
  return combine<MissingPricingModel>(days.map(day => ({ ...day, tokens: day.totalTokens })));
}

/** 30-day all-agent amounts come directly from the history response. Sum the
 * underlying days once for a 7-day range or a filtered agent, never the
 * weekly roll-ups on top of the days. */
export function rangeCost(days: DailyUsage[], filter: string | null, history?: HistoryUsage | null): CostCoverage {
  if (filter !== null) {
    const rows = days.flatMap(day => day.agents.filter(agent => agent.id === filter));
    const result = combineAgentCosts(rows);
    return {
      ...result,
      missingPricingModels: result.missingPricingModels.map(modelName => ({ agentId: filter, modelName })),
    };
  }
  return history ?? combineDailyCosts(days);
}
