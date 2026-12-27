import { expect, test } from "@playwright/test";
import { historyFixture } from "./historyFixture";

// Opt-in local measurement. Never mix these timing budgets into parallel CI.
// Run with pnpm exec playwright test --config playwright.history.config.ts.
type FrameMark = { event: string; ms: number; traceId?: number; hidden: boolean };
type TimedWindow = Window & { __CAM_HISTORY_TIMINGS__?: FrameMark[] };

function report(label: string, samples: number[], target: number) {
  expect(samples).toHaveLength(30);
  samples.sort((a,b) => a-b);
  const p95 = samples[Math.ceil(0.95 * samples.length) - 1];
  console.log(label, JSON.stringify({
    n: samples.length, p50: (samples[14]+samples[15])/2, p95, max: samples[29],
  }));
  expect.soft(p95).toBeLessThanOrEqual(target);
}

for (const count of [4, 17]) {
  test(`history feedback and frame timing, ${count} available agents`, async ({ page }) => {
    const fixture = historyFixture();
    if (count === 17) {
      for (const day of fixture.days) {
        for (let i=0; i<13; i++) {
          const tokens = (i+1)*1000;
          day.agents.push({
            id: "extra-"+i, displayName: "Long synthetic source "+i,
            tokens, reasoningTokens: 0, unclassifiedTokens: 0, models: [],
          });
          day.totalTokens += tokens;
          day.tokenBreakdown.inputTokens += tokens;
        }
      }
    }
    await page.addInitScript(h => {
      window.__E2E_HISTORY__ = h;
      window.__E2E_HISTORY_DELAY__ = 1500;
    }, fixture);
    await page.goto("/e2e.html");
    await expect(page.locator(".trend-day")).toHaveCount(7);
    const groups = await page.evaluate(async () => {
      const tick = () => new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
      const marks = (window as TimedWindow);
      const controls = () => document.querySelectorAll<HTMLButtonElement>(".history-controls button");
      const refresh = document.querySelector<HTMLButtonElement>(".refresh-btn")!;
      async function waitFor(condition: () => boolean) {
        const start = performance.now();
        do {
          await tick();
          if (performance.now()-start > 4000 || document.hidden) throw Error("No foreground frame");
        } while (!condition());
      }
      const seen = (n:number) => document.querySelectorAll(".trend-day").length === n;
      const feedback: number[] = [], back: number[] = [], weekly: number[] = [], daily: number[] = [];
      for (let i=0; i<30; i++) {
        const before = window.__E2E_IPC__.history;
        const t = performance.now();
        controls()[1].click();
        await waitFor(() => !!document.querySelector(".history-status") && seen(0));
        feedback.push(performance.now()-t);
        for(let j=0; j<9; j++) controls()[1].click();
        if (window.__E2E_IPC__.history !== before+1) throw Error("Duplicate IPC");
        const s = performance.now();
        controls()[0].click();
        await waitFor(() => seen(7));
        back.push(performance.now()-s);
        await new Promise(resolve => setTimeout(resolve, 1500));
        if (!seen(7)) throw Error("Late response replaced current view");
      }
      window.__E2E_HISTORY_DELAY__ = 0;
      const duration = async (trigger: HTMLButtonElement, n: number) => {
        const first = performance.now();
        trigger.click();
        const rows = marks.__CAM_HISTORY_TIMINGS__;
        if (!rows) throw Error("Missing diagnostic build");
        const trace = rows.slice().reverse().find(r=>r.event==="invoke" && r.ms>=first);
        if (!trace?.traceId) throw Error("Missing request");
        const timing = (event:string) => rows.find(r=>r.event===event && r.traceId===trace.traceId);
        await waitFor(() => !!timing("data-frame") && seen(n));
        if (!timing("commit") || timing("data-frame")!.hidden) throw Error("Incomplete timing");
        return timing("data-frame")!.ms - timing("resolved")!.ms;
      };
      for(let i=0; i<30; i++) {
        weekly.push(await duration(controls()[1],5));
        controls()[3].click();
        await waitFor(() => seen(30));
        daily.push(await duration(refresh,30));
        controls()[0].click();
        await waitFor(() => seen(7));
      }
      return {feedback,back,weekly,daily};
    });
    report("M1 feedback",groups.feedback,100);
    report("M1 back",groups.back,100);
    report("M2 weekly",groups.weekly,150);
    report("M2 daily",groups.daily,150);
  });
}

// Only the opt-in timing build exposes this in-memory trace. Delay its
// resolution marker to calibrate the response-to-commit interval, without
// introducing a production delay switch or altering the IPC response.
test("D1 isolates a known main-thread delay after history resolves", async ({page}) => {
  await page.addInitScript(h => { window.__E2E_HISTORY__ = h; }, historyFixture());
  await page.goto("/e2e.html");
  await expect(page.locator(".trend-day")).toHaveCount(7);
  const sample = await page.evaluate(async () => {
    const stream: FrameMark[] = [];
    const insert = stream.push.bind(stream);
    stream.push = (...marks) => {
      const size = insert(...marks);
      if (marks.some(m=>m.event === "resolved")) {
        const until = performance.now()+250;
        while (performance.now() < until) { /* controlled test workload */ }
      }
      return size;
    };
    (window as TimedWindow).__CAM_HISTORY_TIMINGS__ = stream;
    document.querySelectorAll<HTMLButtonElement>(".history-controls button")[1].click();
    for (let i=0; i<90; i++) {
      await new Promise(resolve => requestAnimationFrame(resolve));
      if (stream.some(m=>m.event==="data-frame")) break;
    }
    const request = stream.find(m=>m.event==="invoke")!.traceId;
    const mark = (event:string) => stream.find(m=>m.event===event && m.traceId===request)!.ms;
    return { ipc: mark("resolved")-mark("invoke"), submit: mark("commit")-mark("resolved") };
  });
  console.log("D1 injected 250ms", sample);
  expect(sample.submit).toBeGreaterThanOrEqual(200);
  await expect(page.locator(".trend-day")).toHaveCount(5);
});
