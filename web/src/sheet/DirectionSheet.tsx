// Story 5.8 (R7, R8; EXPERIENCE.md Human seat card, Guidance note): the
// owner's two sheets, CEO goals and guidance notes. Each lists what is in
// force, with Edit and Remove, above one form that adds an entry or changes
// the one being edited. A new entry has no field to leave, so Save (or Esc,
// which also closes) writes it through `POST /api/v1/config/goal` or
// `/config/guidance` with the hash of `company.yaml` it was read at. A
// refusal shows its words and keeps the sheet and what was typed. The texts
// are the owner's own and are drawn as plain text.
import { type ReactNode, useCallback, useEffect, useId, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { type Answer, type Api, getOrg } from "../api/client";
import type { EditedDto } from "../api/generated/EditedDto";
import type { GoalDto } from "../api/generated/GoalDto";
import type { GoalEditBody } from "../api/generated/GoalEditBody";
import type { GuidanceDto } from "../api/generated/GuidanceDto";
import type { GuidanceEditBody } from "../api/generated/GuidanceEditBody";
import type { OrgDto } from "../api/generated/OrgDto";
import { DialogPortal } from "../app/DialogRoot";
import { daysWords } from "../org/hats";
import type { EditsStore } from "./edits";
import { heldApi } from "./press";
import "./sheet.css";

export type DirectionKind = "goals" | "guidance";

/** What the form holds, each field as it is typed. `scope` is "", `team:<id>` or `seat:<id>`. */
interface Draft {
  text: string;
  scope: string;
  target: string;
  period: string;
  ends: string;
  days: string;
}

const BLANK: Draft = { text: "", scope: "", target: "", period: "", ends: "", days: "" };
const PERIODS = ["week", "month", "quarter", "year"];
const MAX_DAYS = 3650;

type Entry = GoalDto | GuidanceDto;

const isGoal = (entry: Entry): entry is GoalDto => "period" in entry;

function draftOf(entry: Entry): Draft {
  if (isGoal(entry)) {
    const { text, team, target, period, ends } = entry;
    return { ...BLANK, text, scope: team === null ? "" : `team:${team}`, target: target ?? "", period: period ?? "", ends: ends ?? "" };
  }
  const { text, team, seat, daysLeft } = entry;
  return { ...BLANK, text, scope: team === null ? `seat:${seat}` : `team:${team}`, days: daysLeft === null ? "" : String(daysLeft) };
}

/** The fields two drafts would send differently: spaces around a field and "030" for 30 days do not count. */
function changed(a: Draft, b: Draft): Array<keyof Draft> {
  const sent = (draft: Draft, key: keyof Draft) =>
    key === "days" && draft.days !== "" ? String(Number(draft.days)) : draft[key].trim();
  return (Object.keys(a) as Array<keyof Draft>).filter((key) => sent(a, key) !== sent(b, key));
}

/** Whether two drafts would be sent as the same entry. */
const same = (a: Draft, b: Draft): boolean => changed(a, b).length === 0;

/** The id `scope` names when it is of `kind`. */
function idIn(scope: string, kind: "team" | "seat"): string | null {
  return scope.startsWith(`${kind}:`) ? scope.slice(kind.length + 1) : null;
}

function scopeWords(org: OrgDto, entry: Entry): string {
  const seat = isGoal(entry) ? null : entry.seat;
  if (seat !== null) return org.seats.find((s) => s.id === seat)?.name ?? seat;
  if (entry.team === null) return "The whole company";
  return org.teams.find((t) => t.id === entry.team)?.name ?? entry.team;
}

function factsOf(org: OrgDto, entry: Entry): string {
  const facts = [scopeWords(org, entry)];
  if (isGoal(entry)) {
    if (entry.target !== null) facts.push(`target ${entry.target}`);
    if (entry.period !== null) facts.push(`this ${entry.period}`);
    if (entry.ends !== null) facts.push(`ends ${entry.ends}`);
  } else facts.push(daysWords(entry) ?? "never expires");
  return facts.join(" · ");
}

/** What stops this draft from being sent; null when nothing does. */
function missing(kind: DirectionKind, draft: Draft): string | null {
  if (draft.text.trim() === "") return kind === "goals" ? "Write the goal first." : "Write the note first.";
  if (kind === "goals") return null;
  if (draft.scope === "") return "Choose the team or seat the note is for.";
  const days = Number(draft.days);
  if (draft.days !== "" && !(Number.isInteger(days) && days >= 1 && days <= MAX_DAYS)) {
    return `Days is a whole number from 1 to ${MAX_DAYS}, or empty for a note that never expires.`;
  }
  return null;
}

const orNull = (value: string): string | null => (value.trim() === "" ? null : value.trim());

interface Form {
  /** The entry being changed; null adds one. */
  editing: string | null;
  /** What the form started from: a draft that still says it has nothing to save. */
  start: Draft;
  draft: Draft;
}

const NEW: Form = { editing: null, start: BLANK, draft: BLANK };

export interface DirectionSheetProps {
  api: Api;
  kind: DirectionKind;
  /** The owner's seat, whose own sheet this one leads to. */
  seatId: string;
  /** The org as the page has it: shown until this sheet has read it again. */
  org: OrgDto;
  edits: EditsStore;
  onClose(): void;
  onSeatSheet(): void;
}

export function DirectionSheet({ api: given, kind, seatId, org: shown, edits, onClose, onSeatSheet }: DirectionSheetProps) {
  // An answer that adds or removes a line waits for a pressed button (5.29).
  const api = useMemo(() => heldApi(given), [given]);
  const snap = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
  const [org, setOrg] = useState(shown);
  const [form, setForm] = useState<Form>(NEW);
  const [refusal, setRefusal] = useState<string | null>(null);
  /** Counts the Cancel edits: it keys the date and number fields, so a half-typed one is dropped. */
  const [fresh, setFresh] = useState(0);
  const now = useRef(form);
  const sha = useRef(shown.companySha256);
  const sheet = useRef<HTMLElement | null>(null);
  const formEl = useRef<HTMLFormElement | null>(null);
  const textEl = useRef<HTMLTextAreaElement | null>(null);
  const reading = useRef<Promise<void>>(Promise.resolve());
  /** Counts the writes, so a read that began before one never brings an older hash back. */
  const writes = useRef(0);
  /** The write that is out; there is one at a time. */
  const running = useRef<Promise<boolean> | null>(null);
  /** What the form held when the last write began. */
  const wrote = useRef<Draft>(BLANK);
  const ids = useId();

  const show = useCallback((next: Form) => {
    now.current = next;
    setForm(next);
  }, []);

  const goals = kind === "goals";
  const entriesOf = useCallback((of: OrgDto): Entry[] => (goals ? of.goals : of.guidance), [goals]);

  const alive = useRef(true);
  /** Counts the reads: only the newest is taken in. */
  const reads = useRef(0);
  const read = useCallback(() => {
    reads.current += 1;
    const mine = reads.current;
    const began = writes.current;
    reading.current = getOrg(api).then((answer) => {
      if (!alive.current || mine !== reads.current || !answer.ok || began !== writes.current) return;
      sha.current = answer.data.companySha256;
      setOrg(answer.data);
      const { editing, start, draft } = now.current;
      if (editing === null) return;
      // The entry being changed may have changed or gone: the fields typed in
      // stay and the others are the entry's own, and an entry that is gone is
      // added again if it is saved.
      const entry = entriesOf(answer.data).find((e) => e.id === editing);
      const typed = changed(draft, start);
      if (entry === undefined) return show(typed.length > 0 ? { ...NEW, draft } : NEW);
      const next = draftOf(entry);
      for (const key of typed) next[key] = draft[key];
      if (same(draft, wrote.current)) wrote.current = next;
      show({ editing, start: draftOf(entry), draft: next });
    });
  }, [api, entriesOf, show]);

  // Read when it opens and whenever the config moved (a save, an undo, a Reload).
  useEffect(read, [read, snap.revision]);

  /** A date or number that is typed but not readable: the browser gives it as empty. */
  const unreadable = (): string | null => {
    const bad = [...(formEl.current?.querySelectorAll("input") ?? [])].find((input) => input.validity?.badInput);
    if (bad === undefined) return null;
    return bad.type === "date" ? "The end date is not complete." : "Days is not a number.";
  };
  /** `unreadable` as last seen: the fields are gone by the time the sheet goes away. */
  const unread = useRef<string | null>(null);
  const look = () => {
    unread.current = unreadable();
  };
  useEffect(look);

  const send = (id: string | null, draft: Draft | null): Promise<Answer<EditedDto>> => {
    const beforeSha256 = sha.current;
    if (goals) {
      const body: GoalEditBody = {
        id,
        goal: draft && {
          text: draft.text.trim(),
          team: idIn(draft.scope, "team"),
          target: orNull(draft.target),
          period: orNull(draft.period),
          ends: orNull(draft.ends),
        },
        beforeSha256,
      };
      return api.post<EditedDto>("/api/v1/config/goal", body);
    }
    const body: GuidanceEditBody = {
      id,
      note: draft && {
        text: draft.text.trim(),
        team: idIn(draft.scope, "team"),
        seat: idIn(draft.scope, "seat"),
        expiresInDays: draft.days === "" ? null : Number(draft.days),
      },
      beforeSha256,
    };
    return api.post<EditedDto>("/api/v1/config/guidance", body);
  };

  /** Writes one entry (a null draft removes it) once the write before it is done; true when it is saved. */
  const write = (id: string | null, draft: Draft | null): Promise<boolean> => {
    wrote.current = now.current.draft;
    const work = async (): Promise<boolean> => {
      await reading.current.catch(() => undefined);
      // Story 5.36: a read that ended meanwhile may have changed the fields
      // not typed in, so what is sent is the form as it is now, with the hash
      // that read brought, both taken at this moment.
      const sending = draft === null ? null : now.current.draft;
      draft = sending;
      if (sending !== null) wrote.current = sending;
      const answer = await send(id, sending).catch(
        (): Answer<EditedDto> => ({
          ok: false,
          error: { code: "unreadable-answer", message: "The app's answer could not be read." },
        }),
      );
      if (!answer.ok) {
        const { message, fix } = answer.error;
        setRefusal(fix ? `${message} ${fix}` : message);
        lastRefusal.current = message;
        // The app may have changed the file itself (another window): the next
        // save goes on the new hash. An outside change stays refused.
        if (answer.error.code === "config-changed" && alive.current) read();
        return false;
      }
      writes.current += 1;
      sha.current = answer.data.sha256;
      setRefusal(null);
      const typed = now.current.draft;
      if (draft !== null && !same(typed, draft)) {
        // Typed on while the save was out: it goes on as an edit of the entry just saved.
        const after = id === null ? await getOrg(api) : null;
        const added = after?.ok ? entriesOf(after.data).find((e) => e.label === answer.data.label) : undefined;
        show({ editing: id ?? added?.id ?? null, start: draft, draft: now.current.draft });
      } else if (draft !== null || now.current.editing === id) show(NEW);
      edits.saved(answer.data.label);
      edits.bump();
      return true;
    };
    const run = work().finally(() => {
      running.current = null;
    });
    running.current = run;
    return run;
  };
  const lastRefusal = useRef("");

  const save = async (): Promise<boolean> => {
    // A read on its way may change the fields not typed in, so it comes first.
    await reading.current.catch(() => undefined);
    if (running.current !== null) return running.current;
    const { editing, start, draft } = now.current;
    const why = unreadable() ?? (editing !== null && same(draft, start) ? null : missing(kind, draft));
    if (why !== null) {
      setRefusal(why);
      return false;
    }
    if (same(draft, start)) {
      show(NEW);
      return true;
    }
    return write(editing, draft);
  };

  /** True once nothing typed can be lost: it was saved, or there was nothing to save. */
  const settle = async (): Promise<boolean> => {
    // A write refused meanwhile is not sent again by itself: only a new press does.
    if (running.current !== null && !(await running.current) && same(now.current.draft, wrote.current)) return false;
    const { start, draft } = now.current;
    if (draft.text.trim() === "" || (same(draft, start) && unreadable() === null)) return true;
    return save();
  };

  const leave = async (then: () => void) => {
    if ((await settle()) && alive.current) then();
  };

  const edit = async (entry: Entry) => {
    if (!(await settle()) || !alive.current) return;
    setRefusal(null);
    show({ editing: entry.id, start: draftOf(entry), draft: draftOf(entry) });
    textEl.current?.focus();
  };

  const remove = async (entry: Entry) => {
    if (running.current !== null) return;
    // The button goes with its line, so the sheet takes the focus.
    if (await write(entry.id, null)) sheet.current?.focus();
  };

  // The sheet goes away by Back or another page: what was typed is saved,
  // and said in the notice line when it cannot be.
  const flush = useRef<() => void>(() => {});
  flush.current = () => {
    const { editing, start, draft } = now.current;
    const lost = (why: string) => edits.warn(`Your ${goals ? "goal" : "note"} was not saved: ${why}`);
    if (running.current === null) {
      if (draft.text.trim() === "" || (same(draft, start) && unread.current === null)) return;
      const why = unread.current ?? missing(kind, draft);
      if (why !== null) return lost(why);
    }
    const after = (ok: boolean) => {
      if (!ok) return lost(lastRefusal.current);
      // Story 5.36: what was typed while that save was out goes on as an edit
      // of the entry it saved, or the notice line says it was not saved.
      const { editing: now_, start: began, draft: typed } = now.current;
      if (typed.text.trim() === "" || same(typed, began)) return;
      const why = missing(kind, typed);
      if (why !== null) return lost(why);
      void write(now_, typed).then((saved) => {
        if (!saved) lost(lastRefusal.current);
      });
    };
    void (running.current ?? write(editing, draft)).then(after);
  };
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      flush.current();
    };
  }, []);

  // The portal mounts after the first render, so focus is taken when the element appears.
  const attach = useCallback((el: HTMLElement | null) => {
    sheet.current = el;
    el?.focus();
  }, []);

  const set = (field: keyof Draft) => (event: { target: { value: string } }) => {
    show({ ...now.current, draft: { ...now.current.draft, [field]: event.target.value } });
  };

  const onKeyDown = (event: React.KeyboardEvent<HTMLElement>) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      void leave(onClose);
    } else if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
      event.preventDefault();
      void save();
    }
  };

  const field = (title: string, control: ReactNode, hint?: string) => (
    <div className="sheet-field">
      <label className="sheet-field">
        <span className="sheet-field-label">{title}</span>
        {control}
      </label>
      {hint !== undefined && (
        <p className="sheet-hint" id={`${ids}-hint`}>
          {hint}
        </p>
      )}
    </div>
  );

  const { draft, editing } = form;
  const entries = entriesOf(org);
  const label = entries.find((e) => e.id === editing)?.label;
  const owner = org.seats.find((s) => s.id === seatId)?.name ?? seatId;
  const title = goals ? "CEO goals" : "Guidance notes";
  const teams = org.teams.map((t) => (
    <option key={t.id} value={`team:${t.id}`}>
      {t.name}
    </option>
  ));

  return (
    <DialogPortal>
      <aside ref={attach} className="seat-sheet" role="dialog" aria-modal="false" aria-label={title} tabIndex={-1} onKeyDown={onKeyDown}>
        <header className="sheet-head">
          <div>
            <h2 className="sheet-title">{title}</h2>
            <p className="sheet-meta">
              {goals
                ? "A goal reaches the whole company, or one team and every seat that reports up to it."
                : "A note reaches the team or seat it is for, and every seat that reports up to it."}
            </p>
          </div>
          <button type="button" className="button-secondary" onClick={() => void leave(onClose)}>
            Close
          </button>
        </header>
        <div className="sheet-body">
          <section className="sheet-section">
            <h3 className="sheet-heading">In force</h3>
            {entries.length === 0 ? (
              <p className="sheet-note">{goals ? "No goal yet." : "No guidance notes."}</p>
            ) : (
              <ul className="sheet-received" aria-label={`${title} in force`}>
                {entries.map((entry) => (
                  <li key={entry.id}>
                    <span className="sheet-received-label">{entry.label}</span>
                    <span className="direction-text">{entry.text}</span>
                    <span className="sheet-received-text">{factsOf(org, entry)}</span>
                    <span className="direction-actions">
                      <button type="button" className="button-secondary" aria-label={`Edit ${entry.label}`} onClick={() => void edit(entry)}>
                        Edit
                      </button>
                      <button type="button" className="button-secondary" aria-label={`Remove ${entry.label}`} onClick={() => void remove(entry)}>
                        Remove
                      </button>
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </section>
          <form
            ref={formEl}
            className="sheet-section"
            noValidate
            // A half-typed date changes no value, so only the key says it was typed.
            onInput={look}
            onKeyUp={look}
            onSubmit={(event) => {
              event.preventDefault();
              void save();
            }}
          >
            <h3 className="sheet-heading">{label !== undefined ? `Edit ${label}` : goals ? "New goal" : "New note"}</h3>
            {field(
              goals ? "Goal" : "Note",
              <textarea ref={textEl} className="sheet-input" rows={3} value={draft.text} onChange={set("text")} />,
            )}
            {field(
              "For",
              <select className="sheet-input" value={draft.scope} onChange={set("scope")}>
                <option value="">{goals ? "The whole company" : "Choose a team or a seat"}</option>
                {goals ? teams : <optgroup label="Teams">{teams}</optgroup>}
                {!goals && (
                  <optgroup label="Seats">
                    {org.seats.map((s) => (
                      <option key={s.id} value={`seat:${s.id}`}>
                        {s.name}
                      </option>
                    ))}
                  </optgroup>
                )}
              </select>,
            )}
            {goals ? (
              <>
                {field("Target", <input className="sheet-input" type="text" value={draft.target} onChange={set("target")} />)}
                {field(
                  "Period",
                  <select className="sheet-input" value={draft.period} onChange={set("period")}>
                    <option value="">No period</option>
                    {PERIODS.map((p) => (
                      <option key={p} value={p}>
                        {`This ${p}`}
                      </option>
                    ))}
                  </select>,
                )}
                {field("Ends", <input key={fresh} className="sheet-input" type="date" value={draft.ends} onChange={set("ends")} />)}
              </>
            ) : (
              field(
                "Days it lasts",
                <input
                  key={fresh}
                  className="sheet-input"
                  type="number"
                  min={1}
                  max={MAX_DAYS}
                  step={1}
                  aria-describedby={`${ids}-hint`}
                  value={draft.days}
                  onChange={set("days")}
                />,
                "Today counts. Empty: it never expires.",
              )
            )}
            {refusal !== null && (
              <p className="sheet-error" role="alert">
                {refusal}
              </p>
            )}
            <div className="direction-actions">
              <button type="submit" className="button-primary">
                Save
              </button>
              {editing !== null && (
                <button
                  type="button"
                  className="button-secondary"
                  onClick={() => {
                    if (running.current !== null) return;
                    setRefusal(null);
                    show(NEW);
                    // A half-typed date or number is not in the draft: a new field drops it (5.36).
                    setFresh((n) => n + 1);
                    textEl.current?.focus();
                  }}
                >
                  Cancel edit
                </button>
              )}
            </div>
            <p className="sheet-hint">Esc saves what you wrote and closes.</p>
          </form>
          <section className="sheet-section">
            <button type="button" className="sheet-more" onClick={() => void leave(onSeatSheet)}>
              {`${owner} seat sheet`}
            </button>
          </section>
        </div>
      </aside>
    </DialogPortal>
  );
}
