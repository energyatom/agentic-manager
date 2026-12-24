// Story 5.3 (mockups/key-states-keyboard.html §1 "Config changed on disk";
// EXPERIENCE.md State Patterns; AD-16): the banner above the content when a
// config file changed outside the app, or a file on disk does not load. It
// names the files in words, offers Reload (the one UI-class reload call) and
// Show diff, and never reloads by itself. An edit the person made that the
// change put in conflict is kept and shown beside the diff, so no text is
// lost. The diff is text from the project's files, so it is drawn in the
// untrusted well and only as text.
import { useCallback, useId, useRef, useState } from "react";
import type { OutsideDto } from "../api/generated/OutsideDto";
import { SentenceList } from "../confirm/SentenceList";
import type { Conflict } from "../sheet/edits";
import { DialogPortal } from "./DialogRoot";
import "../confirm/confirm.css";
import "../sheet/sheet.css";

export interface ConfigBannerProps {
  outside: OutsideDto | null;
  conflicts: Conflict[];
  /** A Reload is on its way. */
  busy: boolean;
  /** Why the last Reload did not take the change in, in the server's words. */
  refusal: string | null;
  onReload(): void;
}

/** "seats/a.md changed outside the app." / "3 files changed outside the app: …". */
export function changedWords(files: string[]): string {
  if (files.length === 1) return `${files[0]} changed outside the app.`;
  return `${files.length} files changed outside the app: ${files.join(", ")}.`;
}

function DiffDialog({
  outside,
  conflicts,
  onClose,
}: {
  outside: OutsideDto;
  conflicts: Conflict[];
  onClose(): void;
}) {
  const titleId = `diff-${useId().replace(/[^A-Za-z0-9]/g, "")}-title`;
  const opener = useRef<Element | null>(null);
  const attach = useCallback((d: HTMLDialogElement | null) => {
    if (d === null || d.open) return;
    opener.current = document.activeElement;
    if (typeof d.showModal === "function") d.showModal();
    else d.setAttribute("open", "");
    d.querySelector<HTMLButtonElement>("[data-close]")?.focus();
  }, []);
  const close = () => {
    const back = opener.current;
    onClose();
    if (back instanceof HTMLElement) back.focus();
  };
  return (
    <DialogPortal>
      <dialog
        ref={attach}
        className="widening-dialog diff-dialog"
        aria-labelledby={titleId}
        onCancel={(event) => {
          event.preventDefault();
          close();
        }}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            close();
          }
        }}
      >
        <h2 id={titleId} className="widening-title">
          What changed outside the app
        </h2>
        {outside.diff !== null ? (
          <SentenceList
            sentences={[outside.diff]}
            label="Diff"
            ordered={false}
            listClass="hold-list"
            itemClass="hold-item"
          />
        ) : (
          <p className="widening-words">No line-by-line diff is available for these files.</p>
        )}
        {conflicts.map((c) => (
          <div key={`${c.file}:${c.label}`} className="conflict">
            <p className="conflict-title">{`Your unsaved edit to ${c.label} in ${c.file}`}</p>
            <pre className="conflict-text">{c.value}</pre>
            <p className="conflict-note">It is kept here, and nothing was written. Reload keeps it in its field; leaving the field then replaces the file's text, and the field says so first.</p>
          </div>
        ))}
        <div className="widening-actions">
          <button type="button" className="button-primary" data-close onClick={close}>
            Close
          </button>
        </div>
      </dialog>
    </DialogPortal>
  );
}

export function ConfigBanner({ outside, conflicts, busy, refusal, onReload }: ConfigBannerProps) {
  const [showing, setShowing] = useState(false);
  if (outside === null || outside.state === "clean") return null;
  if (outside.state === "invalid") {
    return (
      <section className="config-banner config-banner-invalid" aria-label="Config changed on disk">
        <p className="config-banner-text">
          A config file on disk does not load, so the app keeps what it had until it is fixed.
        </p>
        <ul className="config-problems" role="alert">
          {outside.problems.map((p, i) => (
            <li key={`${p.file}:${p.line}:${i}`}>
              <code className="config-problem-at">{`${p.file}:${p.line}`}</code>
              <span className="config-problem-message">{` ${p.message}`}</span>
              <span className="config-problem-fix">{` ${p.fix}`}</span>
            </li>
          ))}
        </ul>
        {conflicts.map((c) => (
          <div key={`${c.file}:${c.label}`} className="conflict">
            <p className="config-banner-conflict">
              {`An edit of yours was not saved because of this: ${c.label} in ${c.file}. Its text is kept here, and nothing was written.`}
            </p>
            <pre className="conflict-text">{c.value}</pre>
          </div>
        ))}
      </section>
    );
  }
  return (
    <section className="config-banner" aria-label="Config changed on disk">
      <p className="config-banner-text">{changedWords(outside.files)}</p>
      <div className="config-banner-actions">
        <button type="button" className="button-secondary" disabled={busy} onClick={onReload}>
          Reload
        </button>
        <button type="button" className="button-secondary" aria-haspopup="dialog" onClick={() => setShowing(true)}>
          Show diff
        </button>
      </div>
      {conflicts.length > 0 && (
        <p className="config-banner-conflict">
          {conflicts.length === 1
            ? "An edit of yours was not saved because of this. Show diff keeps its text."
            : `${conflicts.length} edits of yours were not saved because of this. Show diff keeps their text.`}
        </p>
      )}
      {refusal !== null && (
        <p className="widening-refusal" role="alert">
          {refusal}
        </p>
      )}
      {showing && <DiffDialog outside={outside} conflicts={conflicts} onClose={() => setShowing(false)} />}
    </section>
  );
}
