// Story 5.3 (mockups/key-seat-sheet.html §1; EXPERIENCE.md Seat sheet,
// Saving, Undo toast): the seat's side sheet. It opens over the org chart
// (the chart stays where it is), shows the seat as its file declares it and
// saves a field on blur or Return through `POST /api/v1/config/edit`,
// carrying the hash of the file it was read at. A file changed outside the
// app since is a conflict: the typed text stays in its field and is kept for
// Show diff, and nothing is overwritten. Esc saves a field being edited and
// closes the sheet. Instructions are the seat's own text, so they are drawn
// as plain text in the field and never as markup.
// Story 5.17 (key-seat-sheet.html §1; DESIGN "Agent card"): the sheet is the
// Agent card. Under the header a jump row of five groups (Option and 1 to 5);
// Identity first, then Brain with the instructions, then the sections of
// AccessSection.
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import type { Answer, Api } from "../api/client";
import type { ConfigEditBody } from "../api/generated/ConfigEditBody";
import type { EditedDto } from "../api/generated/EditedDto";
import type { SeatSheetDto } from "../api/generated/SeatSheetDto";
import { DialogPortal } from "../app/DialogRoot";
import { AccessSection } from "./AccessSection";
import { type EditsStore, fieldLabel, inTextField } from "./edits";
import { type DropCounts, InboxOnly } from "./KnowledgeSection";
import { type BrainProps, type Change, ModelSection } from "./ModelSection";
import { heldApi } from "./press";
import { type Group, GROUPS, JumpRow, jumpTo, Section } from "./Section";
import "./sheet.css";

type Field = "instructions" | "goal" | "backstory" | "description" | "name" | "role" | "tint";

const TINTS = ["Slate", "Steel", "Sage", "Stone", "Plum", "Clay"];

/** A file put in a drop folder is counted once it has stood still for 2 s. */
const SETTLE_MS = 2_500;
type Load =
  | { kind: "loading" }
  | { kind: "failed"; message: string }
  | { kind: "ready"; sheet: SeatSheetDto };

const FIELDS: Field[] = ["instructions", "goal", "backstory", "description", "name", "role", "tint"];

function valuesOf(sheet: SeatSheetDto): Record<Field, string> {
  return {
    instructions: sheet.instructions,
    goal: sheet.goal ?? "",
    backstory: sheet.backstory ?? "",
    description: sheet.description ?? "",
    name: sheet.name,
    role: sheet.role,
    tint: sheet.tint ?? "",
  };
}

export interface SeatSheetProps {
  api: Api;
  seatId: string;
  edits: EditsStore;
  onClose(): void;
  /** Story 5.4: what the Brain section needs of the app; none, no section. */
  brain?: BrainProps;
}

export function SeatSheet({ api: given, seatId, edits, onClose, brain }: SeatSheetProps) {
  // An answer that adds or removes a line waits for a pressed button (5.29).
  const api = useMemo(() => heldApi(given), [given]);
  const snap = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
  const [load, setLoad] = useState<Load>({ kind: "loading" });
  const [drafts, setDrafts] = useState<Record<Field, string>>({
    instructions: "",
    goal: "",
    backstory: "",
    description: "",
    name: "",
    role: "",
    tint: "",
  });
  const [waiting, setWaiting] = useState<DropCounts>({});
  const [more, setMore] = useState(false);
  /** The group of the section that has, or last had, the focus. */
  const [at, setAt] = useState<Group | null>(null);
  const root = useRef<HTMLElement | null>(null);
  // The refusal of each field, kept until that field is saved, discarded or
  // takes the file's text: a later save of another field hides none of them.
  const [errors, setErrors] = useState<Partial<Record<Field, string>>>({});
  const sha = useRef("");
  const file = useRef("");
  const saved = useRef<Record<Field, string>>({ ...drafts });
  const draftsNow = useRef(drafts);
  draftsNow.current = drafts;
  // Every save (a blur, Return or Close) waits its turn in one queue and reads
  // the hash when it starts, so two saves never meet a false conflict.
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  const pending = useRef<Partial<Record<Field, { value: string; run: Promise<boolean> }>>>({});
  // A field whose kept draft differs from the file's (new) text after a
  // Reload: the notice shows, and leaving the field replaces the file's text.
  const [differs, setDiffers] = useState<Partial<Record<Field, string>>>({});
  // The portal mounts after the first render, so focus is taken when the
  // element appears (a stable callback: it runs once, never on a re-render).
  const attach = useCallback((el: HTMLElement | null) => {
    root.current = el;
    el?.focus();
  }, []);

  const countDrop = useCallback(
    async (source: string) => {
      const status = await api.get<{ filesWaiting: number }>(`/api/v1/sources/${encodeURIComponent(source)}/status`);
      setWaiting((w) => ({ ...w, [source]: status.ok ? status.data.filesWaiting : null }));
    },
    [api],
  );
  const settling = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(settling.current), []);
  const onDropped = (source: string) => {
    clearTimeout(settling.current);
    settling.current = setTimeout(() => void countDrop(source), SETTLE_MS);
  };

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
      const dirty = FIELDS.filter((f) => kept[f] !== oldSaved[f]);
      // The next drafts are set beside `saved` (not only on the next render),
      // so an unmount or Close in between never sees every field as dirty.
      const next = Object.fromEntries(
        FIELDS.map((f) => [f, dirty.includes(f) ? kept[f] : fresh[f]]),
      ) as Record<Field, string>;
      draftsNow.current = next;
      setDrafts(next);
      setDiffers(
        Object.fromEntries(dirty.filter((f) => kept[f] !== fresh[f]).map((f) => [f, fresh[f]])) as Partial<
          Record<Field, string>
        >,
      );
      setErrors({});
      setLoad({ kind: "ready", sheet });
      for (const source of sheet.dropSources) void countDrop(source.id);
    });
    return () => {
      live = false;
    };
  }, [api, seatId, snap.revision, countDrop]);

  // True when the field is saved (or was never changed), false when refused.
  const commit = (field: Field, value: string): Promise<boolean> => {
    const waiting = pending.current[field];
    if (waiting !== undefined && waiting.value === value) return waiting.run;
    if (waiting === undefined && value === saved.current[field]) return Promise.resolve(true);
    const run = queue.current.then(() => send(field, value));
    queue.current = run.catch(() => false);
    const entry = { value, run };
    pending.current[field] = entry;
    void run.then(
      () => {
        if (pending.current[field] === entry) delete pending.current[field];
      },
      () => {
        if (pending.current[field] === entry) delete pending.current[field];
      },
    );
    return run;
  };

  // Story 5.4: a pick of a model waits its turn in the same queue and leaves
  // the hash the next save is made on.
  const change: Change = (work) => {
    const run = queue.current.then(async () => {
      const { value, sha: next } = await work(sha.current);
      if (next !== undefined) sha.current = next;
      return value;
    });
    queue.current = run.catch(() => undefined);
    return run;
  };

  const send = async (field: Field, value: string): Promise<boolean> => {
    if (value === saved.current[field]) return true;
    const body: ConfigEditBody = { seat: seatId, field, value, beforeSha256: sha.current };
    const previous = saved.current[field];
    saved.current[field] = value;
    // An answer that cannot be read is a refusal like any other, so the queue
    // and the unmount flush always report every field.
    const answer = await api.post<EditedDto>("/api/v1/config/edit", body).catch(
      (): Answer<EditedDto> => ({
        ok: false,
        error: { code: "unreadable-answer", message: "The app's answer could not be read." } as never,
      }),
    );
    if (answer.ok) {
      sha.current = answer.data.sha256;
      setErrors(({ [field]: _refused, ...rest }) => rest);
      setDiffers(({ [field]: _gone, ...rest }) => rest);
      // What the seat also receives follows its goal and backstory.
      if (field === "goal" || field === "backstory") {
        setLoad((now) => {
          if (now.kind !== "ready") return now;
          const next = { ...now.sheet, [field]: value === "" ? null : value };
          const received = [
            next.goal ? { kind: "goal", label: "Goal", text: next.goal } : null,
            next.backstory ? { kind: "backstory", label: "Backstory", text: next.backstory } : null,
          ].filter((r) => r !== null);
          // The CEO goals and guidance notes that reach it (5.8) stay as read.
          const others = now.sheet.alsoReceives.filter((r) => r.kind !== "goal" && r.kind !== "backstory");
          return { kind: "ready", sheet: { ...next, alsoReceives: [...received, ...others] } };
        });
      }
      // The header says the name and the role.
      if (field === "name" || field === "role") {
        setLoad((now) => (now.kind === "ready" ? { kind: "ready", sheet: { ...now.sheet, [field]: value } } : now));
      }
      edits.saved(fieldLabel(field));
      return true;
    }
    saved.current[field] = previous;
    if (answer.error.code === "config-changed") {
      edits.keepConflict({ file: file.current, label: fieldLabel(field), value });
    }
    const { message, fix } = answer.error;
    refusal.current[field] = fix ? `${message} ${fix}` : message;
    setErrors((now) => ({ ...now, [field]: fix ? `${message} ${fix}` : message }));
    return false;
  };

  // The file's text replaces the draft: nothing is written.
  const useFileText = (field: Field) => {
    const text = differs[field];
    if (text === undefined) return;
    saved.current[field] = text;
    skipped.current.delete(field);
    setDrafts((d) => ({ ...d, [field]: text }));
    setDiffers(({ [field]: _gone, ...rest }) => rest);
    setErrors(({ [field]: _refused, ...rest }) => rest);
  };

  // A refused edit is dropped: each refused field goes back to what is saved.
  const discard = () => {
    const back = Object.keys(errors) as Field[];
    for (const f of back) skipped.current.delete(f);
    setDrafts((d) => ({ ...d, ...Object.fromEntries(back.map((f) => [f, saved.current[f]])) }));
    setDiffers((now) => Object.fromEntries(Object.entries(now).filter(([f]) => !back.includes(f as Field))));
    setErrors({});
  };

  // A button that keeps the field's focus on a press, so pressing it never
  // counts as leaving the field (which would save the draft first). By
  // keyboard the same holds, but only for a button that acts on THAT field:
  // "Use the file's text" of its own notice (data-keeps-draft is the field),
  // or Discard while that field has a refusal (data-keeps-draft="discard").
  // Any other field still saves. A skipped save is remembered, and the
  // button saves it if focus leaves without a press.
  const keepFocus = (event: React.MouseEvent) => event.preventDefault();
  const skipped = useRef<Set<Field>>(new Set());
  const leave = (field: Field) => (event: React.FocusEvent<HTMLInputElement | HTMLTextAreaElement>) => {
    const to = event.relatedTarget as HTMLElement | null;
    const mark = to?.getAttribute("data-keeps-draft");
    if (mark === field || (mark === "discard" && errors[field] !== undefined)) {
      skipped.current.add(field);
      return;
    }
    void commit(field, event.target.value);
  };
  // The button was left without a press: the drafts it held back are saved
  // (unless focus went straight back to that field, which saves on its own blur).
  const flushSkipped = (fields: Field[], to: HTMLElement | null) => {
    for (const f of fields) {
      if (!skipped.current.has(f)) continue;
      skipped.current.delete(f);
      if (to?.getAttribute("data-field") === f) continue;
      void commit(f, draftsNow.current[f]);
    }
  };

  // The sheet goes away (another seat, Back or Forward, another page): every
  // unsaved field is saved, and a refused one is said in the notice line.
  const refusal = useRef<Partial<Record<Field, string>>>({});
  const flushAll = useRef<() => void>(() => {});
  flushAll.current = () => {
    // A field whose save is still in flight counts too (it already reads as
    // saved). All of them are awaited, and every refusal is said in one line
    // after the last one finished, so no later success erases an earlier one.
    const runs = FIELDS.filter((f) => draftsNow.current[f] !== saved.current[f] || pending.current[f] !== undefined).map(
      (f) => commit(f, draftsNow.current[f]).then((ok) => ({ f, ok })),
    );
    if (runs.length === 0) return;
    void Promise.all(runs).then((results) => {
      const refused = results.filter((r) => !r.ok);
      if (refused.length === 0) return;
      edits.warn(
        refused
          .map((r) => `Your edit to ${fieldLabel(r.f)} was not saved: ${refusal.current[r.f] ?? "it was refused."}`)
          .join(" "),
      );
    });
  };
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      flushAll.current();
    };
  }, []);

  const note = (field: Field) =>
    differs[field] === undefined ? null : (
      <p className="sheet-differs">
        <span>The file now says something different; leaving this field replaces it.</span>
        <button
          type="button"
          className="button-secondary"
          data-keeps-draft={field}
          onMouseDown={keepFocus}
          onBlur={(event) => flushSkipped([field], event.relatedTarget as HTMLElement | null)}
          onClick={() => useFileText(field)}
        >
          Use the file's text
        </button>
      </p>
    );

  // Closes after every unsaved field is saved; a refused save keeps the
  // sheet open with its words, so no edit is lost without a message.
  const close = (typed?: { field: Field; value: string }) => {
    const values = { ...draftsNow.current };
    if (typed !== undefined) values[typed.field] = typed.value;
    const saves = FIELDS.filter((f) => values[f] !== saved.current[f] || pending.current[f] !== undefined).map((f) =>
      commit(f, values[f]),
    );
    if (saves.length === 0) {
      onClose();
      return;
    }
    void Promise.all(saves).then((results) => {
      // A sheet that has gone away (another seat opened meanwhile) never
      // closes the sheet that is open now.
      if (alive.current && results.every(Boolean)) onClose();
    });
  };

  const jump = (group: Group) => {
    if (root.current !== null) jumpTo(root.current, group);
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
    // Option changes what a number key types, so the key's place counts. In a
    // field it types: `[` and `@` are there on some keyboards.
    const digit = /^Digit([1-5])$/.exec(event.code ?? "");
    if (digit !== null && event.altKey && !event.metaKey && !event.ctrlKey && !inTextField(event.target as Element)) {
      event.preventDefault();
      const group = GROUPS[Number(digit[1]) - 1];
      if (group !== undefined) jump(group.id);
      return;
    }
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

  const textInput = (field: Field, title: string, asks?: { placeholder: string; maxLength: number }) => (
    <label className="sheet-field">
      <span className="sheet-field-label">{title}</span>
      <input
        className="sheet-input"
        type="text"
        {...asks}
        data-field={field}
        value={drafts[field]}
        onChange={(event) => {
          const value = event.target.value;
          setDrafts((d) => ({ ...d, [field]: value }));
        }}
        onBlur={leave(field)}
        onKeyDown={fieldKeys(field, false)}
      />
      {note(field)}
    </label>
  );

  const area = (field: Field, title: string, asks: { placeholder: string; maxLength: number }) => (
    <label className="sheet-field">
      <span className="sheet-field-label">{title}</span>
      <textarea
        className="sheet-input card-area"
        rows={1}
        {...asks}
        data-field={field}
        value={drafts[field]}
        onChange={(event) => {
          const value = event.target.value;
          setDrafts((d) => ({ ...d, [field]: value }));
        }}
        onBlur={leave(field)}
        onKeyDown={fieldKeys(field, true)}
      />
      {note(field)}
    </label>
  );

  const identity = (seat: SeatSheetDto) => (
    <Section name="Identity" group="identity" className="card-tight" note="Reaches every prompt after the role instructions">
      <div className="card-fields">
        <div className="card-pair">
          {textInput("name", "Name")}
          {textInput("role", "Role")}
        </div>
        {textInput("goal", "Goal", { placeholder: `What should ${seat.name} achieve?`, maxLength: 500 })}
        {area("backstory", "Backstory", {
          placeholder: `Who is ${seat.name}? Experience, judgement, voice.`,
          maxLength: 2000,
        })}
        <div className="sheet-field">
          <span className="sheet-field-label" aria-hidden="true">
            Tint
          </span>
          <div className="card-tints" role="radiogroup" aria-label="Initials on a tint">
            {TINTS.map((tint) => {
              const id = tint.toLowerCase();
              return (
                <input
                  key={id}
                  type="radio"
                  className="card-tint"
                  name={`tint-${seatId}`}
                  aria-label={tint}
                  title={tint}
                  style={{ backgroundColor: `var(--avatar-${id})` }}
                  // A seat with no tint of its own is drawn on the first.
                  checked={(drafts.tint || "slate") === id}
                  onChange={() => {
                    setDrafts((d) => ({ ...d, tint: id }));
                    void commit("tint", id);
                  }}
                />
              );
            })}
          </div>
        </div>
      </div>
    </Section>
  );

  const instructions = (received: SeatSheetDto["alsoReceives"]) => (
    <>
      <textarea
        className="sheet-input sheet-instructions card-area"
        aria-label="Instructions"
        title="Saves when you leave the field. Cmd+Return saves now."
        rows={2}
        data-field="instructions"
        value={drafts.instructions}
        onChange={(event) => {
          const value = event.target.value;
          setDrafts((d) => ({ ...d, instructions: value }));
        }}
        onBlur={leave("instructions")}
        onKeyDown={fieldKeys("instructions", true)}
      />
      {note("instructions")}
      {received.length > 0 && (
        // It scrolls, so the keyboard must reach it.
        <ul className="sheet-received card-received" aria-label="Also receives" tabIndex={0}>
          {received.map((item) => (
            <li key={`${item.kind} ${item.label}`}>
              <span className="sheet-received-label">{item.label}</span>
              <span className="sheet-received-text">{item.text}</span>
            </li>
          ))}
        </ul>
      )}
    </>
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
          <div
            className="sheet-body card-body"
            onFocus={(event) => {
              const section = (event.target as Element).closest("section");
              const group = section?.querySelector<HTMLElement>("[data-group]")?.dataset["group"];
              if (group !== undefined) setAt(group as Group);
            }}
          >
            <JumpRow at={at} onJump={jump} />
            {identity(sheet)}
            {brain === undefined ? (
              <>
                <Section name="Brain" group="brain">
                  {instructions(sheet.alsoReceives)}
                </Section>
                <InboxOnly name={sheet.name} drops={sheet.dropSources} counts={waiting} />
              </>
            ) : (
              <>
                <ModelSection api={api} seatId={seatId} edits={edits} change={change} {...brain}>
                  {instructions(sheet.alsoReceives)}
                </ModelSection>
                <AccessSection
                  api={api}
                  seatId={seatId}
                  edits={edits}
                  change={change}
                  waiter={brain.waiter}
                  name={sheet.name}
                  drops={sheet.dropSources}
                  counts={waiting}
                  onDropped={onDropped}
                  onChooseModel={() => root.current?.querySelector<HTMLElement>(".brain-models button")?.focus()}
                />
              </>
            )}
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
                  {textInput("description", "Description")}
                </div>
              )}
            </section>
            {Object.keys(errors).length > 0 && (
              <div className="sheet-error sheet-error-row" role="alert">
                <span>{Object.values(errors).join(" ")}</span>
                <button
                  type="button"
                  className="button-secondary"
                  data-keeps-draft="discard"
                  onMouseDown={keepFocus}
                  onBlur={(event) => flushSkipped(FIELDS, event.relatedTarget as HTMLElement | null)}
                  onClick={discard}
                >
                  Discard
                </button>
              </div>
            )}
          </div>
        )}
      </aside>
    </DialogPortal>
  );
}
