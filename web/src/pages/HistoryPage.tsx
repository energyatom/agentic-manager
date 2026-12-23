// Story 5.3 (mockups/key-models-doctor-history.html History; EXPERIENCE.md
// History entry): Settings › History lists every config change, newest first:
// who made it ("You" for the owner), when, the file, what kind of change it
// was and its diff. The latest entry of a file offers Undo; an older one
// offers Restore, which writes its bytes back as a new entry, so nothing in
// History is ever rewritten. The diff is text from the project's files, so it
// is drawn in the untrusted well and only as text.
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { Answer, Api } from "../api/client";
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
  | { kind: "ready"; entries: HistoryEntryDto[] };

const KIND_WORDS: Record<string, string> = {
  edit: "Edited",
  undo: "Undid",
  restore: "Restored",
  outside_edit: "Changed outside the app",
  migration: "Migrated",
  create: "Created",
  removal: "Removed",
};

function whenOf(at: string): string {
  const date = new Date(at);
  return Number.isNaN(date.getTime()) ? at : date.toLocaleString();
}

function words(error: { message: string; fix?: string | null }): string {
  return error.fix ? `${error.message} ${error.fix}` : error.message;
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
      setLoad(answer.ok ? { kind: "ready", entries: answer.data.entries } : { kind: "failed", message: words(answer.error) });
    });
    return () => {
      live = false;
    };
  }, [api, snap.revision]);

  const act = async (path: string, body: unknown, verb: string): Promise<void> => {
    if (busy.current) return;
    busy.current = true;
    setRefusal(null);
    setNote(null);
    const answer: Answer<UndoneDto> = await api.post<UndoneDto>(path, body);
    busy.current = false;
    if (!answer.ok) {
      setRefusal(words(answer.error));
      return;
    }
    setNote(`${verb} ${answer.data.label}.`);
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
      {load.kind === "ready" && load.entries.length === 0 && (
        <p className="sheet-note">No config changes yet. An edit you make in a seat's sheet shows up here.</p>
      )}
      {load.kind === "ready" && load.entries.length > 0 && (
        <ol className="history-list" aria-label="History">
          {load.entries.map((entry) => (
            <li key={entry.id} className="history-item">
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
          ))}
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
