// Built out of normal releases. Only bounded, numeric or enumerated fields
// are retained in memory. Never log the IPC arguments, result or exception.
type Trigger = "range" | "retry" | "refresh" | "focus" | "startup" | "manual" | "tray" | "periodic" | "recovery";
type Event = "click" | "ignored" | "invoke" | "resolved" | "rejected" |
  "loading-frame" | "left" | "superseded" | "invalid" | "commit" | "data-frame" | "unmount";

interface Mark {
  action: number;
  traceId?: number;
  days: 7 | 30;
  trigger: Trigger;
  event: Event;
  ms: number;
  hidden: boolean;
}
let serial = 0;
const enabled = import.meta.env.VITE_CAM_HISTORY_DIAGNOSTICS === "1";

function mark(context: Pick<Mark, "action" | "traceId" | "days" | "trigger">, event: Event) {
  const w = window as Window & { __CAM_HISTORY_TIMINGS__?: Mark[] };
  const marks = w.__CAM_HISTORY_TIMINGS__ ??= [];
  if (marks.length >= 512) marks.shift();
  marks.push({ ...context, event, ms: performance.now(), hidden: document.hidden });
}

export function action(trigger: Trigger, days: 7 | 30) {
  if (!enabled) return;
  const id = ++serial;
  const context = { action: id, trigger, days };
  mark(context, "click");
  return {
    note: (event: Event) => mark(context, event),
    request(range: 7 | 30) {
      const request = { ...context, days: range, traceId: ++serial };
      mark(request, "invoke");
      return {
        traceId: request.traceId,
        note: (event: Event) => mark(request, event),
        frame(event: "loading-frame" | "data-frame") {
          const frame = requestAnimationFrame(() => mark(request, event));
          return () => cancelAnimationFrame(frame);
        },
      };
    },
  };
}

export type HistoryAction = ReturnType<typeof action>;
export type HistoryTrace = ReturnType<NonNullable<HistoryAction>["request"]>;
