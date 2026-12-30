// Story 5.3 (mockups/key-models-doctor-history.html History; EXPERIENCE.md
// History entry): Settings › History lists every config change, newest first:
// who made it ("You" for the owner), when, the file, what kind of change it
// was and its diff. The latest entry of a file offers Undo; an older one
// offers Restore, which writes its bytes back as a new entry, so nothing in
// History is ever rewritten. The diff is text from the project's files, so it
// is drawn in the untrusted well and only as text. Each run started from the
// app's own window stands among them (epic org-seats-ui story 7).
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { Api } from "../api/client";
import type { AppStartDto } from "../api/generated/AppStartDto";
import type { HistoryDto } from "../api/generated/HistoryDto";
import type { HistoryEntryDto } from "../api/generated/HistoryEntryDto";
import type { UndoneDto } from "../api/generated/UndoneDto";
import { UntrustedBlock } from "../confirm/UntrustedBlock";
import type { EditsStore } from "../sheet/edits";
import "../confirm/confirm.css";
import "../sheet/sheet.css";

type Load =
  | { kind: "loading" }
  | { kind: "failed"; message: string }
  | { kind: "ready"; lines: Line[] };

const KIND_WORDS: Record<string, string> = {
  edit: "Edited",
  undo: "Undid",
  restore: "Restored",
  outside_edit: "Changed outside the app",
  migration: "Migrated",
  create: "Created",
  removal: "Removed",
};

type Line = { at: string; entry: HistoryEntryDto; start?: undefined } | { at: string; start: AppStartDto };

/** The config changes in their own order, with each run started from the app where its time puts it. */
function linesOf({ entries, starts }: HistoryDto): Line[] {
  const lines: Line[] = entries.map((entry) => ({ at: entry.at, entry }));
  for (const start of starts) {
    const older = lines.findIndex((line) => line.at < start.at);
    lines.splice(older === -1 ? lines.length : older, 0, { at: start.at, start });
  }
  return lines;
}

function whenOf(at: string): string {
  const date = new Date(at);
  return Number.isNaN(date.getTime()) ? at : date.toLocaleString();
}

function words(error: { message: string; fix?: string | null }): string {
  return error.fix ? `${error.message} ${error.fix}` : error.message;
}

/** A run started from the app (owner, 2026-12-29): nothing to undo or restore. */
function StartItem({ start }: { start: AppStartDto }) {
  return (
    <li className="history-item">
      <div className="history-line">
        <span className="history-kind">Run started from the app</span>
        <code className="history-file">{start.workflow}</code>
        <span className="history-who">{start.who}</span>
        <time dateTime={start.at} className="history-when">
          {whenOf(start.at)}
        </time>
      </div>
    </li>
  );
}

interface EntryItemProps {
  entry: HistoryEntryDto;
  act(path: string, body: object, verb: string): Promise<void>;
}

function EntryItem({ entry, act }: EntryItemProps) {
  return (
    <li className="history-item">
      <div className="history-line">
        <span className="history-kind">{KIND_WORDS[entry.kind] ?? entry.kind}</span>
        <code className="history-file">{entry.file}</code>
        <span className="history-who">{entry.who}</span>
        <time dateTime={entry.at} className="history-when">
          {whenOf(entry.at)}
        </time>
        {entry.canUndo && (
          <button
            type="button"
            className="button-secondary"
            onClick={() => void act("/api/v1/config/undo", { entryId: entry.id }, "Undid")}
          >
            Undo
          </button>
        )}
        {entry.canRestore && (
          <button
            type="button"
            className="button-secondary"
            onClick={() => void act("/api/v1/config/restore", { entryId: entry.id }, "Restored")}
          >
            Restore
          </button>
        )}
      </div>
      {entry.diff.text !== "" && (
        <details className="history-diff">
          <summary>Show diff</summary>
          <UntrustedBlock text={entry.diff} />
        </details>
      )}
    </li>
  );
}

export function HistoryPage({ api, edits }: { api: Api; edits: EditsStore }) {
  const snap = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  const [refusal, setRefusal] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const busy = useRef(false);

  useEffect(() => {
    let live = true;
    void api.get<HistoryDto>("/api/v1/config/history").then((answer) => {
      if (!live) return;
      setLoad(answer.ok ? { kind: "ready", lines: linesOf(answer.data) } : { kind: "failed", message: words(answer.error) });
    });
    return () => {
      live = false;
    };
  }, [api, snap.revision]);

  const act = async (path: string, body: object, verb: string): Promise<void> => {
    if (busy.current) return;
    busy.current = true;
    setRefusal(null);
    setNote(null);
    // Story 5.10: an undo that gives access back waits for the confirmation.
    const out = await edits.run<UndoneDto>(path, body, "Undo it");
    busy.current = false;
    if (out.kind === "refused") setRefusal(out.words);
    if (out.kind !== "done") return;
    setNote(`${verb} ${out.data.label}.`);
    edits.bump();
  };

  return (
    <section className="history-page" aria-labelledby="settings-title">
      <h1 id="settings-title" className="page-title">
        Settings
      </h1>
      <h2 className="history-heading">History</h2>
      {load.kind === "loading" && <p className="sheet-note">Reading History…</p>}
      {load.kind === "failed" && (
        <p className="sheet-error" role="alert">
          {load.message}
        </p>
      )}
      {load.kind === "ready" && load.lines.length === 0 && (
        <p className="sheet-note">No config changes yet. An edit you make in a seat's sheet shows up here.</p>
      )}
      {load.kind === "ready" && load.lines.length > 0 && (
        <ol className="history-list" aria-label="History">
          {load.lines.map((line) =>
            line.start !== undefined ? (
              <StartItem key={line.start.runId} start={line.start} />
            ) : (
              <EntryItem key={line.entry.id} entry={line.entry} act={act} />
            ),
          )}
        </ol>
      )}
      {refusal !== null && (
        <p className="widening-refusal" role="alert">
          {refusal}
        </p>
      )}
      {note !== null && (
        <p className="hold-note" role="status">
          {note}
        </p>
      )}
    </section>
  );
}
