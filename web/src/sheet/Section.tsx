// Story 5.17 (key-seat-sheet.html §1; EXPERIENCE "Seat sheet"): one section
// of the Agent card. Its header stays in view while the section scrolls. A
// section that holds nothing, or only what the template brought, is one line
// until it is pressed; once open it stays open while the sheet is.
import { useEffect, useRef, useState } from "react";
import "./card.css";

/** The jump row's five groups, in the order of the card. */
export const GROUPS = [
  { id: "identity", name: "Identity" },
  { id: "brain", name: "Brain" },
  { id: "powers", name: "Powers" },
  { id: "context", name: "Context" },
  { id: "limits", name: "Limits" },
] as const;

export type Group = (typeof GROUPS)[number]["id"];

/** Scrolls to the first section of `group` in `sheet` and focuses its name. */
export function jumpTo(sheet: Element, group: Group): boolean {
  const heading = sheet.querySelector<HTMLElement>(`[data-group="${group}"]`);
  if (heading === null) return false;
  heading.closest("section")?.scrollIntoView?.({ block: "start" });
  heading.focus({ preventScroll: true });
  return true;
}

export interface SectionProps extends React.HTMLAttributes<HTMLElement> {
  name: string;
  group: Group;
  /** A few words beside the name. */
  note?: string | undefined;
  /** A small control at the end of the name's line. */
  aside?: React.ReactNode;
  /** The one line it is drawn as while closed; null: never closed. */
  summary?: string | null;
  /** Something else needs it open. */
  open?: boolean;
}

export function Section(props: SectionProps) {
  const { name, group, note, aside, summary = null, open = false, className, children, ...rest } = props;
  const [opened, setOpened] = useState(summary === null);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (summary === null || open) setOpened(true);
  }, [summary, open]);
  const shut = summary !== null && !opened && !open;
  return (
    <section {...rest} className={`sheet-section${className === undefined ? "" : ` ${className}`}`} aria-label={name}>
      <div className="card-head">
        <h3 ref={heading} className="sheet-heading" tabIndex={-1} data-group={group}>
          {name}
        </h3>
        {note !== undefined && !shut && <span className="sheet-hint">{note}</span>}
        {!shut && aside}
      </div>
      {shut ? (
        <button
          type="button"
          className="card-line"
          aria-expanded={false}
          onClick={() => {
            setOpened(true);
            heading.current?.focus();
          }}
        >
          {summary}
        </button>
      ) : (
        children
      )}
    </section>
  );
}

/** The jump row under the sheet's header. */
export function JumpRow({ at, onJump }: { at: Group | null; onJump(group: Group): void }) {
  return (
    <nav className="card-jump" aria-label="Jump to">
      {GROUPS.map(({ id, name }, i) => (
        <button
          key={id}
          type="button"
          className="card-jump-to"
          aria-current={at === id || undefined}
          aria-keyshortcuts={`Alt+${i + 1}`}
          onClick={() => onJump(id)}
        >
          {name}
        </button>
      ))}
    </nav>
  );
}

/** Closes a floating panel on a press outside it, and on Escape (the sheet stays open). */
export function useFloating(onClose: () => void) {
  const panel = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const press = (event: Event) => {
      const at = event.target as Element;
      // A dialog over the sheet is part of what was asked in here.
      if (panel.current?.contains(at) || at.closest?.("dialog, [role='dialog']:not(.seat-sheet)")) return;
      close.current();
    };
    document.addEventListener("pointerdown", press);
    return () => document.removeEventListener("pointerdown", press);
  }, []);
  return {
    ref: panel,
    onKeyDown: (event: React.KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      close.current();
    },
    onBlur: (event: React.FocusEvent) => {
      const to = event.relatedTarget as Element | null;
      if (to === null || event.currentTarget.contains(to)) return;
      if (to.closest(".seat-sheet") !== null) close.current();
    },
  };
}
