// Story 5.20 (mockups/key-seat-sheet.html §1–2, §5a; EXPERIENCE "Privilege-
// widening confirmation"; DESIGN "Privilege-widening confirmation"): the
// shell's one second-step dialog. Every later widening (epics 6 to 9) reuses
// it with its own sentences and confirm call.
//
// A native <dialog> opened with showModal(): the browser makes the rest of
// the page inert and keeps focus inside (the plan's first decision: no Radix Dialog, whose
// tslib is 0BSD). Keep current access is the primary button, has focus when
// the dialog opens, and is what Return and Escape do. The widening button is
// the secondary button, named by its effect (DR-411: never the destructive
// confirm's colours). Each sentence is a text child, never markup.
import { useCallback, useEffect, useId, useLayoutEffect, useRef } from "react";
import { DialogPortal } from "../app/DialogRoot";
import { confirmLabel, dialogTitle, type Refusal } from "./confirm";
import "./confirm.css";

export interface WideningDialogProps {
  open: boolean;
  /** Each widening's effect sentence, as the API gave it (plain text). */
  sentences: string[];
  /** A confirm is on its way: the widening button waits. */
  busy: boolean;
  /** Why the last confirm did not go through, in the server's words. */
  refusal: Refusal | null;
  onKeep(): void;
  onConfirm(): void;
}

export function WideningDialog({ open, sentences, busy, refusal, onKeep, onConfirm }: WideningDialogProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const yes = useRef<HTMLButtonElement>(null);
  const opener = useRef<Element | null>(null);
  // React's ids hold characters some id lookups do not take; keep letters.
  const base = `widening-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const titleId = `${base}-title`;
  const leadId = `${base}-lead`;
  const count = sentences.length;

  const wanted = useRef(open);
  wanted.current = open;
  const sync = useCallback((d: HTMLDialogElement | null) => {
    if (!d) return;
    if (wanted.current && !d.open) {
      opener.current = document.activeElement;
      if (typeof d.showModal === "function") d.showModal();
      else d.setAttribute("open", "");
      d.querySelector<HTMLButtonElement>("[data-keep]")?.focus();
    } else if (!wanted.current && d.open) {
      d.close();
      if (opener.current instanceof HTMLElement) opener.current.focus();
    }
  }, []);
  // The portal mounts the <dialog> a render after this component's own, so
  // it opens when it attaches, and on any later change of `open`.
  const attach = useCallback(
    (d: HTMLDialogElement | null) => {
      dialog.current = d;
      sync(d);
    },
    [sync],
  );
  useLayoutEffect(() => sync(dialog.current));

  // Closing by unmounting gives focus back too.
  useEffect(
    () => () => {
      if (opener.current instanceof HTMLElement && opener.current.isConnected) opener.current.focus();
    },
    [],
  );

  return (
    <DialogPortal>
      <dialog
        ref={attach}
        className="widening-dialog"
        aria-labelledby={titleId}
        aria-describedby={leadId}
        onCancel={(event) => {
          // Escape keeps current access; the dialog closes through `open`.
          event.preventDefault();
          onKeep();
        }}
        onKeyDown={(event) => {
          // Return keeps current access, unless the widening button itself
          // has focus (then Return is that button's own press).
          if (event.key === "Enter" && event.target !== yes.current) {
            event.preventDefault();
            onKeep();
          }
        }}
      >
        <h2 id={titleId} className="widening-title">
          {dialogTitle(count)}
        </h2>
        <p id={leadId} className="widening-lead">
          {count === 1
            ? "This widens what the project's seats can touch."
            : "Each one widens what the project's seats can touch. They apply together, or not at all."}
        </p>
        <ol className="widening-list" aria-label="Changes">
          {sentences.map((sentence, i) => (
            <li key={i} className="widening-item">
              {sentence}
            </li>
          ))}
        </ol>
        {refusal !== null && (
          <p className="widening-refusal" role="alert">
            {refusal.fix === undefined ? refusal.message : `${refusal.message} ${refusal.fix}`}
          </p>
        )}
        <div className="widening-actions">
          <button type="button" className="button-primary" data-keep onClick={onKeep}>
            Keep current access
          </button>
          <button
            ref={yes}
            type="button"
            className="button-secondary widening-confirm"
            disabled={busy}
            onClick={onConfirm}
          >
            {confirmLabel(count)}
          </button>
        </div>
        <p className="widening-foot">
          {count === 1
            ? "Return keeps current access."
            : `Return keeps current access. One confirmation covers the ${count} listed changes.`}
        </p>
      </dialog>
    </DialogPortal>
  );
}
