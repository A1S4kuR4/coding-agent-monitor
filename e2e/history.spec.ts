import { expect, test, type Locator, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { e2eFixture } from "../src/e2e/fixture";
import type { HistoryStep } from "../src/e2e/main";
import { historyFixture } from "./historyFixture";

// Compiled against e2e.html only. Freeze the wall clock so a 2026 example
// doesn't become stale by accident. Timers and performance.now remain real.
test.use({ locale: "zh-CN", viewport: { width: 680, height: 700 } });

async function openDashboard(
  page: Page,
  steps: HistoryStep[] = [],
  { delay = 0, state = e2eFixture } = {},
) {
  await page.clock.setFixedTime(new Date(state.snapshot!.summary.collectedAt));
  const history = historyFixture();
  await page.addInitScript(({ state, history, steps, delay }) => {
    Object.assign(window, {
      __E2E_STATE__: state,
      __E2E_HISTORY__: history,
      __E2E_HISTORY_QUEUE__: steps,
      __E2E_HISTORY_DELAY__: delay,
    });
  }, { state, history, steps, delay });
  await page.goto("/e2e.html");
  await expect(page.locator(".trend-day")).toHaveCount(7);
  expect(await historyCount(page)).toBe(0);
}

const historyCount = (page: Page) => page.evaluate(() => window.__E2E_IPC__.history);
const refreshCount = (page: Page) => page.evaluate(() => window.__E2E_IPC__.refresh);
const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const bars = (page: Page) => page.locator(".trend-day");
const historyStatus = (page: Page) => page.locator(".history-status");

async function release(page: Page, call: number) {
  await page.evaluate(async index => {
    window.__E2E_IPC__.pending[index]();
    // Let the promise settle and React apply it (or deliberately discard it).
    await new Promise<void>(resolve => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
  }, call);
}

async function weekly(page: Page) {
  await button(page, "30 天").click();
  await expect(bars(page)).toHaveCount(5);
}

async function daily(page: Page) {
  await button(page, "按日").click();
  await expect(bars(page)).toHaveCount(30);
}

test("H2/K4 33s simulated wait preserves the filter, announces the delay and never steals focus", async ({ page }) => {
  test.setTimeout(65_000);
  await openDashboard(page, [], { delay: 33_000 });
  const filter = button(page, "Antigravity");
  const status = historyStatus(page);
  await filter.click();
  const started = Date.now();
  await button(page, "30 天").press("Enter");
  await expect(status.getByRole("status")).toContainText("正在加载 30 天历史");
  await expect(filter).toHaveAttribute("aria-pressed", "true");
  await expect(bars(page)).toHaveCount(0);
  await button(page, "30 天").click();
  await button(page, "刷新今日摘要").click();
  await expect.poll(() => refreshCount(page)).toBe(1);
  expect(await historyCount(page)).toBe(1);
  await expect(status).toContainText(/已等待\s*\d+\s*秒/, { timeout: 8000 });
  await expect(status.getByText("可先查看 7 天")).toHaveAttribute("role", "status", { timeout: 12_000 });
  await expect(status.getByText(/已等待\s*\d+\s*秒/)).toHaveAttribute("aria-live", "off");
  await expect(filter).toHaveAttribute("aria-pressed", "true");
  await button(page, "7 天").focus();
  await expect(bars(page)).toHaveCount(5, { timeout: 35_000 });
  expect(Date.now() - started).toBeGreaterThanOrEqual(33_000);
  await expect(status.getByRole("status")).toContainText("30 天历史已加载");
  await expect(button(page, "7 天")).toBeFocused();
  await expect(button(page, "按周")).toHaveAttribute("aria-pressed", "true");
  await expect(filter).toHaveAttribute("aria-pressed", "true");
  await expect(status).not.toContainText("已等待");
  expect(await historyCount(page)).toBe(1);
});

test("H2 an agent missing today stays selected during a pending query and immediate return", async ({ page }) => {
  const state = structuredClone(e2eFixture);
  const summary = state.snapshot!.summary;
  const today = { ...summary.last7Days[1], date: summary.today.date };
  summary.today = today;
  summary.last7Days[6] = today;
  await openDashboard(page, [{ result: historyFixture(), hold: true }], { state });
  const filter = button(page, "Antigravity");
  await filter.click();
  await button(page, "30 天").click();
  await expect(filter).toHaveAttribute("aria-pressed", "true");
  await button(page, "7 天").click();
  await expect(filter).toHaveAttribute("aria-pressed", "true");
  await expect(bars(page)).toHaveCount(7);
  await expect(historyStatus(page)).toHaveCount(0);
});

for (const lateFailure of [false, true]) {
  test(`H3 superseded ${lateFailure ? "failure" : "success"} cannot replace the second history request`, async ({ page }) => {
    await openDashboard(page, [
      { result: lateFailure ? null : historyFixture(24), hold: true },
      { result: historyFixture(), hold: true },
    ]);
    await button(page, "30 天").click();
    await button(page, "7 天").click();
    await button(page, "30 天").click();
    expect(await historyCount(page)).toBe(2);
    await release(page, 2);
    await expect(bars(page)).toHaveCount(5);
    await release(page, 1);
    await expect(page.locator(".history-meta summary")).toContainText("2026-08-25");
    await expect(historyStatus(page)).not.toContainText("失败");
    await expect(bars(page)).toHaveCount(5);
  });
}

test("H1/H4 scoped refresh preserves grain, filter, scroll and the latest valid pin", async ({ page }) => {
  await openDashboard(page, [
    { result: historyFixture() },
    { result: historyFixture(), hold: true },
  ]);
  await weekly(page);
  await daily(page);
  await button(page, "Codex").click();
  await bars(page).nth(15).click();
  const pin = page.locator(".trend-day.selected .trend-date");
  const scroll = () => page.locator(".history-chart-scroll").evaluate(el => el.scrollLeft);
  const position = await scroll();
  expect(position).toBeGreaterThan(0);
  expect(await historyCount(page)).toBe(1);
  await page.locator(".refresh-btn").click();
  await expect(historyStatus(page)).toContainText("正在更新 30 天历史");
  await expect(pin).toHaveText("08/11");
  expect(await scroll()).toBe(position);
  await bars(page).nth(16).click();
  await expect(pin).toHaveText("08/12");
  const next = await scroll();
  await release(page, 2);
  await expect(historyStatus(page)).not.toContainText("正在更新");
  await expect(button(page, "按日")).toHaveAttribute("aria-pressed", "true");
  await expect(button(page, "Codex")).toHaveAttribute("aria-pressed", "true");
  await expect(pin).toHaveText("08/12");
  expect(await scroll()).toBe(next);
  await page.locator(".dd-close").click();
  await button(page, "按周").click();
  expect(await historyCount(page)).toBe(2);
});

test("H5/K4 refresh failure retains the old chart and pin, history retry leaves the summary alone", async ({ page }) => {
  const invalid = historyFixture();
  invalid.days[5].date = invalid.days[4].date;
  await openDashboard(page, [
    { result: historyFixture() }, { result: null }, { result: invalid }, { result: historyFixture() },
  ]);
  await weekly(page);
  await daily(page);
  await bars(page).last().click();
  const refresh = page.locator(".refresh-btn");
  await refresh.press("Enter");
  const status = historyStatus(page);
  await expect(status).toContainText("未能更新，仍显示上次结果");
  const retry = status.getByRole("button", { name: "重试" });
  await retry.press("Enter");
  await expect.poll(() => historyCount(page)).toBe(3);
  await expect(status).toContainText("未能更新，仍显示上次结果");
  await expect(bars(page)).toHaveCount(30);
  await expect(bars(page).last()).toHaveAttribute("aria-pressed", "true");
  await retry.press("Enter");
  await expect(retry).toHaveCount(0);
  await expect(button(page, "30 天")).toBeFocused();
  await expect(bars(page).last()).toHaveAttribute("aria-pressed", "true");
  expect(await historyCount(page)).toBe(4);
  expect(await refreshCount(page)).toBe(1);
});

test("H5/H6 a rejected summary command and no initial history each have independent recovery", async ({ page }) => {
  await openDashboard(page, [{ result: null }, { result: historyFixture() }]);
  await page.evaluate(() => { window.__E2E_IPC__.rejectRefresh = true; });
  await page.locator(".refresh-btn").click();
  const banner = page.locator(".stale-banner");
  await expect(banner).toContainText("刷新未完成");
  await expect(page.locator(".total")).toContainText("93.89M");
  await button(page, "30 天").click();
  await expect(historyStatus(page)).toContainText("历史查询失败");
  await expect(bars(page)).toHaveCount(0);
  await historyStatus(page).getByRole("button", { name: "重试" }).press("Enter");
  await expect(bars(page)).toHaveCount(5);
  await expect(banner).toContainText("刷新未完成");
  expect(await refreshCount(page)).toBe(1);
});

test("H7/H8 fresh at 600s, expired at 601s, and zero days remain reachable", async ({ page }) => {
  const empty = historyFixture();
  empty.days = empty.days.map(({ date }) => ({ ...e2eFixture.snapshot!.summary.last7Days[0], date }));
  empty.estimatedCostUsd = null;
  empty.collectedAt = "2026-08-25T06:50:00.000Z";
  const stale = { ...empty, collectedAt: "2026-08-25T06:49:59.000Z" };
  await openDashboard(page, [{ result: empty }, { result: stale }]);
  await weekly(page);
  await expect(page.locator(".history-empty")).toContainText("最近 30 天没有用量记录");
  await expect(page.locator(".dash-right")).not.toContainText("缩放");
  await expect(page.locator(".history-warning")).not.toBeVisible();
  await expect(page.locator(".trend-value")).toHaveText(["0", "0", "0", "0", "0"]);
  await page.locator(".refresh-btn").click();
  await expect(page.locator(".history-warning")).toContainText("历史已过期");
  await expect(page.locator(".history-warning")).toBeVisible();
  await expect(page.locator(".history-meta")).not.toHaveAttribute("open");
  await daily(page);
  await bars(page).last().press("Enter");
  await expect(page.locator(".day-detail")).toBeVisible();
});

test("G1 annual boundary: flat usage totals 700/700/700/700/200 with an explicit short period", async ({ page }) => {
  const data = historyFixture();
  data.days = data.days.map((_, i) => {
    const date = new Date(Date.UTC(2027, 0, 5 - 29 + i)).toISOString().slice(0, 10);
    return {
      ...e2eFixture.snapshot!.summary.last7Days[0], date, totalTokens: 100,
      tokenBreakdown: { ...e2eFixture.snapshot!.summary.last7Days[0].tokenBreakdown, inputTokens: 100 },
      estimatedCostUsd: 0, cacheReadShare: 0,
      agents: [{ id: "codex", displayName: "Codex", tokens: 100, reasoningTokens: 0, unclassifiedTokens: 0, models: [] }],
    };
  });
  data.estimatedCostUsd = 0;
  data.scope = { startDate: data.days[0].date, endDate: data.days[29].date, timeZone: "UTC" };
  await openDashboard(page, [{ result: data }]);
  await weekly(page);
  await expect(page.locator(".trend-value")).toHaveText(["700", "700", "700", "700", "200"]);
  await expect(page.locator(".trend-partial")).toHaveCount(1);
  const last = bars(page).last();
  await expect(last.locator(".trend-partial")).toHaveText("仅 2 天");
  await expect(last).toHaveAccessibleName(/非完整周.*仅 2 天/);
  await last.hover();
  await expect(page.getByRole("tooltip")).toContainText("仅 2 天");
  await last.press("Enter");
  await expect(page.locator(".day-detail")).toContainText("仅 2 天");
  await expect(page.locator(".day-detail .tooltip-delta")).toHaveCount(0);
});

test("G4/G5 a full 18-source window keeps large values legible and members individually reachable", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 560 });
  const state = structuredClone(e2eFixture);
  const data = historyFixture();
  const sources = [
    ["claude", "Claude Code"], ["codex", "Codex"], ["opencode", "OpenCode"],
    ["amp", "Amp"], ["droid", "Droid"], ["codebuff", "Codebuff"],
    ["hermes", "Hermes"], ["pi", "pi-agent"], ["goose", "Goose"],
    ["openclaw", "OpenClaw"], ["kilo", "Kilo"], ["copilot", "GitHub Copilot CLI"],
    ["gemini", "Gemini CLI"], ["kimi", "Kimi"], ["qwen", "Qwen"],
    ["grok", "Grok"], ["antigravity", "Antigravity"], ["claude-desktop", "Claude Desktop"],
  ];
  for (const [i, day] of data.days.entries()) {
    const total = i === 28 ? Number.MAX_SAFE_INTEGER - 2_000_000_000 : i === 29 ? 999_990_000 : 1000;
    day.totalTokens = total;
    day.tokenBreakdown = { ...e2eFixture.snapshot!.summary.last7Days[0].tokenBreakdown, inputTokens: total };
    day.cacheReadShare = 0;
    day.estimatedCostUsd = 0;
    day.agents = sources.map(([id, displayName], index) => ({
      id, displayName, tokens: index === 0 ? total - 17 : 1,
      reasoningTokens: 0, unclassifiedTokens: 0, models: [],
    }));
  }
  data.estimatedCostUsd = 0;
  state.snapshot!.summary.today = data.days[29];
  state.snapshot!.summary.last7Days = data.days.slice(-7);
  await openDashboard(page, [{ result: data }], { state });
  for (const mode of ["seven", "week", "day"]) {
    if (mode === "week") await weekly(page);
    if (mode === "day") await daily(page);
    expect((await chartSize(page)).clipped).toBe(false);
    if (mode !== "week") await expect(bars(page).last().locator(".trend-value")).toHaveText("999.99M");
    expect(await page.locator(".trend-value").evaluateAll(items => items.every(el =>
      el.getBoundingClientRect().bottom <= el.nextElementSibling!.getBoundingClientRect().top + 1,
    ))).toBe(true);
  }
  for (const index of [0, 14, 29]) {
    const day = bars(page).nth(index);
    await day.focus();
    await expect(page.getByRole("tooltip")).toBeVisible();
    await expect.poll(() => page.getByRole("tooltip").evaluate(el => {
      const r = el.getBoundingClientRect();
      return Math.min(r.top, r.left, innerWidth - r.right, innerHeight - r.bottom);
    })).toBeGreaterThanOrEqual(7.5);
    await day.press("Enter");
    const labels = page.locator(".day-detail .tooltip-agent-name");
    await expect(labels).toHaveCount(sources.length);
    expect((await labels.allTextContents()).sort()).toEqual(sources.map(pair => pair[1]).sort());
    await day.press("Escape");
  }
});

test("G3/K2 Jump to latest and switching grain or range keeps each target in view", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 560 });
  await openDashboard(page);
  await weekly(page);
  await daily(page);
  await bars(page).last().press("Home");
  await expectFocusInView(bars(page).first());
  await page.locator(".history-latest").press("Enter");
  await expectFocusInView(bars(page).last());
  await page.setViewportSize({ width: 960, height: 700 });
  for (const name of ["按周", "按日", "7 天"]) {
    const control = button(page, name);
    await control.press("Enter");
    await expect(control).toHaveAttribute("aria-pressed", "true");
    await expect(control).toBeFocused();
    await expect.poll(() => control.evaluate(el => {
      const rect = el.getBoundingClientRect();
      const header = document.querySelector(".app-header")!.getBoundingClientRect();
      return rect.top >= header.bottom && rect.bottom <= innerHeight;
    })).toBe(true);
  }
});

const viewports = [
  [420, 560, 6], [520, 700, 7], [680, 700, 10], [800, 700, 12], [959, 700, 15],
  [960, 700, 15], [1024, 900, 16], [1140, 900, 18], [1400, 700, 20], [1400, 900, 20],
] as const;

async function chartSize(page: Page) {
  return page.locator(".history-chart-scroll").evaluate(el => {
    const bounds = el.getBoundingClientRect();
    const days = [...el.querySelectorAll(".trend-day")].map(node => node.getBoundingClientRect());
    return {
      visible: days.filter(r => r.left >= bounds.left - 1 && r.right <= bounds.right + 1).length,
      pageOverflow: document.documentElement.scrollWidth > document.documentElement.clientWidth,
      chartOverflow: el.scrollWidth > el.clientWidth,
      clipped: [...el.querySelectorAll(".trend-date, .trend-value")].some(node =>
        node.scrollWidth > node.clientWidth + 1 || node.scrollHeight > node.clientHeight + 1),
      latest: days[days.length - 1].right <= bounds.right + 1,
    };
  });
}

for (const colorScheme of ["light", "dark"] as const) {
  test.describe(`G3/G5/K5 ${colorScheme}`, () => {
    test.use({ colorScheme });
    test("weekly dates fit and daily capacity holds across the desktop breakpoint", async ({ page }) => {
      await openDashboard(page);
      await weekly(page);
      let previous = 0;
      for (const [width, height, min] of viewports) {
        await page.setViewportSize({ width, height });
        await expect.poll(() => chartSize(page)).toEqual({
          visible: 5, pageOverflow: false, chartOverflow: false, clipped: false, latest: true,
        });
        await daily(page);
        await expect.poll(async () => (await chartSize(page)).latest).toBe(true);
        const size = await chartSize(page);
        console.log(`daily ${colorScheme} ${width}x${height}: ${size.visible} fully visible`);
        expect(size.pageOverflow).toBe(false);
        expect(size.clipped).toBe(false);
        expect(size.visible).toBeGreaterThanOrEqual(min);
        if (width === 960) expect(size.visible).toBeGreaterThanOrEqual(previous);
        previous = size.visible;
        await expect(page.locator(".history-visible-dates")).toContainText("2026-08-25");
        await bars(page).last().press("Home");
        await expect(bars(page).first()).toBeFocused();
        await expect.poll(async () => (await chartSize(page)).latest).toBe(false);
        await page.locator(".history-latest").click();
        await expect.poll(async () => (await chartSize(page)).latest).toBe(true);
        await button(page, "按周").click();
        await expect(bars(page)).toHaveCount(5);
      }
      expect(await historyCount(page)).toBe(1);
    });

    test("axe checks the actual weekly and daily layouts and reports checks requiring review", async ({ page }) => {
      await page.setViewportSize({ width: 420, height: 560 });
      await openDashboard(page);
      await weekly(page);
      for (const mode of ["week", "day"]) {
        if (mode === "day") {
          await page.setViewportSize({ width: 1400, height: 900 });
          await daily(page);
        }
        const result = await new AxeBuilder({ page }).analyze();
        const blocked = result.violations.filter(item =>
          item.impact === "serious" || item.impact === "critical" || item.id === "color-contrast");
        console.log(`axe ${colorScheme} ${mode}: incomplete ${result.incomplete.map(item => item.id).join(", ")}`);
        expect(blocked.map(item => ({ id: item.id, targets: item.nodes.map(n => n.target) }))).toEqual([]);
      }
    });
  });
}

// Never call scrollIntoView here: a programmatic adjustment would conceal a
// focused button left outside the chart after closing the detail panel.
async function expectFocusInView(target: Locator) {
  await expect(target).toBeFocused();
  await expect.poll(() => target.evaluate(el => {
    const box = el.getBoundingClientRect();
    const chart = el.closest(".history-chart-scroll")!;
    const clip = chart.getBoundingClientRect();
    const header = document.querySelector(".app-header")!.getBoundingClientRect();
    const style = getComputedStyle(el);
    const ring = parseFloat(style.outlineWidth) + parseFloat(style.outlineOffset);
    return {
      focus: document.activeElement === el,
      outline: style.outlineStyle !== "none" && parseFloat(style.outlineWidth) > 0,
      left: box.left - ring >= Math.max(0, clip.left) - 1,
      right: box.right + ring <= Math.min(innerWidth, clip.left + chart.clientWidth) + 1,
      top: box.top - ring >= Math.max(header.bottom, clip.top) - 1,
      bottom: box.bottom + ring <= Math.min(innerHeight, clip.top + chart.clientHeight) + 1,
    };
  })).toEqual({ focus: true, outline: true, left: true, right: true, top: true, bottom: true });
}

test("K1 closing details with Enter restores both keyboard focus and its visible outline", async ({ page }) => {
  await openDashboard(page);
  await weekly(page);
  await daily(page);
  for (const [width, height, index] of [[420, 560, 0], [420, 560, 15], [1400, 900, 29]]) {
    await page.setViewportSize({ width, height });
    const target = bars(page).nth(index);
    await target.press("Enter");
    await expect(page.locator(".day-detail")).toBeVisible();
    for (let i = index; i < 30; i++) await page.keyboard.press("Tab");
    await expect(page.locator(".dd-close")).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(page.locator(".day-detail")).toHaveCount(0);
    await expectFocusInView(target);
  }
});

test("K2/K5 date keys move focus independently of selection with reduced motion and forced colors", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce", forcedColors: "active" });
  await page.setViewportSize({ width: 420, height: 560 });
  await openDashboard(page);
  for (const n of [7, 5, 30]) {
    if (n === 5) await weekly(page);
    if (n === 30) await daily(page);
    const first = bars(page).first();
    const last = bars(page).last();
    expect(await first.evaluate(el => parseFloat(getComputedStyle(el).transitionDuration))).toBeLessThan(0.001);
    await last.press("Home");
    await expectFocusInView(first);
    await page.keyboard.press("ArrowLeft");
    await expect(first).toBeFocused();
    await page.keyboard.press("Space");
    await expect(first).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("ArrowRight");
    await expect(bars(page).nth(1)).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await expect(first).toBeFocused();
    await page.keyboard.press("End");
    await expectFocusInView(last);
    await page.keyboard.press("ArrowRight");
    await expect(last).toBeFocused();
    await expect(first).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Escape");
    await expect(page.locator(".day-detail")).toHaveCount(0);
    await expect(page.getByRole("tooltip")).toHaveCount(0);
  }
  expect(await historyCount(page)).toBe(1);
});

test("history-only refresh avoids a competing summary collection", async ({ page }) => {
  await openDashboard(page, [
    { result: historyFixture() }, { result: historyFixture(), hold: true },
  ]);
  await weekly(page);
  const update = button(page, "只刷新历史");
  const summaries = await refreshCount(page);
  await update.press("Enter");
  await expect(update).toHaveAttribute("aria-disabled", "true");
  await update.press("Space");
  await expect(bars(page)).toHaveCount(5);
  await expect(historyStatus(page)).toContainText("正在更新");
  await release(page, 2);
  await expect(update).toHaveAttribute("aria-disabled", "false");
  await expect(update).toBeFocused();
  expect(await refreshCount(page)).toBe(summaries);
  expect(await historyCount(page)).toBe(2);
});
