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
//
// Security review round 1: each sentence keeps the API's untrusted flag and
// an untrusted one is drawn in the untrusted well (`SentenceList`, M1); call
// 1's words are shown before the buttons, and a Reload that sets a Source to
// `cleanup: delete` asks for each Source id typed by the person, exactly,
// before the widening button works (story 4.18c, M2); a list that changed
// since the page loaded is said to have changed (L2).
import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";
import { DialogPortal } from "../app/DialogRoot";
import { confirmLabel, dialogTitle, type Refusal } from "./confirm";
import { SentenceList } from "./SentenceList";
import "./confirm.css";

export interface WideningDialogProps {
  open: boolean;
  /** Each widening's effect sentence, as the API gave it (text and flag). */
  sentences: UntrustedTextDto[];
  /** Call 1's own words (the server's, shown as text). */
  words: string;
  /** The Source ids to type before confirming (none when nothing deletes). */
  sourceIdsToType: string[];
  /** How many changes the page listed when it was opened. */
  pageCount: number;
  /** A confirm is on its way: the widening button waits. */
  busy: boolean;
  /** Why the last confirm did not go through, in the server's words. */
  refusal: Refusal | null;
  /** Story 5.9: the widening button's words, naming the effect; else the shell's own. */
  confirmWords?: string;
  /** Story 5.9: the lead over a list whose changes do not all widen; else the shell's own. */
  listLead?: string;
  /** Story 5.10: the same over a single change. */
  oneLead?: string;
  /** Story 5.11: what the untrusted well is headed, when it does not quote the project's own files. */
  flag?: string | undefined;
  onKeep(): void;
  /** Confirms, with the Source ids as the person typed them. */
  onConfirm(typedSourceIds: string[]): void;
}

export function WideningDialog({
  open,
  sentences,
  words,
  sourceIdsToType,
  pageCount,
  busy,
  refusal,
  confirmWords,
  listLead = "Each one widens what the project's seats can touch. They apply together, or not at all.",
  oneLead = "This widens what the project's seats can touch.",
  flag,
  onKeep,
  onConfirm,
}: WideningDialogProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  const yes = useRef<HTMLButtonElement>(null);
  const opener = useRef<Element | null>(null);
  // React's ids hold characters some id lookups do not take; keep letters.
  const base = `widening-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const titleId = `${base}-title`;
  const leadId = `${base}-lead`;
  const count = sentences.length;
  // What the person typed for each Source id; never filled in for them.
  const [typed, setTyped] = useState<string[]>(() => sourceIdsToType.map(() => ""));
  const allTyped = sourceIdsToType.every((id, i) => typed[i] === id);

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
          {count === 0 ? "Nothing is written until you confirm it." : count === 1 ? oneLead : listLead}
        </p>
        {count !== pageCount && (
          <p className="widening-changed">
            The list changed since this page loaded: it now holds {count === 1 ? "1 change" : `${count} changes`}. Read
            them again before you confirm.
          </p>
        )}
        <SentenceList
          sentences={sentences}
          label="Changes"
          ordered
          listClass="widening-list"
          itemClass="widening-item"
          flag={flag}
        />
        {words !== "" && <p className="widening-words">{words}</p>}
        {sourceIdsToType.length > 0 && (
          <div className="widening-typed">
            <p className="widening-warning">
              Deleting dropped files cannot be undone. Type the id of each Source that will delete them to confirm.
            </p>
            {sourceIdsToType.map((id, i) => (
              <div key={id} className="widening-type">
                <label htmlFor={`${base}-type-${i}`}>
                  Type <code>{id}</code> to confirm
                </label>
                <input
                  id={`${base}-type-${i}`}
                  className="field"
                  type="text"
                  value={typed[i] ?? ""}
                  autoComplete="off"
                  autoCapitalize="off"
                  autoCorrect="off"
                  spellCheck={false}
                  onChange={(event) => {
                    const value = event.target.value;
                    setTyped((now) => now.map((t, j) => (j === i ? value : t)));
                  }}
                />
              </div>
            ))}
          </div>
        )}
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
            disabled={busy || !allTyped}
            onClick={() => {
              if (!busy && allTyped) onConfirm([...typed]);
            }}
          >
            {confirmWords ?? confirmLabel(count)}
          </button>
        </div>
        <p className="widening-foot">
          {count <= 1
            ? "Return keeps current access."
            : `Return keeps current access. One confirmation covers the ${count} listed changes.`}
        </p>
      </dialog>
    </DialogPortal>
  );
}
