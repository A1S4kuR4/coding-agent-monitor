import { useId, useLayoutEffect, useRef, useState } from "react";

import type { CostCoverage } from "../../types/usage";
import { costDisplay, pricedShareText } from "./costDisplay";
import { dictFor, type Language } from "./i18n";

interface CostSlotProps {
  cost: CostCoverage;
  hasUsage: boolean;
  lang: Language;
  /** Omitted for today, null for the all-agent trend, otherwise the agent. */
  scope?: string | null;
}

export function CostSlot({ cost, hasUsage, lang, scope }: CostSlotProps) {
  const d = dictFor(lang);
  const missing = cost.missingPricingModels ?? [];
  const reason = missing.length ? "missingModelPricing" : cost.costUnknownReason ?? null;
  const display = costDisplay(cost.estimatedCostUsd ?? null, reason, hasUsage, lang, cost.knownCostUsd);
  const label = (text: string) => scope === undefined ? text
    : scope === null ? d.allAgentsCost(text) : `${scope} · ${text}`;
  if (display.kind === "value" || display.kind === "notApplicable") {
    return <span>{label(display.text)}</span>;
  }

  const share = pricedShareText(cost.pricedTokenShare);
  const partial = display.kind === "partial";
  return (
    <CostInfo
      name={`${label(display.text)} · ${d.costDetails}`}
      text={label(display.short)}
      title={d.costDetails}
    >
      <strong>{label(display.text)}</strong>
      <span>{partial ? d.costPartialNote : reason ? d.costMissingNote : d.costUnknownNote}</span>
      {share && <span className="cost-share">{d.costShare(share)}</span>}
      {reason && (
        <>
          <strong>{d.costModels}</strong>
          {missing.length === 0 && <span>{d.costNoModels}</span>}
          {missing.length > 0 && (
            <ul>
              {missing.map(({ agentId, modelName }) => (
                <li key={JSON.stringify([agentId, modelName])}>
                  <bdi>{agentId}</bdi> · <bdi>{modelName}</bdi>
                </li>
              ))}
            </ul>
          )}
        </>
      )}
    </CostInfo>
  );
}

interface CostInfoProps {
  name: string;
  text: string;
  title: string;
  children: React.ReactNode;
}

/** Focus and hover preview the same content. Native button activation pins
 * it, so the pointer can leave and keyboard users can Tab into the list. */
function CostInfo({ name, text, title, children }: CostInfoProps) {
  const id = useId();
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const [mode, setMode] = useState<"hover" | "focus" | "pinned" | null>(null);
  const open = mode !== null;

  useLayoutEffect(() => {
    const anchor = button.current;
    const popup = panel.current;
    if (!open || !anchor || !popup) return;
    const place = () => {
      const rect = anchor.getBoundingClientRect();
      const width = document.documentElement.clientWidth;
      const height = window.innerHeight;
      const below = height - rect.bottom;
      const above = rect.top;
      const flip = below < popup.offsetHeight + 8 && above > below;
      popup.style.left = `${Math.max(8, Math.min(rect.left, width - popup.offsetWidth - 8))}px`;
      popup.style.top = `${flip ? rect.top - popup.offsetHeight : rect.bottom}px`;
    };
    const dismissOutside = (event: PointerEvent) => {
      if (!anchor.parentElement?.contains(event.target as Node)) setMode(null);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      if (popup.contains(document.activeElement)) anchor.focus({ preventScroll: true });
      setMode(null);
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    document.addEventListener("pointerdown", dismissOutside);
    document.addEventListener("keydown", escape);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
      document.removeEventListener("pointerdown", dismissOutside);
      document.removeEventListener("keydown", escape);
    };
  }, [open, children]);

  return (
    <div
      className="cost-info"
      onMouseEnter={() => setMode(current => current ?? "hover")}
      onMouseLeave={() => setMode(current => current === "hover" ? null : current)}
      onBlur={event => {
        if (!event.currentTarget.contains(event.relatedTarget)) setMode(null);
      }}
    >
      <button
        type="button"
        className="cost-trigger"
        ref={button}
        aria-label={name}
        aria-controls={open ? id : undefined}
        aria-expanded={open}
        onFocus={() => setMode(current => current === "pinned" ? current : "focus")}
        onClick={() => setMode(current => current === "pinned" ? null : "pinned")}
      >
        {text} <span aria-hidden="true">ⓘ</span>
      </button>
      {open && (
        <div className="cost-popup" ref={panel} id={id} role="region" aria-label={title} tabIndex={0}>
          {children}
        </div>
      )}
    </div>
  );
}
