import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useReducer,
  useRef,
  useState,
  type CSSProperties,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import "./App.css";
import { HistoryViewport } from "./features/usage/HistoryViewport";
import "./history.css";
import { action, type HistoryAction, type HistoryTrace } from "./lib/historyTiming";
import { validHistory, keepPin, historyFreshness } from "./features/usage/historyState";
import { WaitTime } from "./features/usage/WaitTime";
import { fetchUsageHistory, fetchUsageState, refreshUsageState } from "./lib/usage-api";
import {
  getPreferences,
  acknowledgeCloseNotice as saveCloseNotice,
  hideMainWindow,
  updatePreferences,
} from "./lib/preferences-api";
import type {
  AppPreferences,
  LanguagePreference,
  PreferencesPatch,
} from "./types/preferences";
import type {
  AgentUsage,
  DailyUsage,
  HistoryUsage,
  RefreshTrigger,
  TokenBreakdown,
  UsageCollectionState,
} from "./types/usage";
import { formatTokens } from "./features/usage/formatTokens";
import { activeAgentRows } from "./features/usage/usageRows";
import {
  initialViewState,
  needsRefresh,
  viewReducer,
  type ViewStateErrorReason,
} from "./features/usage/viewState";
import { formatPercent } from "./features/usage/formatPercent";
import { CostSlot } from "./features/usage/CostSlot";
import { agentCost, rangeCost } from "./features/usage/costSummary";
import { cacheInputShare } from "./features/usage/cacheInputShare";
import { relativeTime } from "./features/usage/relativeTime";
import { agentMeta, compareByMeta, sortAgents } from "./features/usage/agents";
import { Sigil } from "./features/usage/sigils";
import { formatDelta, type DeltaBasis } from "./features/usage/formatDelta";
import {
  buildAllChart,
  buildAgentChart,
  buildWeekBuckets,
  dayValue,
  WEEK_BUCKET_DAYS,
  type AllChartGrouping,
} from "./features/usage/chartView";
import {
  effectiveAgentFilter,
  visibleFilterAgents,
} from "./features/usage/trendFilter";
import { allDayAriaLabel, agentDayAriaLabel, agentShareLabel, fullDate } from "./features/usage/tooltipLabel";
import { dictFor, systemLanguage, type Dict, type Language } from "./features/usage/i18n";

function shortDate(date: string): string {
  return date.slice(5).replace("-", "/");
}

const deltaClass = (kind: string) => `delta ${kind}`;

function errorCopy(d: Dict, reason: ViewStateErrorReason): string {
  switch (reason) {
    case "timedOut":
      return d.errorTimedOut;
    case "cancelled":
      return d.errorCancelled;
    case "failed":
      return d.errorFailed;
    case "transport":
      return d.errorTransport;
  }
}

/** Today's token composition by type, each with its count and share of the day.
 * Input, Output and Cache read always render; optional known types and the
 * explicit unclassified fallback render only when they carry tokens. */
/** The visible composition parts of a breakdown: input, output and cache read
 * always render; optional known types and the explicit unclassified fallback
 * render only when they carry tokens. Shared by the BreakdownList rows and the
 * today-section composition strip so the two can never disagree about what is
 * visible. */
function breakdownParts(
  breakdown: TokenBreakdown,
  d: Dict,
): { key: string; label: string; value: number }[] {
  const parts: { key: string; label: string; value: number }[] = [
    { key: "input", label: d.breakdown.input, value: breakdown.inputTokens },
    { key: "output", label: d.breakdown.output, value: breakdown.outputTokens },
    { key: "cacheRead", label: d.breakdown.cacheRead, value: breakdown.cacheReadTokens },
  ];
  if (breakdown.cacheCreationTokens > 0) {
    parts.push({
      key: "cacheCreation",
      label: d.breakdown.cacheCreation,
      value: breakdown.cacheCreationTokens,
    });
  }
  if (breakdown.reasoningTokens > 0) {
    parts.push({
      key: "reasoning",
      label: d.breakdown.reasoning,
      value: breakdown.reasoningTokens,
    });
  }
  if (breakdown.unclassifiedTokens > 0) {
    parts.push({
      key: "unclassified",
      label: d.breakdown.unclassified,
      value: breakdown.unclassifiedTokens,
    });
  }
  return parts;
}

function BreakdownList({
  total,
  breakdown,
  d,
}: {
  total: number;
  breakdown: TokenBreakdown;
  d: Dict;
}) {
  const parts = breakdownParts(breakdown, d);

  return (
    <dl className="breakdown-list">
      {parts.map((part) => {
        const pct = total > 0 ? Math.round((part.value / total) * 100) : 0;
        // The 2px proportion bar under each row uses the unrounded share, so it
        // never shows a rounded 0% bar for a tiny-but-real slice. It is rendered
        // by a CSS pseudo-element (aria-hidden by construction), keeping the
        // definition list's dt+dd-only children valid; the text % stays the
        // accessible source of truth.
        const barWidth = total > 0 ? (part.value / total) * 100 : 0;
        return (
          <div
            className="breakdown-row"
            key={part.key}
            style={{ "--bar-width": `${barWidth}%` } as CSSProperties}
          >
            <dt>{part.label}</dt>
            <dd>
              <span className="breakdown-count" title={part.value.toLocaleString()}>
                {formatTokens(part.value)}
              </span>
              <span className="breakdown-pct">{pct}%</span>
            </dd>
          </div>
        );
      })}
    </dl>
  );
}

/** Today-section composition strip (review B1 + A3): a thin segmented bar under
 * the meta line that stitches the big number, the agent list and the trend
 * colours together, and carries the core "where did today's tokens go" data at
 * zero scroll. Two dimensions share the one bar — by agent (identity colours
 * from the --agent-* tokens) and by token type (an ink ladder, no new hues).
 * Activating the bar or the text action expands the per-slice detail rows. */
function CompositionBar({
  total,
  agents,
  breakdown,
  d,
}: {
  total: number;
  agents: AgentUsage[];
  breakdown: TokenBreakdown;
  d: Dict;
}) {
  const [dim, setDim] = useState<"agent" | "type">("agent");
  const [open, setOpen] = useState(false);
  const items = (
    dim === "agent"
      ? agents.map((agent) => ({
          key: agent.id,
          label: agent.displayName,
          value: agent.tokens,
          colorVar: agentMeta(agent.id).colorVar,
        }))
      : breakdownParts(breakdown, d)
          .filter((part) => part.value > 0)
          .map((part) => ({ ...part, colorVar: null }))
  ).map((item) => ({
    ...item,
    width: total > 0 ? (item.value / total) * 100 : 0,
  }));

  return (
    <div className="comp-wrap">
      <div className="comp-head">
        <div className="comp-dims" role="group" aria-label={d.compDimensions}>
          <button
            type="button"
            className={dim === "agent" ? "comp-dim active" : "comp-dim"}
            aria-pressed={dim === "agent"}
            onClick={() => setDim("agent")}
          >
            {d.compByAgent}
          </button>
          <button
            type="button"
            className={dim === "type" ? "comp-dim active" : "comp-dim"}
            aria-pressed={dim === "type"}
            onClick={() => setDim("type")}
          >
            {d.compByType}
          </button>
        </div>
        <button
          type="button"
          className="text-action"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          {open ? d.compCollapse : d.compExpand}
        </button>
      </div>
      <button
        type="button"
        className="comp-bar"
        aria-label={d.compBarLabel}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {items.map((item) => (
          <span
            key={item.key}
            className={item.colorVar === null ? `comp-seg-${item.key}` : undefined}
            style={
              {
                width: `${item.width}%`,
                ...(item.colorVar !== null
                  ? { background: `var(${item.colorVar})` }
                  : {}),
              } as CSSProperties
            }
          />
        ))}
      </button>
      {open && (
        <dl className="comp-detail">
          {items.map((item) => {
            const pct = total > 0 ? Math.round((item.value / total) * 100) : 0;
            return (
              <div className="comp-row" key={item.key}>
                <dt>
                  <span
                    className={
                      item.colorVar === null
                        ? `swatch comp-seg-${item.key}`
                        : "swatch"
                    }
                    style={
                      item.colorVar !== null
                        ? { background: `var(${item.colorVar})` }
                        : undefined
                    }
                    aria-hidden="true"
                  />
                  {item.label}
                </dt>
                <dd>
                  <span className="comp-count" title={item.value.toLocaleString()}>
                    {formatTokens(item.value)}
                  </span>
                  <span className="comp-pct">{pct}%</span>
                </dd>
              </div>
            );
          })}
        </dl>
      )}
    </div>
  );
}

/** The short floating summary mirrors the chart grouping. The pinned panel
 * expands its "other" group into individual contributors. */
function DayDetailContent({
  day,
  prevDay,
  filter,
  filterName,
  grouping,
  d,
  lang,
  basis,
  dateLabel,
  floating = false,
}: {
  day: DailyUsage;
  prevDay: DailyUsage | undefined;
  filter: string | null;
  filterName: string | null;
  grouping: AllChartGrouping;
  d: Dict;
  lang: Language;
  basis: DeltaBasis;
  dateLabel?: string;
  floating?: boolean;
}) {
  const value = dayValue(day, filter);
  const prev = prevDay ? dayValue(prevDay, filter) : undefined;
  const delta = formatDelta(value, prev, lang, basis);
  const members = new Set(grouping.memberIds);
  const agents = filter === null
    ? sortAgents(day.agents.filter((a) => a.tokens > 0))
    : [];
  const others = agents.filter((a) => !members.has(a.id));
  const othersTokens = others.reduce((sum, a) => sum + a.tokens, 0);
  const percent = (tokens: number) =>
    (day.totalTokens > 0 ? (tokens / day.totalTokens) * 100 : 0).toFixed(1);
  const agentRow = (a: AgentUsage) => (
    <li key={a.id}>
      <Sigil id={a.id} colorVar={agentMeta(a.id).colorVar} />
      <span className="tooltip-agent-name">{a.displayName}</span>
      <span className="tooltip-agent-value">
        {formatTokens(a.tokens)} · {percent(a.tokens)}%
      </span>
    </li>
  );
  return (
    <>
      <p className="tooltip-date">{dateLabel ?? fullDate(lang, day.date)}</p>
      {filter !== null ? (
        <>
          <p className="tooltip-total filtered-total">
            <span>{filterName}</span>: {formatTokens(value)}
          </p>
          <p className="tooltip-share">{agentShareLabel(value, day.totalTokens, basis, d)}</p>
        </>
      ) : (
        <p className="tooltip-total">{d.tooltipTokensTotal(formatTokens(value))}</p>
      )}
      {agents.length > 0 && (
        <ul className="tooltip-agents">
          {agents.filter((a) => members.has(a.id)).map(agentRow)}
          {others.length > 0 && (
            <li className="tooltip-others">
              <div className="others-total">
                <Sigil id="others" colorVar="--agent-others" />
                <span className="others-label">{d.otherAgents(others.length)}</span>
                <span className="tooltip-agent-value">
                  {formatTokens(othersTokens)} · {percent(othersTokens)}%
                </span>
              </div>
              {!floating && <ul className="tooltip-members">{others.map(agentRow)}</ul>}
            </li>
          )}
        </ul>
      )}
      {delta.label && (
        <p className={`tooltip-delta ${deltaClass(delta.kind)}`}>{delta.label}</p>
      )}
      {floating && <p className="tooltip-compact-help">{d.showDay}</p>}
    </>
  );
}

function revealChartControl(el: HTMLElement) {
  // The 2 px outline sits 2 px outside the button. Scroll only the clipped
  // distance, including the area covered by the sticky application header.
  const gap = 5;
  const box = el.getBoundingClientRect();
  const viewport = el.closest<HTMLElement>(".history-chart-scroll");
  if (viewport) {
    const frame = viewport.getBoundingClientRect();
    if (box.left < frame.left + gap) viewport.scrollLeft += box.left - frame.left - gap;
    else if (box.right > frame.right - gap) viewport.scrollLeft += box.right - frame.right + gap;
  }
  const header = el.closest("main")?.querySelector(".app-header");
  const top = (header?.getBoundingClientRect().bottom ?? 0) + gap;
  if (box.height === 0) return;
  if (box.top < top) window.scrollBy(0, box.top - top);
  else if (box.bottom > window.innerHeight - gap) window.scrollBy(0, box.bottom - window.innerHeight + gap);
}

function revealCloseNotice(notice: HTMLDivElement | null) {
  notice?.scrollIntoView?.({ block: "center" });
  notice?.querySelector("button")?.focus({ preventScroll: true });
}

function App() {
  // The language resolves once per mount from the system (v0.4 plan §4.5);
  // an explicit persisted choice (T05) overrides it when the preference
  // arrives. Every visible string, date and aria label uses the same
  // resolved language.
  const [lang, setLang] = useState<Language>(() => systemLanguage());
  const d = dictFor(lang);
  // The view machine lives in a pure reducer so its transitions are unit-tested
  // and no effect ever calls setState synchronously.
  const [view, dispatch] = useReducer(viewReducer, initialViewState);
  // Persisted preferences (T05). `null` means not loaded (or unavailable);
  // the settings section only renders when they are known.
  const [prefs, setPrefs] = useState<AppPreferences | null>(null);
  const [settingsError, setSettingsError] = useState(false);
  const [savingPrefs, setSavingPrefs] = useState(false);
  const preferenceSave = useRef(false);
  // The first-close tray explanation, opened by a Rust event when the user
  // closes the window before acknowledging it once.
  const [closeNoticeOpen, setCloseNoticeOpen] = useState(false);
  const closeNoticeRef = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (closeNoticeOpen) revealCloseNotice(closeNoticeRef.current);
  }, [closeNoticeOpen]);
  // Clock sampling happens in effects/events, never during rendering.
  const [now, setTick] = useState(() => Date.now());
  // Which agent ids currently have their per-model breakdown expanded.
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  // The seven-day trend filter: `null` means All agents, otherwise an agent id.
  // The raw selection is resolved against the visible range every render (see
  // activeFilter), so a vanished agent deterministically falls back to All.
  const [agentFilter, setAgentFilter] = useState<string | null>(null);
  // The click-pinned trend day, tracked by ISO date so refreshes and window
  // shifts can never misalign the detail: a date that leaves the visible range
  // simply stops matching and the panel disappears deterministically.
  // `undefined` means "no explicit choice yet" and follows the default — the
  // current window's last day (today), so the day-detail interaction and the
  // model-level breakdown are discoverable with zero clicks (review C1).
  // `null` is an explicit dismissal (bar re-click, Escape, close button) and
  // is never overridden by the default again.
  const [selectedDay, setSelectedDay] = useState<string | null | undefined>(
    undefined,
  );
  const [historyRange, setHistoryRange] = useState<7 | 30>(7);
  // 30-day aggregation (review B2): the window defaults to weekly buckets —
  // structurally identical to the 7-day view, no horizontal scroll — and a
  // per-day mode keeps the existing scroll behaviour for day-level drilling.
  const [historyAgg, setHistoryAgg] = useState<"week" | "day">("week");
  const [history, setHistory] = useState<HistoryUsage | null>(null);
  const [historyStatus, setHistoryStatus] = useState<"idle" | "loading" | "failed">("idle");
  const [waitingAgents, setWaitingAgents] = useState<{ id: string; displayName: string }[]>([]);
  const [filterMissing, setFilterMissing] = useState(false);
  const historyButton = useRef<HTMLButtonElement>(null);
  const historyRequest = useRef(0);
  const inFlight = useRef(false);
  const latest = useRef({ historyAgg, agentFilter, revision: -1 });
  useLayoutEffect(() => {
    latest.current = { historyAgg, agentFilter, revision: view.collection?.revision ?? -1 };
  }, [historyAgg, agentFilter, view.collection]);

  const historyPending = historyStatus === "loading";
  const hasHistoryData = historyRange === 30 && history !== null;
  const historyEmpty = hasHistoryData && history.days.every(day => day.totalTokens === 0);
  const trace = useRef<HistoryTrace>(undefined);
  useLayoutEffect(() => {
    if (!trace.current || historyRange !== 30) return;
    if (historyPending) return trace.current.frame("loading-frame");
    if (historyStatus === "idle" && history) {
      trace.current.note("commit");
      return trace.current.frame("data-frame");
    }
  }, [historyRange, historyStatus, historyPending, history]);

  // Entering a different range invalidates older responses. Updating the same
  // range leaves the chart mounted and keeps choices made during the request.
  const requestHistory = (operation: HistoryAction) => {
    if (inFlight.current) {
      operation?.note("ignored");
      return;
    }
    inFlight.current = true;
    const identity = ++historyRequest.current;
    setHistoryStatus("loading");
    const request = operation?.request(30);
    trace.current = request;
    const current = () => mounted.current && identity === historyRequest.current;
    const finish = (result: HistoryUsage | null) => {
      request?.note(result ? "resolved" : "rejected");
      if (!current()) {
        request?.note("superseded");
        return;
      }
      inFlight.current = false;
      if (!result || !validHistory(result)) {
        if (result) request?.note("invalid");
        setHistoryStatus("failed");
        return;
      }
      const { historyAgg: grain, agentFilter: filter } = latest.current;
      const missing = filter !== null && effectiveAgentFilter(filter, result.days) === null;
      setFilterMissing(missing);
      if (missing) setAgentFilter(null);
      setSelectedDay(pin => keepPin(history, result, pin, grain));
      setTick(Date.now());
      setHistory(result);
      setHistoryStatus("idle");
      setWaitingAgents([]);
    };
    void fetchUsageHistory(30, request?.traceId).then(finish, () => finish(null));
  };

  const chooseRange = (days: 7 | 30) => {
    const operation = action("range", days);
    if (days === historyRange) {
      operation?.note("ignored");
      return;
    }
    setHistoryRange(days);
    setHistory(null);
    setActiveDay(null);
    setSelectedDay(days === 7 ? undefined : null);
    setFilterMissing(false);
    setAgentFilter(activeFilter);
    if (days === 7) {
      ++historyRequest.current;
      trace.current?.note("left");
      trace.current = undefined;
      inFlight.current = false;
      setHistoryStatus("idle");
      setWaitingAgents([]);
      return;
    }
    setWaitingAgents(recognized);
    setHistoryAgg("week");
    requestHistory(operation);
  };

  // Toolkit for the per-day bar: which day (index) is active, and its computed
  // fixed-position placement. `null` hides the tooltip.
  const [activeDay, setActiveDay] = useState<number | null>(null);
  const [tooltipPos, setTooltipPos] = useState<{ left: number; top: number } | null>(
    null,
  );
  const dayEls = useRef<Array<HTMLElement | null>>([]);
  const tooltipEl = useRef<HTMLDivElement | null>(null);
  const moreMenuRef = useRef<HTMLDetailsElement | null>(null);
  const moreMenuSummaryRef = useRef<HTMLElement | null>(null);
  // Selecting a hidden chip moves it from the disclosure into the main row.
  // A refresh may also remove a focused chip. Respect a user who moved on.
  const filters = useRef<HTMLDivElement>(null);
  const focusedChip = useRef<HTMLElement | null>(null);
  const focusSwappedChip = useRef(false);
  useLayoutEffect(() => {
    const previous = focusedChip.current;
    if (focusSwappedChip.current || (previous && !previous.isConnected)) {
      const row = filters.current;
      if (row && (document.activeElement === document.body || row.contains(document.activeElement))) {
        const next = row.querySelector<HTMLButtonElement>(":scope > .filter-tab.active");
        next?.focus({ preventScroll: true });
        if (next) revealChartControl(next);
      }
      focusSwappedChip.current = false;
      if (focusedChip.current === previous) focusedChip.current = null;
    }
  });

  // Crossing from a full-width daily chart to two columns can move the
  // selected switch behind the sticky header (or out of the viewport).
  useLayoutEffect(() => {
    const selected = document.activeElement;
    if (selected instanceof HTMLElement && selected.closest(".history-controls")) {
      revealChartControl(selected);
    }
  }, [historyRange, historyAgg]);

  // Holds the async-returned unlisten functions so cleanup can release them even
  // when registration resolved after an unmount.
  const clientRefreshInFlight = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      trace.current?.note("unmount");
    };
  }, []);

  const focusUnlisten = useRef<(() => void) | undefined>(undefined);
  const trayUnlisten = useRef<(() => void) | undefined>(undefined);
  const noticeUnlisten = useRef<(() => void) | undefined>(undefined);

  const runRefresh = useCallback((trigger: RefreshTrigger, operation = action(trigger, 7)) => {
    if (clientRefreshInFlight.current) {
      operation?.note("ignored");
      return;
    }
    const startedAtRevision = latest.current.revision;
    const request = operation?.request(7);
    clientRefreshInFlight.current = true;
    void refreshUsageState(trigger, request?.traceId)
      .then(
        (state) => {
          request?.note("resolved");
          if (mounted.current) dispatch({ type: "state-received", state });
        },
        () => {
          request?.note("rejected");
          if (mounted.current) dispatch({ type: "transport-failed", startedAtRevision });
        },
      )
      .finally(() => {
        clientRefreshInFlight.current = false;
      });
  }, []);

  // Refetch when the window regains focus (it is never remounted when hidden to
  // the tray, so a mount-time fetch would otherwise show stale numbers). The
  // listener registration is async: cleanup handles both an already-resolved
  // unlisten and one that lands after unmount.
  useEffect(() => {
    let active = true;
    void getCurrentWindow()
      .onFocusChanged(({ payload: focused }) => {
        if (!active || !focused) return;
        runRefresh("focus");
      })
      .then(
        (fn) => {
          if (active) {
            focusUnlisten.current = fn;
          } else {
            // Unmounted while registration was in flight: release it right away
            // so the webview listener never leaks.
            fn();
          }
        },
        () => undefined,
      );
    return () => {
      active = false;
      focusUnlisten.current?.();
      focusUnlisten.current = undefined;
    };
  }, [runRefresh]);

  // Subscribe before reading current state. The revisioned reducer makes an
  // event/read race harmless, while the read recovers events missed before the
  // window existed. A stale/no-snapshot read triggers one safe refresh.
  useEffect(() => {
    let active = true;
    // Starting registration before the read closes the usual missed-event
    // window; the read does not wait for the async unlisten handle to resolve.
    void listen<UsageCollectionState>(
      "usage-state-updated",
      (event) => {
        if (active) {
          dispatch({ type: "state-received", state: event.payload });
        }
      },
    ).then(
      (fn) => {
        if (active) {
          trayUnlisten.current = fn;
        } else {
          fn();
        }
      },
      () => {
        // The state read below still gives a recoverable first view. A native
        // listener failure is not surfaced as a raw error string.
      },
    );

    void fetchUsageState().then(
      (state) => {
        if (!active) return;
        dispatch({ type: "state-received", state });
        if (needsRefresh(state)) runRefresh("startup");
      },
      () => {
        if (active) dispatch({ type: "transport-failed" });
      },
    );
    return () => {
      active = false;
      trayUnlisten.current?.();
      trayUnlisten.current = undefined;
    };
  }, [runRefresh]);

  // Refresh only the relative-time wording on a timer; this never starts a
  // worker, so the label can tick without extra collection.
  useEffect(() => {
    const id = window.setInterval(() => setTick(Date.now()), 60_000);
    return () => window.clearInterval(id);
  }, [setTick]);

  // Load the persisted preferences once and listen for the Rust first-close
  // event. An explicit language choice overrides the system resolution; a
  // preference failure degrades quietly to system language with no settings
  // section — usage data never depends on preferences.
  useEffect(() => {
    let active = true;
    void getPreferences().then(
      (loaded) => {
        if (!active) return;
        setPrefs(loaded);
        if (loaded.language !== "system") setLang(loaded.language);
      },
      () => undefined,
    );
    void listen("close-notice-requested", () => {
      if (active) {
        setCloseNoticeOpen(true);
        revealCloseNotice(closeNoticeRef.current);
      }
    }).then(
      (fn) => {
        if (active) {
          noticeUnlisten.current = fn;
        } else {
          fn();
        }
      },
      () => undefined,
    );
    return () => {
      active = false;
      noticeUnlisten.current?.();
      noticeUnlisten.current = undefined;
    };
  }, []);

  // Keep the fixed-position tooltip inside the viewport. Runs after commit so
  // the tooltip is measured before being placed. Synchronous setState here is
  // intentional (measure-and-position), so the lint guard is scoped to this
  // block only.
  // Block only: the measurement below sits a floating tooltip and intentionally
  // writes tooltipPos right after render (and again on resize/scroll/relayout).
  /* eslint-disable react-hooks/set-state-in-effect */
  const positionTooltip = useCallback(() => {
    const day = activeDay;
    if (day === null) {
      setTooltipPos(null);
      return;
    }
    const dayEl = dayEls.current[day];
    const tipEl = tooltipEl.current;
    if (!dayEl || !tipEl) return;
    const dayRect = dayEl.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    const margin = 8;
    const visible = dayEl.closest(".history-chart-scroll")?.getBoundingClientRect();
    if (visible && (dayRect.right <= visible.left || dayRect.left >= visible.right)) {
      tipEl.style.visibility = "hidden";
      return;
    }
    tipEl.style.visibility = "";
    tipEl.classList.remove("compact");

    // Beside the column when possible. In the middle of a small viewport,
    // prefer a short actionable hint over covering the focus ring.
    let tip = tipEl.getBoundingClientRect();
    if (tip.height > vh - 2 * margin ||
      (Math.max(dayRect.left, vw - dayRect.right) < tip.width + 2 * margin &&
       Math.max(dayRect.top, vh - dayRect.bottom) < tip.height + 2 * margin)) {
      tipEl.classList.add("compact");
      tip = tipEl.getBoundingClientRect();
    }
    let left = dayRect.right + margin;
    let top = dayRect.top + (dayRect.height - tip.height) / 2;
    if (left + tip.width > vw - margin) left = dayRect.left - margin - tip.width;
    if (left < margin) {
      left = dayRect.left + (dayRect.width - tip.width) / 2;
      top = dayRect.top - margin - tip.height;
      if (top < margin) top = dayRect.bottom + margin;
    }
    left = Math.max(margin, Math.min(left, vw - tip.width - margin));
    top = Math.max(margin, Math.min(top, vh - tip.height - margin));
    setTooltipPos((old) =>
      old?.left === left && old.top === top ? old : { left, top },
    );
  }, [activeDay]);

  // (Re)measure whenever the open day / series changes and keep the overlay
  // inside the viewport across window resizes and scrolling — a position:fixed
  // element stays put geometrically, so a relayout must re-clamp it.
  useLayoutEffect(() => {
    positionTooltip();
    window.addEventListener("resize", positionTooltip);
    window.addEventListener("scroll", positionTooltip, true);
    return () => {
      window.removeEventListener("resize", positionTooltip);
      window.removeEventListener("scroll", positionTooltip, true);
    };
  }, [positionTooltip, agentFilter, selectedDay, lang, history, view]);
  /* eslint-enable react-hooks/set-state-in-effect */

  const retry = () => runRefresh("manual");

  const toggleAgent = (id: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return next;
    });
  };

  const manualRefresh = () => {
    const operation = action("refresh", historyRange);
    runRefresh("manual", operation);
    if (historyRange === 30 && !historyPending) requestHistory(operation);
  };

  // Serialize preference requests; retain the saved language until success.
  // Failed saves return the optimistic controls to their previous values.
  const changePrefs = async (patch: PreferencesPatch) => {
    if (!prefs || preferenceSave.current) return;
    preferenceSave.current = true;
    setSavingPrefs(true);
    const previous = prefs;
    setSettingsError(false);
    setPrefs({ ...prefs, ...patch });
    try {
      const saved = await updatePreferences(patch);
      if (mounted.current) {
        setPrefs(saved);
        setLang(saved.language === "system" ? systemLanguage() : saved.language);
      }
    } catch {
      if (mounted.current) {
        setPrefs(previous);
        setLang(previous.language === "system" ? systemLanguage() : previous.language);
        setSettingsError(true);
      }
    } finally {
      preferenceSave.current = false;
      if (mounted.current) setSavingPrefs(false);
    }
  };

  // Runtime language switching is allowed (v0.4 plan §4.5); the Rust side
  // re-resolves the tray language from the same preference, so the tray and
  // the window stay in one language.
  const changeLanguage = (preference: LanguagePreference) => {
    void changePrefs({ language: preference });
  };

  const acknowledgeCloseNotice = async () => {
    if (preferenceSave.current) return;
    preferenceSave.current = true;
    setSavingPrefs(true);
    setSettingsError(false);
    try {
      const saved = await saveCloseNotice();
      if (mounted.current) { setPrefs(saved); setCloseNoticeOpen(false); }
    } catch {
      if (mounted.current) setSettingsError(true);
    } finally {
      preferenceSave.current = false;
      if (mounted.current) setSavingPrefs(false);
    }
  };

  const hideCloseNoticeOnce = () => {
    setCloseNoticeOpen(false);
    void hideMainWindow().catch(() => undefined);
  };

  // The first-close explanation must be reachable from every view state
  // (loading, error, dashboard) — the user can close the window during any.
  const closeNotice = closeNoticeOpen ? (
    <div ref={closeNoticeRef} className="close-notice" role="alert">
      <p className="close-notice-title">{d.closeNoticeTitle}</p>
      <p>{d.closeNoticeBody}</p>
      {settingsError && <p>{d.settingsSaveFailed}</p>}
      <div className="close-notice-actions">
        <button type="button" disabled={savingPrefs} onClick={() => void acknowledgeCloseNotice()}>
          {d.closeNoticeAcknowledge}
        </button>
        <button
          type="button"
          className="notice-secondary"
          onClick={hideCloseNoticeOnce}
        >
          {d.closeNoticeHideOnce}
        </button>
      </div>
    </div>
  ) : null;

  if (view.status === "loading") {
    return (
      <main className="shell status-panel" aria-live="polite">
        {closeNotice}
        <p className="eyebrow">Coding Agent Monitor</p>
        <h1>{d.loadingTitle}</h1>
      </main>
    );
  }

  if (view.status === "error") {
    return (
      <main className="shell status-panel" role="alert">
        {closeNotice}
        <p className="eyebrow">Coding Agent Monitor</p>
        <h1>{d.errorTitle}</h1>
        <p className="status-copy">{errorCopy(d, view.reason)}</p>
        <p className="status-copy">{d.errorHint}</p>
        <button type="button" onClick={retry}>
          {d.tryAgain}
        </button>
      </main>
    );
  }

  const { collection } = view;
  const snapshot = collection.snapshot;
  if (!snapshot) return null;
  const { summary } = snapshot;
  const historyDays = historyRange === 7 ? summary.last7Days : (history?.days ?? []);
  // Week aggregation (review B2): in week mode the whole trend pipeline runs
  // on merged 7-day buckets — real sums of the window's days, never fabricated
  // rows — so stacking, tooltips, the pinned panel and the filter behave
  // exactly as they do for days.
  const weekMode = historyRange === 30 && historyAgg === "week";
  const seriesDays: DailyUsage[] = weekMode
    ? buildWeekBuckets(historyDays)
    : historyDays;
  // The final bucket is partial whenever the window isn't an exact multiple of
  // 7 (30 days → four full weeks + 2 days). Comparing it against a full week
  // would read as a collapse, so it gets no delta line.
  const partialLastBucket =
    weekMode && historyDays.length % WEEK_BUCKET_DAYS !== 0 && seriesDays.length > 0;
  const historyScope = historyRange === 7 ? snapshot.scope : history?.scope;
  const historyAgeStatus = history && historyFreshness(history.collectedAt, now);
  const historyIsCurrent = historyScope?.endDate === collection.freshness.currentDate &&
    historyScope?.timeZone === collection.freshness.currentTimeZone;
  const historyWarning = !historyIsCurrent ? d.historyChanged
    : historyAgeStatus === "clock" ? d.historyClock
    : historyAgeStatus === "expired" ? d.historyExpired : null;

  const isCurrentScope =
    snapshot.scope.endDate === collection.freshness.currentDate &&
    snapshot.scope.timeZone === collection.freshness.currentTimeZone;
  const refreshFailed = collection.lastAttempt?.outcome === "failed";
  const stale = collection.freshness.status !== "fresh";
  const todayAgents = activeAgentRows(summary.today.agents);
  const shareText = formatPercent(summary.today.cacheReadShare);
  const updatedText = relativeTime(summary.collectedAt, new Date(), lang);

  // Recognized agents across the window (id -> display name, first-seen wins),
  // then ordered by the canonical fixed metadata so the chips read consistently.
  const recognized: { id: string; displayName: string }[] = [];
  const seen = new Set<string>();
  for (const agent of summary.today.agents) {
    if (!seen.has(agent.id)) {
      seen.add(agent.id);
      recognized.push({ id: agent.id, displayName: agent.displayName });
    }
  }
  for (const day of historyDays) {
    for (const agent of day.agents) {
      if (!seen.has(agent.id)) {
        seen.add(agent.id);
        recognized.push({ id: agent.id, displayName: agent.displayName });
      }
    }
  }
  for (const agent of waitingAgents) {
    if (!seen.has(agent.id)) recognized.push(agent);
  }
  recognized.sort(compareByMeta);

  // The trend chart honours the agent filter. The raw selection resolves
  // against the visible range first: if the selected agent has disappeared the
  // filter falls back to All deterministically (and its tab renders as such).
  // `chartDays` is the pure view-model (stacked vs single-agent); `trendSeries`
  // feeds the axis labels and the "Total" aggregate. In week mode both run on
  // the merged buckets, so the filter semantics carry over unchanged.
  const activeFilter = historyRange === 30 && !history
    ? agentFilter
    : effectiveAgentFilter(agentFilter, historyDays);
  const selectFilter = (id: string | null) => {
    setFilterMissing(false);
    setAgentFilter(id);
  };
  const allChart = buildAllChart(seriesDays);
  const chartDays =
    activeFilter === null
      ? allChart.days
      : buildAgentChart(seriesDays, activeFilter);
  const trendSeries = seriesDays.map((item) => dayValue(item, activeFilter));
  const trendTotal = trendSeries.reduce((sum, value) => sum + BigInt(value), 0n);

  // The effective pinned day: an explicit selection, or the default — the last
  // day of the visible window (today) until the user dismisses the panel. In
  // week mode the default date never matches a bucket, so the panel starts
  // closed there (prototype intent).
  const defaultSelectedKey =
    historyDays.length > 0 ? historyDays[historyDays.length - 1].date : null;
  const selectedKey = selectedDay === undefined ? defaultSelectedKey : selectedDay;

  // Trend filter tabs: canonically ordered agents, capped inline with the
  // overflow behind a keyboard-operable "More agents" disclosure. The effective
  // (not raw) selection drives the swap so a vanished agent never pins a tab.
  const chipLayout = visibleFilterAgents(recognized, activeFilter);
  const activeFilterName =
    activeFilter !== null
      ? (recognized.find((a) => a.id === activeFilter)?.displayName ??
        agentMeta(activeFilter).displayName)
      : null;

  // Direction of a comparison is stated with its time basis: the last day of
  // the current scope is today's running total vs yesterday's FULL day; every
  // other day pair is a full day vs its previous full day; week buckets
  // compare against the previous full week. There is no hourly data, so no
  // same-period comparison is claimed.
  const deltaBasisFor = (index: number): DeltaBasis => {
    if (weekMode) return "previous-week";
    return historyIsCurrent && index === historyDays.length - 1
      ? "yesterday-full-day"
      : "previous-day";
  };

  // The prior series item for a delta, or undefined when there is none: the
  // first item, and (in week mode) the partial current bucket, which must not
  // be compared against a full week.
  const prevSeriesItem = (index: number): DailyUsage | undefined => {
    if (weekMode && partialLastBucket && index === seriesDays.length - 1) {
      return undefined;
    }
    return index > 0 ? seriesDays[index - 1] : undefined;
  };

  // Axis tick and tooltip/panel date label: a single day shows MM/DD; a week
  // bucket shows its full range.
  const partialLabel = (item: DailyUsage) =>
    "dayCount" in item && typeof item.dayCount === "number" && item.dayCount < WEEK_BUCKET_DAYS
      ? d.shortPeriod(item.dayCount)
      : null;
  const seriesDateLabel = (item: DailyUsage) => {
    if (!("dateEnd" in item) || typeof item.dateEnd !== "string") return shortDate(item.date);
    const range = `${shortDate(item.date)}–${shortDate(item.dateEnd)}`;
    const partial = partialLabel(item);
    return partial ? `${range} · ${d.partialWeek} · ${partial}` : range;
  };

  // Header day-over-day delta (today vs the previous day in the window).
  const prevIndex = summary.last7Days.length - 2;
  const headerDelta =
    prevIndex >= 0
      ? formatDelta(
          summary.today.totalTokens,
          summary.last7Days[prevIndex].totalTokens,
          lang,
          isCurrentScope ? "yesterday-full-day" : "previous-day",
        )
      : null;

  const hideTooltip = () => setActiveDay(null);

  // Aggregation switch (review B2): re-bucketing invalidates the pinned
  // selection (a bucket start is not a day), so the panel closes deterministically.
  const changeAgg = (agg: "week" | "day") => {
    if (agg === historyAgg) return;
    setHistoryAgg(agg);
    setSelectedDay(null);
    setActiveDay(null);
  };

  // Dismiss the pinned day panel and hand focus back to its bar, so keyboard
  // users keep their place (the bar stays mounted for the whole window).
  const closeDetail = () => {
    const index = seriesDays.findIndex((item) => item.date === selectedKey);
    setSelectedDay(null);
    setActiveDay(null);
    const target = dayEls.current[index];
    target?.focus({ preventScroll: true });
    if (target) revealChartControl(target);
  };

  return (
    <main className="shell">
      {/* Product, last-success time and Refresh live together in the sticky
          header so the data's age is always visible — never scrolled away with
          the footer. Freshness failures additionally surface in the banners
          directly below. */}
      <header className="app-header">
        <div>
          <p className="eyebrow">Coding Agent Monitor</p>
          <h1>{isCurrentScope ? d.today : d.usageFor(snapshot.scope.endDate)}</h1>
          <p className="header-updated">
            {/* C3: a quiet working dot while any refresh (focus/tray/periodic
                included) is in flight — the Refresh button carries the
                accessible "Refreshing…" label; the dot is decorative. */}
            {collection.refreshing && (
              <span className="refresh-dot" aria-hidden="true" />
            )}
            <time dateTime={summary.collectedAt}>
              {new Date(summary.collectedAt).toLocaleString(
                lang === "zh-CN" ? "zh-CN" : "en-US",
              )}
            </time>
            {" · "}
            {d.footerUpdated(updatedText)}
          </p>
        </div>
        <button
          className={collection.refreshing ? "refresh-btn refreshing" : "refresh-btn"}
          type="button"
          onClick={manualRefresh}
          disabled={collection.refreshing}
        >
          <svg
            className="refresh-icon"
            viewBox="0 0 16 16"
            aria-hidden="true"
            focusable="false"
          >
            <title />
            <path
              d="M13.5 8a5.5 5.5 0 1 1-1.6-3.9M13.5 2.7V6H10"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.6"
              strokeLinecap="round"
              strokeLinejoin="round"
            />
          </svg>
          {collection.refreshing ? d.refreshing : historyPending ? d.summaryOnly : d.refresh}
        </button>
      </header>

      {closeNotice}

      {(view.transportFailed || refreshFailed || stale) && (
        <div className="stale-banner" role="status">
          <span>
            {view.transportFailed ? d.refreshTransport : refreshFailed && stale
              ? d.staleFailedOld(snapshot.scope.endDate)
              : refreshFailed
                ? d.staleFailedRecent
                : d.staleOld(snapshot.scope.endDate)}
          </span>
          <button type="button" onClick={retry}>
            {d.retry}
          </button>
        </div>
      )}

      <div className={historyRange === 30 && !weekMode ? "dash-grid daily-grid" : "dash-grid"}>
        <section className="dash-left" aria-labelledby="today-heading">
          <h2 id="today-heading" className="sr-only">
            {isCurrentScope ? d.todaySrHeading : d.todaySrHeadingFor(snapshot.scope.endDate)}
          </h2>
          <p className="total">{formatTokens(summary.today.totalTokens)}</p>
          {headerDelta?.label && (
            <p className={`total-delta ${deltaClass(headerDelta.kind)}`}>
              {headerDelta.label}
            </p>
          )}
          <p className="unit">{d.tokensUnit}</p>

          <div className="meta">
            <div className="meta-cost">
              <CostSlot cost={summary.today} hasUsage={summary.today.totalTokens > 0} lang={lang} />
            </div>
            {shareText !== null && (
              <>
                <span className="meta-sep" aria-hidden="true">
                  {" "}·{" "}
                </span>
                <span className="meta-cache">{d.cachedInput(shareText)}</span>
              </>
            )}
          </div>

          {/* Composition strip (review B1 + A3): today's core "where did the
              tokens go" data, zero scroll from the big number. Hidden only
              when there is nothing to compose. */}
          {summary.today.totalTokens > 0 && todayAgents.length > 0 && (
            <CompositionBar
              total={summary.today.totalTokens}
              agents={todayAgents}
              breakdown={summary.today.tokenBreakdown}
              d={d}
            />
          )}

          {todayAgents.length > 0 ? (
            <div className="agent-list">
              {todayAgents.map((agent) => {
                const meta = agentMeta(agent.id);
                const hasModels = agent.models.length > 0;
                const isOpen = expanded.has(agent.id);
                const modelCoverageGap = hasModels
                  ? Math.max(
                      0,
                      agent.tokens -
                        agent.models.reduce((sum, m) => sum + m.totalTokens, 0),
                    )
                  : 0;
                // Cached-input share summed across the agent's models, weighted by
                // tokens (never an average of per-model percentages). Shown only
                // for multi-model agents with no unattributed residual: the models
                // cover the denominator (input+cacheRead+cacheCreation) exactly,
                // so the aggregate is trustworthy. Any residual would make the
                // subset misrepresent the agent, so we hide it.
                const agentCacheShare =
                  hasModels &&
                  agent.models.length >= 2 &&
                  modelCoverageGap === 0
                    ? cacheInputShare(
                        agent.models.reduce((sum, m) => sum + m.inputTokens, 0),
                        agent.models.reduce(
                          (sum, m) => sum + m.cacheReadTokens,
                          0,
                        ),
                        agent.models.reduce(
                          (sum, m) => sum + m.cacheCreationTokens,
                          0,
                        ),
                      )
                    : null;
                // Agents with models: the WHOLE row (name + caret + tokens) is
                // one accessible toggle — a full-width click/keyboard target
                // with aria-expanded and a clear focus ring. The caret is
                // decorative; direction comes from aria-expanded, not colour.
                // The 3px share sliver (review A3) echoes the composition
                // strip above; it is decorative, the figures are the row text.
                const shareOfToday =
                  summary.today.totalTokens > 0
                    ? (agent.tokens / summary.today.totalTokens) * 100
                    : 0;
                const rowContent = (
                  <>
                    <span className="agent-lead">
                      <Sigil id={agent.id} colorVar={meta.colorVar} />
                      <span className="agent-toggle-group">
                        {/* Agents without models keep an empty, faded spacer
                            so names align; it is not an expander. */}
                        {hasModels ? (
                          <span className="chevron" aria-hidden="true">
                            {isOpen ? "▾" : "▸"}
                          </span>
                        ) : (
                          <span className="chevron chevron-placeholder" aria-hidden="true" />
                        )}
                        <span className="agent-name">{agent.displayName}</span>
                      </span>
                    </span>
                    <span className="agent-tokens">
                      {formatTokens(agent.tokens)}
                    </span>
                    <span className="agent-share" aria-hidden="true">
                      <span
                        style={{
                          width: `${shareOfToday}%`,
                          background: `var(${meta.colorVar})`,
                        }}
                      />
                    </span>
                  </>
                );
                return (
                  <div className="agent-block" key={agent.id}>
                    {hasModels ? (
                      <button
                        type="button"
                        className="agent-row agent-toggle"
                        onClick={() => toggleAgent(agent.id)}
                        aria-expanded={isOpen}
                        aria-controls={`agent-models-${agent.id}`}
                      >
                        {rowContent}
                      </button>
                    ) : (
                      <div className="agent-row">
                        {rowContent}
                      </div>
                    )}
                    {isOpen && hasModels && (
                      <div
                        className="agent-models"
                        id={`agent-models-${agent.id}`}
                      >
                        <div className="agent-cost">
                          <CostSlot cost={agentCost(agent)} hasUsage={agent.tokens > 0} lang={lang} scope={agent.displayName} />
                        </div>
                        {(agent.reasoningTokens > 0 ||
                          agent.unclassifiedTokens > 0 ||
                          agentCacheShare !== null) && (
                          <div className="model-agent-notes">
                            {agent.reasoningTokens > 0 && (
                              <p className="model-agent-summary">
                                {d.includesReasoning(formatTokens(agent.reasoningTokens))}
                              </p>
                            )}
                            {agent.unclassifiedTokens > 0 && (
                              <p className="model-agent-summary">
                                {d.includesUnclassified(formatTokens(agent.unclassifiedTokens))}
                              </p>
                            )}
                            {agentCacheShare !== null && (
                              <p className="model-agent-summary">
                                {d.cacheAcrossModels(
                                  String(formatPercent(agentCacheShare)),
                                  agent.models.length,
                                )}
                              </p>
                            )}
                          </div>
                        )}
                        <dl className="model-list">
                          {agent.models.map((model) => {
                            const modelShare = cacheInputShare(
                              model.inputTokens,
                              model.cacheReadTokens,
                              model.cacheCreationTokens,
                            );
                            const composition = [
                              `${formatTokens(model.inputTokens)} ${d.modelComp.in}`,
                              `${formatTokens(model.outputTokens)} ${d.modelComp.out}`,
                              `${formatTokens(model.cacheReadTokens)} ${d.modelComp.cacheRead}`,
                              ...(model.cacheCreationTokens > 0
                                ? [`${formatTokens(model.cacheCreationTokens)} ${d.modelComp.creation}`]
                                : []),
                              ...(modelShare !== null
                                ? [d.cachedInput(String(formatPercent(modelShare)))]
                                : []),
                            ].join(" · ");
                            return (
                              <div className="model-row" key={model.modelName}>
                                <dt>
                                  <span className="model-name">
                                    {model.modelDisplayName}
                                    {agent.missingPricingModels?.includes(model.modelName) && (
                                      <span className="missing-price"> · {d.missingPrice}</span>
                                    )}
                                  </span>
                                  <span className="model-composition">
                                    {composition}
                                  </span>
                                </dt>
                                <dd>{formatTokens(model.totalTokens)}</dd>
                              </div>
                            );
                          })}
                        </dl>
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          ) : (
            <div className="empty-state">
              <p>
                {isCurrentScope ? d.emptyToday : d.emptyFor(snapshot.scope.endDate)}
              </p>
              <details className="empty-help">
                <summary>{d.whyNoUsage}</summary>
                <p>{d.emptyHelp}</p>
              </details>
            </div>
          )}

          {/* B3 扩展卡槽:配额/预算监控(docs/QUOTA_MONITOR_FEASIBILITY.md)的
              预留插入点。空态不渲染、不接数据;未来以同尺寸卡片插入此位置,
              与被钉住的日详情面板同属"确需边界"的披露/模块。 */}

        </section>

        <section className="dash-right" aria-labelledby="trend-heading">
          <div className="section-heading">
            <h2 id="trend-heading">{historyRange === 7 ? d.last7Days : d.last30Days}</h2>
            <span>{historyRange === 30 && !history ? "—" : d.total(trendTotal <= BigInt(Number.MAX_SAFE_INTEGER) ? formatTokens(Number(trendTotal)) : trendTotal.toLocaleString(lang))}</span>
          {historyDays.length > 0 && (
            <div className="range-cost">
              <CostSlot
                cost={rangeCost(historyDays, activeFilter, historyRange === 30 ? history : null)}
                hasUsage={trendTotal > 0n}
                lang={lang}
                scope={activeFilterName}
              />
            </div>
          )}
          <div className="history-controls" role="group" aria-label={d.historyRange}>
            <button type="button" aria-pressed={historyRange === 7} onClick={() => chooseRange(7)}>{d.days7}</button>
            <button ref={historyButton} type="button" aria-pressed={historyRange === 30} onClick={() => chooseRange(30)}>{d.days30}</button>
          </div>
          {/* Aggregation switch (review B2): only meaningful with 30-day data
              on screen; the default is the scroll-free week bucket view. */}
          {historyRange === 30 && history && (
            <div className="history-controls" role="group" aria-label={d.aggMode}>
              <button type="button" aria-pressed={historyAgg === "week"} onClick={() => changeAgg("week")}>{d.aggWeek}</button>
              <button type="button" aria-pressed={historyAgg === "day"} onClick={() => changeAgg("day")}>{d.aggDay}</button>
            </div>
          )}
          </div>
          {historyRange === 30 && (
            <div className="history-status">
              <div className="history-feedback">
                <span role="status" aria-atomic="true">
                  {historyPending ? (history ? d.historyUpdating : d.historyLoading)
                    : historyStatus === "failed" ? (history ? d.historyUpdateFailed : d.historyFailed)
                    : <span className="sr-only">{d.historyReady}</span>}
                </span>
                {historyPending && <WaitTime d={d} />}
                {historyStatus === "failed" && (
                  <button type="button" onClick={() => {
                    historyButton.current?.focus();
                    requestHistory(action("retry", 30));
                  }}>{d.retry}</button>
                )}
              </div>
              {history && (
                <div className="history-summary-row">
                  <details className="history-meta">
                    <summary>
                      {history.scope.startDate} – {history.scope.endDate}
                      {historyAgeStatus !== "clock" && <> · {relativeTime(history.collectedAt, new Date(now), lang)}</>}
                      {historyWarning && <strong className="history-warning">{historyWarning}</strong>}
                    </summary>
                    <p>{history.scope.startDate} – {history.scope.endDate} · {history.scope.timeZone} · {d.historyIncludesToday}</p>
                    {historyWarning && <p>{d.historyOld}</p>}
                  </details>
                  <button
                    type="button"
                    className="text-action history-only"
                    aria-disabled={historyPending}
                    onClick={() => requestHistory(action("refresh", 30))}
                  >
                    {d.historyOnly}
                  </button>
                </div>
              )}
              {historyEmpty && <p className="history-empty">{d.historyEmpty}</p>}
              {filterMissing && <p role="status">{d.filterMissing}</p>}
            </div>
          )}
          {/* Trend filter chips: capped inline; the overflow stays keyboard-
              reachable behind a native details disclosure. The chip state and
              the swap rule follow the EFFECTIVE filter, so a selection whose
              agent vanished renders as All instead of a stuck pressed chip. */}
          <div
            ref={filters}
            className="trend-filter"
            role="group"
            aria-label={d.filterByAgent}
            onFocusCapture={(event) => { focusedChip.current = event.target; }}
            onBlurCapture={(event) => {
              if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) {
                focusedChip.current = null;
              }
            }}
          >
            <button
              type="button"
              className={activeFilter === null ? "filter-tab active" : "filter-tab"}
              aria-pressed={activeFilter === null}
              onClick={() => selectFilter(null)}
            >
              {d.all}
            </button>
            {chipLayout.visible.map((agent) => {
              const meta = agentMeta(agent.id);
              const active = activeFilter === agent.id;
              return (
                <button
                  type="button"
                  key={agent.id}
                  className={
                    active ? "filter-tab active" : "filter-tab"
                  }
                  aria-pressed={active}
                  onClick={() => selectFilter(active ? null : agent.id)}
                  style={
                    {
                      "--tab-color": `var(${meta.colorVar})`,
                    } as CSSProperties
                  }
                >
                  <Sigil id={agent.id} colorVar={meta.colorVar} />
                  {agent.displayName}
                </button>
              );
            })}
            {chipLayout.hidden.length > 0 && (
              <details
                className="filter-more"
                ref={moreMenuRef}
                onKeyDown={(event) => {
                  if (event.key === "Escape" && moreMenuRef.current?.open) {
                    moreMenuRef.current.open = false;
                    moreMenuSummaryRef.current?.focus();
                  }
                }}
              >
                <summary
                  className="text-action filter-more-summary"
                  ref={moreMenuSummaryRef}
                >
                  <Sigil id="others" colorVar="--agent-others" />
                  {d.moreAgents(chipLayout.hidden.length)}
                  <span aria-hidden="true"> ▸</span>
                </summary>
                <div
                  className="filter-more-menu"
                  role="group"
                  aria-label={d.moreAgents(chipLayout.hidden.length)}
                >
                  {chipLayout.hidden.map((agent) => {
                    const meta = agentMeta(agent.id);
                    const active = activeFilter === agent.id;
                    return (
                      <button
                        type="button"
                        key={agent.id}
                        className={
                          active ? "filter-tab active" : "filter-tab"
                        }
                        aria-pressed={active}
                        onClick={() => {
                          selectFilter(active ? null : agent.id);
                          focusSwappedChip.current = true;
                          if (moreMenuRef.current) moreMenuRef.current.open = false;
                        }}
                        style={
                          {
                            "--tab-color": `var(${meta.colorVar})`,
                          } as CSSProperties
                        }
                      >
                        <Sigil id={agent.id} colorVar={meta.colorVar} />
                        {agent.displayName}
                      </button>
                    );
                  })}
                </div>
              </details>
            )}
          </div>
          {historyDays.length > 0 && !historyEmpty && (
            <p className="trend-hint">
              {activeFilter ? d.filterTrendOnly : weekMode ? d.scaleAllWeek : d.scaleAll}
            </p>
          )}

          <HistoryViewport
            datesKey={historyRange === 30 && !weekMode ? history?.scope.startDate : undefined}
            d={d}
          >
          <div
            className={
              historyRange === 30
                ? weekMode
                  ? "trend trend-week"
                  : "trend trend-30"
                : "trend"
            }
          >
            {chartDays.map((chartDay, index) => {
              const item = seriesDays[index];
              const isSelected = selectedKey === item.date;
              // A4: today's bar — the last day of the current-scope window in a
              // day-grain view — carries the strongest value label. Week
              // buckets never claim "today".
              const isToday =
                historyIsCurrent && !weekMode && index === seriesDays.length - 1;
              const valueLabel = formatTokens(trendSeries[index]);
              const aria = activeFilter === null
                ? allDayAriaLabel(
                    item,
                    prevSeriesItem(index)?.totalTokens,
                    lang,
                    deltaBasisFor(index),
                    weekMode ? seriesDateLabel(item) : undefined,
                  )
                : agentDayAriaLabel(
                    item,
                    activeFilter,
                    (() => {
                      const prev = prevSeriesItem(index);
                      return prev
                        ? (prev.agents.find((a) => a.id === activeFilter)
                            ?.tokens ?? 0)
                        : undefined;
                    })(),
                    lang,
                    deltaBasisFor(index),
                    weekMode ? seriesDateLabel(item) : undefined,
                  );
              return (
                <button
                  type="button"
                  className={[
                    isSelected ? "trend-day selected" : "trend-day",
                    isToday ? "is-today" : "",
                  ]
                    .filter(Boolean)
                    .join(" ")}
                  key={item.date}
                  data-date={item.date}
                  ref={(el) => {
                    dayEls.current[index] = el;
                  }}
                  aria-label={aria}
                  aria-pressed={isSelected}
                  onMouseEnter={() => setActiveDay(index)}
                  onMouseLeave={hideTooltip}
                  onFocus={(event) => {
                    setActiveDay(index);
                    if (event.currentTarget.matches(":focus-visible")) revealChartControl(event.currentTarget);
                  }}
                  onBlur={hideTooltip}
                  // Click pins the day into the stable in-flow detail panel;
                  // clicking the selected day again unpins it. Escape clears
                  // both the hover tooltip and the pinned selection.
                  onClick={() => setSelectedDay(isSelected ? null : item.date)}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      hideTooltip();
                      setSelectedDay(null);
                      return;
                    }
                    const target =
                      event.key === "ArrowLeft" ? Math.max(0, index - 1) :
                      event.key === "ArrowRight" ? Math.min(index + 1, chartDays.length - 1) :
                      event.key === "Home" ? 0 :
                      event.key === "End" ? chartDays.length - 1 : null;
                    if (target !== null) {
                      event.preventDefault();
                      dayEls.current[target]?.focus({ preventScroll: true });
                    }
                  }}
                >
                  <span className={valueLabel.length > 6 ? "trend-value wide-value" : "trend-value"}>
                    {valueLabel}
                  </span>
                  <span className="bar-track">
                    {chartDay.segments.map((seg) => (
                      <span
                        key={seg.agentId}
                        className={`bar-segment${seg.isTop ? " is-top" : ""}`}
                        style={{
                          height: `${seg.height}%`,
                          background: `var(${seg.colorVar})`,
                        }}
                      />
                    ))}
                    <span className="bar-baseline" aria-hidden="true" />
                  </span>
                  <span className="trend-date">
                    {shortDate(item.date)}
                    {"dateEnd" in item && typeof item.dateEnd === "string" && (
                      <>–<wbr />{shortDate(item.dateEnd)}</>
                    )}
                    {partialLabel(item) && <span className="trend-partial">{partialLabel(item)}</span>}
                  </span>
                </button>
              );
            })}
          </div>

          </HistoryViewport>

          {/* Hover/focus tooltip — the fixed, clamped overlay. It is suppressed
              on the pinned day, whose details already live in the panel below. */}
          {activeDay !== null &&
            seriesDays[activeDay] && seriesDays[activeDay]?.date !== selectedKey && (
              <div
                className="chart-tooltip"
                role="tooltip"
                ref={tooltipEl}
                style={tooltipPos ?? undefined}
              >
                <DayDetailContent
                  floating
                  day={seriesDays[activeDay]!}
                  prevDay={prevSeriesItem(activeDay)}
                  filter={activeFilter}
                  filterName={activeFilterName}
                  grouping={allChart.grouping}
                  d={d}
                  lang={lang}
                  basis={deltaBasisFor(activeDay)}
                  dateLabel={weekMode ? seriesDateLabel(seriesDays[activeDay]!) : undefined}
                />
              </div>
            )}

          {/* Click-pinned stable detail: rendered from the selected ISO date, so
              refreshes and window shifts can never misalign it — a date that
              leaves the visible range simply closes the panel. */}
          {(() => {
            const selected =
              selectedKey !== null
                ? seriesDays.find((item) => item.date === selectedKey)
                : undefined;
            if (!selected) return null;
            const selectedIndex = seriesDays.indexOf(selected);
            return (
              <div
                className="day-detail"
                role="region"
                aria-label={weekMode ? d.periodDetailRegion : d.dayDetailRegion}
              >
                {/* Fixed-position close (review C2): the pin's dismissal lives
                    in the panel it belongs to, so the heading row never
                    reflows when a day is pinned. Clicking the pinned bar or
                    pressing Escape works exactly the same. */}
                <button
                  type="button"
                  className="dd-close"
                  aria-label={d.closeDetail}
                  onClick={closeDetail}
                >
                  ✕
                </button>
                <DayDetailContent
                  day={selected}
                  prevDay={prevSeriesItem(selectedIndex)}
                  filter={activeFilter}
                  filterName={activeFilterName}
                  grouping={allChart.grouping}
                  d={d}
                  lang={lang}
                  basis={deltaBasisFor(selectedIndex)}
                  dateLabel={weekMode ? seriesDateLabel(selected) : undefined}
                />
                <div className="selected-cost">
                  <CostSlot
                    cost={activeFilter === null ? selected : rangeCost([selected], activeFilter)}
                    hasUsage={dayValue(selected, activeFilter) > 0}
                    lang={lang}
                    scope={activeFilterName}
                  />
                </div>
                <p>{weekMode ? d.selectedWeekAll : d.selectedDayAll}</p>
                <BreakdownList total={selected.totalTokens} breakdown={selected.tokenBreakdown} d={d} />
                {sortAgents(selected.agents).map(agent => <details key={agent.id} className="history-models">
                  <summary>
                    <Sigil id={agent.id} colorVar={agentMeta(agent.id).colorVar} />
                    {agent.displayName} · {agent.tokens.toLocaleString(lang)} Token
                  </summary>
                  <div className="agent-cost">
                    <CostSlot cost={agentCost(agent)} hasUsage={agent.tokens > 0} lang={lang} scope={agent.displayName} />
                  </div>
                  {agent.reasoningTokens > 0 && <p>{d.includesReasoning(agent.reasoningTokens.toLocaleString(lang))}</p>}
                  {agent.unclassifiedTokens > 0 && <p>{d.includesUnclassified(agent.unclassifiedTokens.toLocaleString(lang))}</p>}
                  {agent.models.map(model => <div key={model.modelName}>
                    <p>
                      {model.modelDisplayName} · {model.totalTokens.toLocaleString(lang)} Token
                      {agent.missingPricingModels?.includes(model.modelName) && (
                        <span className="missing-price"> · {d.missingPrice}</span>
                      )}
                    </p>
                    <BreakdownList total={model.totalTokens} breakdown={{ ...model, reasoningTokens: 0, unclassifiedTokens: 0 }} d={d} />
                  </div>)}
                  {agent.models.length === 0 && <p>{d.noModelDetails}</p>}
                </details>)}

              </div>
            );
          })()}
        </section>
      </div>

      {/* On-demand detail tier: today's token composition and the statistics
          explainer expand here, below the core summary and the trend. */}
      <section className="dash-details">
        <details className="breakdown-section">
          <summary className="section-heading breakdown-summary">
            <h2 id="breakdown-heading">{d.tokenBreakdown}</h2>
            <span>
              {isCurrentScope
                ? d.shareOfToday
                : d.shareOf(snapshot.scope.endDate)}
            </span>
          </summary>
          <BreakdownList
            total={summary.today.totalTokens}
            breakdown={summary.today.tokenBreakdown}
            d={d}
          />
        </details>

        {/* Statistics explainer: what is counted, how token types are
            defined, the cached-input denominator, and the cost estimate's
            meaning. Static, local-only copy — no data dependency. */}
        <details className="about-stats">
          <summary>{d.aboutTitle}</summary>
          <div className="about-body">
            <p>
              <strong>{d.aboutScope}</strong> {d.aboutScopeBody}
            </p>
            <p>
              <strong>{d.aboutTypes}</strong> {d.aboutTypesBody}
            </p>
            <p>
              <strong>{d.aboutCache}</strong>
              {d.aboutCacheBody}
            </p>
            <p>
              <strong>{d.aboutCost}</strong>
              {d.aboutCostBody}
            </p>
          </div>
        </details>

        {/* Minimal preferences (T05): launch behaviour and language only —
            a collapsed section inside the existing window, no settings
            centre. Hidden entirely when preferences are unavailable. */}
        {prefs && (
          <details className="settings-section">
            <summary>{d.settingsTitle}</summary>
            <div className="settings-body">
              <label className="setting-row">
                <span className="setting-name">{d.languageLabel}</span>
                <select
                  disabled={savingPrefs}
                  value={prefs.language}
                  onChange={(event) =>
                    changeLanguage(event.target.value as LanguagePreference)
                  }
                >
                  <option value="system">{d.languageSystem}</option>
                  <option value="zh-CN">中文（简体）</option>
                  <option value="en">English</option>
                </select>
              </label>
              <label className="setting-row setting-check">
                <input
                  type="checkbox"
                  disabled={savingPrefs}
                  checked={prefs.startWithWindows}
                  onChange={(event) =>
                    void changePrefs({
                      startWithWindows: event.target.checked,
                    })
                  }
                />
                <span>{d.startWithWindows}</span>
              </label>
              <label className="setting-row setting-check">
                <input
                  type="checkbox"
                  disabled={savingPrefs}
                  checked={prefs.startHiddenToTray}
                  onChange={(event) =>
                    void changePrefs({
                      startHiddenToTray: event.target.checked,
                    })
                  }
                />
                <span>{d.startHiddenToTray}</span>
              </label>
              {settingsError && (
                <p className="settings-error" role="status">
                  {d.settingsSaveFailed}
                </p>
              )}
            </div>
          </details>
        )}
      </section>
    </main>
  );
}

export default App;
