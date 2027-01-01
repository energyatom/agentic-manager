// Story 5.11 (EXPERIENCE "Template or department import"; AD-13, AD-15, AD-38):
// a department's zip is chosen, its plan is read in sections with every outside
// text in full, and it is applied only by the person's own click and the shared
// two-step confirmation. Its bytes go to the server as they are: nothing of the
// zip is read here. All that comes from it is drawn as text in the untrusted
// well. Dismiss sends nothing.
import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { ImportAppliedDto } from "../api/generated/ImportAppliedDto";
import type { ImportReviewDto } from "../api/generated/ImportReviewDto";
import { SentenceList } from "../confirm/SentenceList";
import { UntrustedBlock } from "../confirm/UntrustedBlock";
import type { EditsStore } from "../sheet/edits";
import { errorWords, readable } from "../sheet/models";
import { Popover, Refused } from "../stop/StopEverything";
import "./imports.css";

const IMPORTS = "/api/v1/imports";
/** The largest zip the server takes. */
const LARGEST_ZIP = 32 * 1024 * 1024;
const OUTSIDE = "⚠ Written outside this project";
/** An apply pauses what it reaches before its last checks. */
const PAUSED = "Any schedule or event trigger this apply paused stays paused until you resume it.";

export interface ImportDialogProps {
  api: Api;
  edits: EditsStore;
  onClose(): void;
  /** It was applied; `source` is the zip's name, as shown. */
  onImported(applied: ImportAppliedDto, source: string): void;
  /** An apply did not end well and may have written some files: the project is to be read again. */
  onStopped(): void;
  /** Whether a click is the person's own (a test's seam). */
  trusted?(event: Event): boolean;
}

export function ImportDialog({
  api,
  edits,
  onClose,
  onImported,
  onStopped,
  trusted = (event) => event.isTrusted,
}: ImportDialogProps) {
  const [review, setReview] = useState<ImportReviewDto | null>(null);
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const input = useRef<HTMLInputElement | null>(null);
  const dismiss = useRef<HTMLButtonElement>(null);
  /** An apply is on its way: it cannot be called back, and its answer has to be seen. */
  const applying = useRef(false);

  // Also when it was read again: what changed is read before it is applied.
  useEffect(() => {
    if (review !== null) dismiss.current?.focus({ preventScroll: true });
  }, [review]);

  const attachInput = useCallback((el: HTMLInputElement | null) => {
    input.current = el;
    // Closing the file picker fires a `cancel` that bubbles: the dialog would take it for Escape.
    el?.addEventListener("cancel", (event) => event.stopPropagation());
  }, []);

  const leave = () => {
    if (!applying.current) onClose();
  };

  const read = async (zip: File) => {
    setRefusal(null);
    if (zip.size > LARGEST_ZIP) {
      setRefusal("This zip is larger than 32 MB, the most a department zip can be. Nothing was sent.");
      return;
    }
    setBusy(true);
    const answer = await readable(api.post<ImportReviewDto>(`${IMPORTS}/zip/${encodeURIComponent(zip.name)}`, zip));
    setBusy(false);
    if (answer.ok) setReview(answer.data);
    else setRefusal(errorWords(answer.error));
  };

  /** The review as the project is now, after an apply was refused in `words`. */
  const readAgain = async (id: string, words: string) => {
    const answer = await readable(api.get<ImportReviewDto>(`${IMPORTS}/${encodeURIComponent(id)}`));
    if (!answer.ok) return setRefusal(errorWords(answer.error));
    setReview(answer.data);
    setRefusal(
      answer.data.id === null
        ? // The server's words quote the import; the review shows the same errors in the well.
          `The project changed since this was shown, and the import no longer fits it. What is wrong is listed here. ${PAUSED}`
        : answer.data.shown !== review?.shown
          ? `The project or the import changed since this was shown. This is the import as it is now: read it again before you apply it. ${PAUSED}`
          : words,
    );
  };

  const apply = async (id: string, { shown, source }: ImportReviewDto) => {
    if (applying.current) return;
    applying.current = true;
    setBusy(true);
    setRefusal(null);
    await edits.command(async () => {
      const path = `${IMPORTS}/${encodeURIComponent(id)}/apply`;
      const out = await edits.run<ImportAppliedDto>(path, { shown }, undefined, OUTSIDE);
      if (out.kind === "done") onImported(out.data, source.text);
      else if (out.kind === "refused") {
        if (out.code === "import-changed" || out.code === "import-invalid") await readAgain(id, out.words);
        else setRefusal(out.words);
        // Also after these two: the first file may be on disk.
        onStopped();
      }
      return out.kind === "done";
    });
    applying.current = false;
    setBusy(false);
  };

  if (review === null) {
    return (
      <Popover title="Import a department" onClose={leave}>
        <p className="widening-lead">
          Choose a department exported as a zip. You read what it would change before anything is written.
        </p>
        <input
          ref={attachInput}
          type="file"
          hidden
          accept=".zip,application/zip"
          onChange={(event) => {
            const zip = event.target.files?.[0];
            if (zip !== undefined) void read(zip);
            // The same file can be chosen again after a refusal.
            event.target.value = "";
          }}
        />
        {busy && <p className="hold-note">Reading the zip…</p>}
        <Refused words={refusal} />
        <div className="widening-actions">
          <button type="button" className="button-secondary" onClick={leave}>
            Cancel
          </button>
          <button
            type="button"
            className="button-primary"
            data-first
            aria-disabled={busy}
            onClick={() => {
              if (!busy) input.current?.click();
            }}
          >
            Choose a zip…
          </button>
        </div>
      </Popover>
    );
  }

  const { id, source, summary, sections, instructions, files, errors } = review;
  const list = { ordered: false, listClass: "widening-list", itemClass: "widening-item", flag: OUTSIDE };
  return (
    <Popover title={`"${source.text}" ${summary}.`} onClose={leave}>
      <p className="widening-lead">
        {id === null
          ? "It cannot be imported as it is: dismiss this, put right what is listed here, then import the zip again."
          : "Nothing runs until you review the diff. Schedules and event triggers arrive paused, and you resume each one yourself."}
      </p>
      {errors.length > 0 && (
        <section className="import-section">
          <h3 className="import-heading">What is wrong</h3>
          <SentenceList {...list} sentences={errors} label="What is wrong" />
        </section>
      )}
      {sections.map(({ key, heading, lines }) => (
        <section key={key} className="import-section">
          <h3 className="import-heading">{heading}</h3>
          <SentenceList {...list} sentences={lines} label={heading} />
        </section>
      ))}
      {instructions.length > 0 && (
        <section className="import-section">
          <h3 className="import-heading">Instructions</h3>
          {instructions.map(({ file, what, text }, i) => (
            <UntrustedBlock key={i} text={text} flag={`${OUTSIDE} · ${file.text} (${what})`} />
          ))}
        </section>
      )}
      {files.length > 0 && (
        <section className="import-section">
          <h3 className="import-heading">Files</h3>
          <SentenceList
            {...list}
            sentences={files.map(({ path, change }) => ({ ...path, text: `${path.text} (${change})` }))}
            label="Files"
          />
          {files.map(
            ({ path, change, diff }, i) =>
              diff !== null && (
                <UntrustedBlock
                  key={i}
                  text={diff}
                  flag={`${OUTSIDE} · the ${change === "new" ? "new file" : "change to"} ${path.text}`}
                />
              ),
          )}
        </section>
      )}
      <div className="import-foot">
        <Refused words={refusal} />
        <div className="widening-actions">
          <button ref={dismiss} type="button" className="button-primary" aria-disabled={busy} onClick={leave}>
            Dismiss
          </button>
          {id !== null && (
            <button
              type="button"
              className="button-secondary"
              aria-haspopup="dialog"
              aria-disabled={busy}
              onClick={(event) => {
                if (trusted(event.nativeEvent)) void apply(id, review);
              }}
            >
              Apply…
            </button>
          )}
        </div>
      </div>
    </Popover>
  );
}
