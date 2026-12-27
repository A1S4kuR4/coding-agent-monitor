import { useLayoutEffect, useRef, type ReactNode } from "react";
import type { Dict } from "./i18n";

type Anchor = { date: string; offset: number };

/** Leave the scroll frame mounted when refreshing. Anchor by date and offset,
 * including a partial column, so resizing and rolling the window keep the
 * user's place. Only initial entry and an explicit jump follow the latest day. */
export function HistoryViewport({
  datesKey,
  d,
  children,
}: {
  datesKey?: string;
  d: Dict;
  children: ReactNode;
}) {
  const viewport = useRef<HTMLDivElement>(null);
  const visibleDates = useRef<HTMLSpanElement>(null);
  const anchor = useRef<Anchor | null>(null);

  useLayoutEffect(() => {
    const frame = viewport.current;
    const label = visibleDates.current;
    if (!datesKey || !frame || !label) {
      anchor.current = null;
      return;
    }
    const bars = Array.from(frame.querySelectorAll<HTMLButtonElement>(".trend-day"));
    if (!bars.length) return;

    // Only the label changes on scroll. Avoid rerendering the 30 buttons.
    const measure = () => {
      const box = frame.getBoundingClientRect();
      const full = bars.filter((bar) => {
        const { left, right } = bar.getBoundingClientRect();
        return left >= box.left - 1 && right <= box.right + 1;
      });
      if (!full.length) return;
      const first = full[0];
      const last = full[full.length - 1];
      const dates = first.dataset.date + " – " + last.dataset.date;
      if (label.textContent !== dates) label.textContent = dates;
      anchor.current = {
        date: first.dataset.date!,
        offset: first.getBoundingClientRect().left - box.left,
      };
    };

    const restore = () => {
      const saved = anchor.current;
      const start = bars.find((bar) => bar.dataset.date === saved?.date);
      if (!saved) {
        frame.scrollLeft = frame.scrollWidth;
      } else if (start) {
        frame.scrollLeft += start.getBoundingClientRect().left -
          frame.getBoundingClientRect().left - saved.offset;
      } else {
        frame.scrollLeft = 0;
      }
      measure();
    };
    restore();
    frame.addEventListener("scroll", measure, { passive: true });
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(restore) : null;
    observer?.observe(frame);
    return () => {
      observer?.disconnect();
      frame.removeEventListener("scroll", measure);
    };
  }, [datesKey]);

  return (
    <>
      {datesKey && (
        <div className="history-navigation">
          <span>
            <span className="sr-only">{d.visibleDates} </span>
            <span className="history-visible-dates" ref={visibleDates} />
          </span>
          <button
            type="button"
            className="text-action history-latest"
            onClick={() => {
              const frame = viewport.current;
              if (frame) {
                frame.scrollLeft = frame.scrollWidth;
                frame.querySelector<HTMLButtonElement>(".trend-day:last-child")?.focus();
              }
            }}
          >
            {d.latestDay}
          </button>
        </div>
      )}
      <div className="history-chart-scroll" ref={viewport}>
        {children}
      </div>
    </>
  );
}
