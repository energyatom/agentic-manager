// Story 5.3 (mockups/key-seat-sheet.html §1; EXPERIENCE.md Seat sheet,
// Saving, Undo toast): the seat's side sheet. It opens over the org chart
// (the chart stays where it is), shows the seat as its file declares it and
// saves a field on blur or Return through `POST /api/v1/config/edit`,
// carrying the hash of the file it was read at. A file changed outside the
// app since is a conflict: the typed text stays in its field and is kept for
// Show diff, and nothing is overwritten. Esc saves a field being edited and
// closes the sheet. Instructions are the seat's own text, so they are drawn
// as plain text in the field and never as markup.
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { Api } from "../api/client";
import type { ConfigEditBody } from "../api/generated/ConfigEditBody";
import type { EditedDto } from "../api/generated/EditedDto";
import type { SeatSheetDto } from "../api/generated/SeatSheetDto";
import { DialogPortal } from "../app/DialogRoot";
import { type EditsStore, fieldLabel } from "./edits";
import "./sheet.css";

type Field = "instructions" | "goal" | "backstory" | "description" | "name";

type Load =
  | { kind: "loading" }
  | { kind: "failed"; message: string }
  | { kind: "ready"; sheet: SeatSheetDto };

const FIELDS: Field[] = ["instructions", "goal", "backstory", "description", "name"];

function valuesOf(sheet: SeatSheetDto): Record<Field, string> {
  return {
    instructions: sheet.instructions,
    goal: sheet.goal ?? "",
    backstory: sheet.backstory ?? "",
    description: sheet.description ?? "",
    name: sheet.name,
  };
}

function policyWords(cleanup: string): string {
  switch (cleanup) {
    case "delete":
      return "Files are deleted after a load.";
    case "keep":
      return "Files are left where they are after a load.";
    default:
      return "Files are moved to the archive after a load.";
  }
}

function waitingWords(count: number): string {
  return count === 1 ? "1 file waiting" : `${count} files waiting`;
}

export interface SeatSheetProps {
  api: Api;
  seatId: string;
  edits: EditsStore;
  onClose(): void;
}

export function SeatSheet({ api, seatId, edits, onClose }: SeatSheetProps) {
  const snap = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  const [drafts, setDrafts] = useState<Record<Field, string>>({
    instructions: "",
    goal: "",
    backstory: "",
    description: "",
    name: "",
  });
  const [waiting, setWaiting] = useState<Record<string, number | null>>({});
  const [more, setMore] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const sha = useRef("");
  const file = useRef("");
  const saved = useRef<Record<Field, string>>({ ...drafts });
  const draftsNow = useRef(drafts);
  draftsNow.current = drafts;
  // A save in flight per field, so a close right after a blur waits for it.
  const inflight = useRef<Partial<Record<Field, Promise<boolean>>>>({});
  // The portal mounts after the first render, so focus is taken when the
  // element appears (a stable callback: it runs once, never on a re-render).
  const attach = useCallback((el: HTMLElement | null) => {
    el?.focus();
  }, []);

  // Reads the seat when it opens and whenever the config was changed by an
  // undo, a redo or a Reload (the revision moves).
  useEffect(() => {
    let live = true;
    void api.get<SeatSheetDto>(`/api/v1/seats/${encodeURIComponent(seatId)}`).then((answer) => {
      if (!live) return;
      if (!answer.ok) {
        const { message, fix } = answer.error;
        setLoad({ kind: "failed", message: fix ? `${message} ${fix}` : message });
        return;
      }
      const sheet = answer.data;
      sha.current = sheet.sha256;
      file.current = sheet.file;
      // A field with an unsaved draft keeps it (a Reload never throws away
      // what was typed); it saves on the new hash when it is left.
      const fresh = valuesOf(sheet);
      const oldSaved = saved.current;
      const kept = draftsNow.current;
      saved.current = fresh;
      setDrafts(
        Object.fromEntries(FIELDS.map((f) => [f, kept[f] !== oldSaved[f] ? kept[f] : fresh[f]])) as Record<Field, string>,
      );
      setError(null);
      setLoad({ kind: "ready", sheet });
      for (const source of sheet.dropSources) {
        void api
          .get<{ filesWaiting: number }>(`/api/v1/sources/${encodeURIComponent(source.id)}/status`)
          .then((status) => {
            if (live) setWaiting((w) => ({ ...w, [source.id]: status.ok ? status.data.filesWaiting : null }));
          });
      }
    });
    return () => {
      live = false;
    };
  }, [api, seatId, snap.revision]);

  // True when the field is saved (or was never changed), false when refused.
  const commit = (field: Field, value: string): Promise<boolean> => {
    if (value === saved.current[field]) return inflight.current[field] ?? Promise.resolve(true);
    const run = send(field, value);
    inflight.current[field] = run;
    void run.then(() => {
      if (inflight.current[field] === run) delete inflight.current[field];
    });
    return run;
  };

  const send = async (field: Field, value: string): Promise<boolean> => {
    const body: ConfigEditBody = { seat: seatId, field, value, beforeSha256: sha.current };
    const previous = saved.current[field];
    saved.current[field] = value;
    const answer = await api.post<EditedDto>("/api/v1/config/edit", body);
    if (answer.ok) {
      sha.current = answer.data.sha256;
      setError(null);
      // What the seat also receives follows its goal and backstory.
      if (field === "goal" || field === "backstory") {
        setLoad((now) => {
          if (now.kind !== "ready") return now;
          const next = { ...now.sheet, [field]: value === "" ? null : value };
          const received = [
            next.goal ? { kind: "goal", label: "Goal", text: next.goal } : null,
            next.backstory ? { kind: "backstory", label: "Backstory", text: next.backstory } : null,
          ].filter((r) => r !== null);
          return { kind: "ready", sheet: { ...next, alsoReceives: received } };
        });
      }
      edits.saved(fieldLabel(field));
      return true;
    }
    saved.current[field] = previous;
    if (answer.error.code === "config-changed") {
      edits.keepConflict({ file: file.current, label: fieldLabel(field), value });
    }
    const { message, fix } = answer.error;
    setError(fix ? `${message} ${fix}` : message);
    return false;
  };

  // Closes after every unsaved field is saved; a refused save keeps the
  // sheet open with its words, so no edit is lost without a message.
  const close = (typed?: { field: Field; value: string }) => {
    const values = { ...draftsNow.current };
    if (typed !== undefined) values[typed.field] = typed.value;
    const saves = FIELDS.filter((f) => values[f] !== saved.current[f] || inflight.current[f] !== undefined).map((f) =>
      commit(f, values[f]),
    );
    if (saves.length === 0) {
      onClose();
      return;
    }
    void Promise.all(saves).then((results) => {
      if (results.every(Boolean)) onClose();
    });
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.key !== "Escape") return;
    event.stopPropagation();
    const target = event.target as HTMLElement;
    const field = target.getAttribute("data-field") as Field | null;
    close(
      field !== null && FIELDS.includes(field)
        ? { field, value: (target as HTMLInputElement | HTMLTextAreaElement).value }
        : undefined,
    );
  };

  const fieldKeys = (field: Field, multiline: boolean) => (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.key !== "Enter" || event.shiftKey) return;
    const value = (event.target as HTMLInputElement | HTMLTextAreaElement).value;
    if (multiline) {
      if (!(event.metaKey || event.ctrlKey)) return;
    }
    event.preventDefault();
    void commit(field, value);
  };

  const sheet = load.kind === "ready" ? load.sheet : null;
  const label = sheet !== null ? `${sheet.name} seat sheet` : load.kind === "failed" ? `${seatId} seat sheet` : "Seat sheet";

  const textInput = (field: Field, title: string) => (
    <label className="sheet-field">
      <span className="sheet-field-label">{title}</span>
      <input
        className="sheet-input"
        type="text"
        data-field={field}
        value={drafts[field]}
        onChange={(event) => {
          const value = event.target.value;
          setDrafts((d) => ({ ...d, [field]: value }));
        }}
        onBlur={(event) => void commit(field, event.target.value)}
        onKeyDown={fieldKeys(field, false)}
      />
    </label>
  );

  const area = (field: Field, title: string, rows: number) => (
    <label className="sheet-field">
      <span className="sheet-field-label">{title}</span>
      <textarea
        className="sheet-input"
        rows={rows}
        data-field={field}
        value={drafts[field]}
        onChange={(event) => {
          const value = event.target.value;
          setDrafts((d) => ({ ...d, [field]: value }));
        }}
        onBlur={(event) => void commit(field, event.target.value)}
        onKeyDown={fieldKeys(field, true)}
      />
    </label>
  );

  return (
    <DialogPortal>
      <aside
        ref={attach}
        className="seat-sheet"
        role="dialog"
        aria-modal="false"
        aria-label={label}
        tabIndex={-1}
        onKeyDown={onKeyDown}
      >
        <header className="sheet-head">
          <div>
            <h2 className="sheet-title">{sheet?.name ?? seatId}</h2>
            {sheet !== null && (
              <p className="sheet-meta">
                {`${sheet.role} · ${sheet.teamName}${sheet.reportsTo ? ` · reports to ${sheet.reportsTo}` : ""}`}
              </p>
            )}
          </div>
          <button type="button" className="button-secondary" aria-label="Close" onClick={() => close()}>
            Close
          </button>
        </header>
        {load.kind === "loading" && <p className="sheet-note">Reading the seat…</p>}
        {load.kind === "failed" && (
          <p className="sheet-error" role="alert">
            {load.message}
          </p>
        )}
        {sheet !== null && (
          <div className="sheet-body">
            <section className="sheet-section" aria-label="Instructions section">
              <h3 className="sheet-heading">Instructions</h3>
              <textarea
                className="sheet-input sheet-instructions"
                aria-label="Instructions"
                rows={10}
                data-field="instructions"
                value={drafts.instructions}
                onChange={(event) => {
                  const value = event.target.value;
                  setDrafts((d) => ({ ...d, instructions: value }));
                }}
                onBlur={(event) => void commit("instructions", event.target.value)}
                onKeyDown={fieldKeys("instructions", true)}
              />
              <p className="sheet-hint">Saves when you leave the field. Cmd+Return saves now.</p>
            </section>
            {sheet.alsoReceives.length > 0 && (
              <section className="sheet-section">
                <h3 className="sheet-heading">Also receives</h3>
                <ul className="sheet-received" aria-label="Also receives">
                  {sheet.alsoReceives.map((item) => (
                    <li key={item.kind}>
                      <span className="sheet-received-label">{item.label}</span>
                      <span className="sheet-received-text">{item.text}</span>
                    </li>
                  ))}
                </ul>
              </section>
            )}
            <section className="sheet-section">
              <h3 className="sheet-heading">Drop folder</h3>
              {sheet.dropSources.length === 0 ? (
                <p className="sheet-note">{`${sheet.name} has no drop folder.`}</p>
              ) : (
                <ul className="sheet-drops">
                  {sheet.dropSources.map((source) => (
                    <li key={source.id}>
                      <span className="sheet-drop-name">{source.name}</span>
                      <span className="sheet-drop-count">
                        {waiting[source.id] === undefined
                          ? "Reading…"
                          : waiting[source.id] === null
                            ? "Files waiting: not readable"
                            : waitingWords(waiting[source.id] as number)}
                      </span>
                      <span className="sheet-drop-policy">{policyWords(source.cleanup)}</span>
                    </li>
                  ))}
                </ul>
              )}
            </section>
            <section className="sheet-section">
              <h3 className="sheet-heading">Memory notes</h3>
              <p className="sheet-note">No memory notes yet. A seat's notes will show here once seats keep them.</p>
            </section>
            <section className="sheet-section">
              <button
                type="button"
                className="sheet-more"
                aria-expanded={more}
                onClick={() => setMore(!more)}
              >
                More
              </button>
              {more && (
                <div className="sheet-more-fields">
                  {textInput("name", "Name")}
                  {textInput("description", "Description")}
                  {textInput("goal", "Goal")}
                  {area("backstory", "Backstory", 4)}
                </div>
              )}
            </section>
            {error !== null && (
              <p className="sheet-error" role="alert">
                {error}
              </p>
            )}
          </div>
        )}
      </aside>
    </DialogPortal>
  );
}
