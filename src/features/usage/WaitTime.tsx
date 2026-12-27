import { useEffect, useState } from "react";
import type { Dict } from "./i18n";

// Only this small status fragment ticks, never the chart or the screen
// reader's live region. Throttled timers catch up from a monotonic clock.
export function WaitTime({ d }: { d: Dict }) {
  const [since] = useState(() => performance.now());
  const [seconds, setSeconds] = useState(0);
  useEffect(() => {
    let timer: number | undefined;
    const update = () => {
      clearTimeout(timer);
      if (document.hidden) return;
      const elapsed = Math.floor(performance.now() - since);
      setSeconds(Math.floor(elapsed / 1000));
      timer = window.setTimeout(update, 1000 - elapsed % 1000);
    };
    document.addEventListener("visibilitychange", update);
    timer = window.setTimeout(update, Math.max(0, 3000 - (performance.now() - since)));
    return () => {
      document.removeEventListener("visibilitychange", update);
      clearTimeout(timer);
    };
  }, [since]);
  return <>
    {seconds >= 3 && <span aria-live="off">{d.waitSeconds(seconds)}</span>}
    {seconds >= 10 && <span role="status">{d.historyLeave}</span>}
  </>;
}
