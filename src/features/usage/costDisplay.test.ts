import { describe, expect, it } from "vitest";

import { costDisplay, pricedShareText } from "./costDisplay";

describe("costDisplay", () => {
  it("renders a priced zero as a real $0.00", () => {
    expect(costDisplay(0, null, true, "en")).toEqual({
      kind: "value",
      text: "Est. cost $0.00",
      short: "Est. cost $0.00",
    });
  });

  it("renders a known estimate as a value", () => {
    expect(costDisplay(12.004, null, true, "en")).toEqual({
      kind: "value",
      text: "Est. cost $12.00",
      short: "Est. cost $12.00",
    });
  });

  it("reports missing model prices with the concrete reason", () => {
    expect(costDisplay(null, "missingModelPricing", true, "en")).toEqual({
      kind: "missing",
      text: "Est. cost unavailable — missing model prices",
      short: "Cost · missing model prices",
    });
    expect(costDisplay(null, "missingModelPricing", true, "zh-CN")).toEqual({
      kind: "missing",
      text: "预估成本不可用 — 缺少模型价格",
      short: "成本 · 缺少模型价格",
    });
  });

  it("stays generic when usage exists without a known reason", () => {
    expect(costDisplay(null, null, true, "en")).toEqual({
      kind: "unavailable",
      text: "Est. cost unavailable",
      short: "Est. cost unavailable",
    });
  });

  it("marks a no-usage day as not applicable, never $0.00", () => {
    expect(costDisplay(null, null, false, "en")).toEqual({
      kind: "notApplicable",
      text: "Est. cost N/A — no usage",
      short: "Est. cost N/A — no usage",
    });
    expect(costDisplay(null, null, false, "zh-CN")).toEqual({
      kind: "notApplicable",
      text: "预估成本不适用 — 无用量",
      short: "预估成本不适用 — 无用量",
    });
  });

  it("distinguishes unavailable prices and empty days without interaction", () => {
    const missing = costDisplay(null, "missingModelPricing", true, "en");
    const noUsage = costDisplay(null, null, false, "en");
    expect(missing.kind).not.toBe(noUsage.kind);
    expect(missing.text).not.toBe(noUsage.text);
    expect(missing.short).not.toBe(noUsage.short);
  });

  it("labels known zero and sub-cent amounts as partial even without a reason", () => {
    expect(costDisplay(null, "missingModelPricing", true, "en", 0).text).toBe("Est. cost $0.00 (partial)");
    expect(costDisplay(null, null, true, "zh-CN", 0.0091).text).toBe("预估成本 $0.0091（部分）");
    expect(costDisplay(null, null, true, "en", -1).kind).toBe("unavailable");
    expect(costDisplay(0, null, false, "en", 0).kind).toBe("notApplicable");
  });

  it("never promotes a partial ratio to an endpoint or shows malformed coverage", () => {
    for (const ratio of [undefined, null, -0.1, 1.1, Infinity, NaN]) expect(pricedShareText(ratio)).toBeNull();
    expect(pricedShareText(0)).toBe("0%");
    expect(pricedShareText(0.0001)).toBe("< 0.1%");
    expect(pricedShareText(0.5)).toBe("50.0%");
    expect(pricedShareText(0.99999)).toBe("> 99.9%");
  });

  it("treats a non-finite cost as unknown, not a value", () => {
    expect(costDisplay(Number.NaN, null, true, "en").kind).toBe("unavailable");
  });
});
