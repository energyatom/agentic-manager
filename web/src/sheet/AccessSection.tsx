// Story 5.9 (EXPERIENCE "Tools library", "Budget field", "What this seat can
// touch", "Privilege-widening confirmation"; key-seat-sheet.html §1): the seat
// sheet's Tools & connectors, Budget and touch panel. The core computes all
// three; nothing here works out what a seat can reach. What takes access away
// is saved at once with Undo. What gives more waits on the sheet, drawn as
// off, until one review confirms everything that waits, by one token.
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { Api } from "../api/client";
import type { LibraryRowDto } from "../api/generated/LibraryRowDto";
import type { SeatAccessDto } from "../api/generated/SeatAccessDto";
import type { SeatChangeDto } from "../api/generated/SeatChangeDto";
import type { ToolChipDto } from "../api/generated/ToolChipDto";
import { reviewLabel, type TokenWaiter } from "../confirm/confirm";
import { WideningDialog } from "../confirm/WideningDialog";
import {
  type AccessReview,
  accessPath,
  amountText,
  askChanges,
  type Asked,
  type CapKey,
  CAPS,
  changeKey,
  confirmChanges,
  moneyWords,
  newLines,
  parseAmount,
  raises,
  type TouchRow,
  touchLines,
} from "./access";
import { type EditsStore, inTextField } from "./edits";
import type { Change } from "./ModelSection";
import { errorWords, readable } from "./models";
import { afterPress } from "./press";
import { classWords, ToolsLibrary } from "./ToolsLibrary";
import "./access.css";

/** A change that gives more, not made yet. */
interface Waiting {
  change: SeatChangeDto;
  /** The tool group it is drawn in, or `hosts` or `budget`. */
  group: string;
  name: string;
  /** The name of the button that confirms it alone. */
  action: string;
}

const TOUCH: Array<{ row: TouchRow; name: string }> = [
  { row: "reads", name: "Reads" },
  { row: "writes", name: "Writes" },
  { row: "sendsOut", name: "Sends out" },
  { row: "leaves", name: "What leaves this Mac" },
  { row: "never", name: "Never" },
];

const hostsWords = (n: number) => (n === 1 ? "1 allowed host" : `${n} allowed hosts`);

export interface AccessSectionProps {
  api: Api;
  seatId: string;
  edits: EditsStore;
  waiter: TokenWaiter;
  change: Change;
}

export function AccessSection({ api, seatId, edits, waiter, change }: AccessSectionProps) {
  const { revision, saves } = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
  const [access, setAccess] = useState<SeatAccessDto | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [fresh, setFresh] = useState<Set<string>>(new Set());
  const [open, setOpen] = useState(false);
  const [detail, setDetail] = useState<string | null>(null);
  const [waiting, setWaiting] = useState<Waiting[]>([]);
  const [drafts, setDrafts] = useState<Partial<Record<CapKey, string>>>({});
  const [host, setHost] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [review, setReview] = useState<AccessReview | null>(null);
  const [refusal, setRefusal] = useState<string | null>(null);
  const [saving, setSaving] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const addButton = useRef<HTMLButtonElement>(null);
  const dragged = useRef<LibraryRowDto | null>(null);
  const shown = useRef<SeatAccessDto | null>(null);
  const read = useRef(0);
  const refocus = useRef(false);
  const alive = useRef(true);
  /** Caps typed since they were last saved or set to wait. */
  const unsent = useRef<Set<CapKey>>(new Set());
  /** What waited when the changes in the open review were sent. */
  const sent = useRef<Waiting[]>([]);

  // Only the newest read is shown: an older one may answer after it.
  const refresh = useCallback(async () => {
    read.current += 1;
    const mine = read.current;
    const answer = await readable(api.get<SeatAccessDto>(accessPath(seatId)));
    if (mine !== read.current) return;
    if (!answer.ok) {
      setUnread(errorWords(answer.error));
      return;
    }
    const next = answer.data;
    const before = shown.current;
    if (before !== null) {
      const lines = newLines(before.touch, next.touch);
      // A read that changed nothing leaves the last highlight alone.
      if (JSON.stringify(before.touch) !== JSON.stringify(next.touch)) setFresh(lines);
    }
    shown.current = next;
    setAccess(next);
    setUnread(null);
    // A typed cap the file has now is a draft no more.
    setDrafts((now) => {
      const left = { ...now };
      for (const { key, field } of CAPS) {
        const typed = left[key];
        if (typed !== undefined && parseAmount(typed) === next.budget[field]) delete left[key];
      }
      return left;
    });
  }, [api, seatId]);

  // Read when the sheet opens, after every save (a model's too: it changes
  // what is sent out), and after an undo, a redo or a Reload.
  useEffect(() => {
    void refresh();
    return () => {
      read.current += 1;
    };
  }, [refresh, revision, saves]);

  // A opens the library from anywhere on the sheet but a field.
  const ready = access !== null && !access.human;
  useEffect(() => {
    const sheet = root.current?.closest(".seat-sheet");
    if (!ready || !sheet) return;
    const press = (event: Event) => {
      const key = event as KeyboardEvent;
      if (key.key.toLowerCase() !== "a" || key.metaKey || key.ctrlKey || key.altKey) return;
      const at = key.target as Element;
      if (inTextField(at) || at instanceof HTMLSelectElement) return;
      key.preventDefault();
      setOpen(true);
    };
    sheet.addEventListener("keydown", press);
    return () => sheet.removeEventListener("keydown", press);
  }, [ready]);

  // What had the focus may go away with a save: it goes to Add tool then.
  useEffect(() => {
    if (!refocus.current || review !== null) return;
    refocus.current = false;
    const now = document.activeElement;
    if (now === null || now === document.body) addButton.current?.focus({ preventScroll: true });
  });

  /** One write through the sheet's save queue. */
  const write = async (call: (sha: string) => Promise<Asked>): Promise<Asked> => {
    setSaving((n) => n + 1);
    try {
      const done = await change<Asked>(async (sha) => {
        const value = await call(sha);
        return value.kind === "saved" ? { value, sha: value.edited.sha256 } : { value };
      });
      if (done.kind === "saved") edits.saved(done.edited.label);
      return done;
    } finally {
      setSaving((n) => n - 1);
    }
  };

  /** The changes in `made` wait no more. One set to wait since they were
      sent, about the same thing, still does. */
  const settle = (made: SeatChangeDto[], held: Waiting[]) => {
    const keys = made.map(changeKey);
    const same = made.map((c) => JSON.stringify(c));
    setWaiting((now) =>
      now.filter(
        (w) => !same.includes(JSON.stringify(w.change)) && !(held.includes(w) && keys.includes(changeKey(w.change))),
      ),
    );
  };

  const ask = async (changes: SeatChangeDto[]) => {
    setError(null);
    const held = waiting;
    const done = await write((sha) => afterPress(askChanges(api, waiter, seatId, changes, sha)));
    if (done.kind === "refused" && alive.current) {
      // A refused cap is sent again when its field is left again.
      for (const c of changes) if (c.kind === "cap") unsent.current.add(c.cap as CapKey);
    }
    if (!alive.current) {
      // The sheet closed on it: said where it is still read.
      if (done.kind === "refused") edits.warn(`Your change to the seat was not saved: ${done.words}`);
      if (done.kind === "review") {
        waiter.clear();
        edits.warn("Your change to the seat gives it more, so it needs a review. Nothing was saved.");
      }
      return;
    }
    if (done.kind === "saved") settle(changes, held);
    if (done.kind === "refused") setError(done.words);
    if (done.kind === "review") {
      sent.current = held;
      setRefusal(null);
      setReview(done.review);
    }
  };

  const confirm = async (asked: AccessReview) => {
    const done = await write(() => confirmChanges(api, waiter, seatId, asked));
    if (done.kind === "refused") setRefusal(done.words);
    if (done.kind === "saved") {
      refocus.current = true;
      settle(asked.body.changes, sent.current);
      setReview(null);
    }
  };

  /** `next` waits for the review, in the place of one about the same thing. */
  const wait = (next: Waiting) => {
    setError(null);
    setWaiting((now) => [...now.filter((w) => changeKey(w.change) !== changeKey(next.change)), next]);
  };
  const drop = (key: string) => {
    setWaiting((now) => now.filter((w) => changeKey(w.change) !== key));
    const cap = CAPS.find((c) => `cap:${c.key}` === key);
    if (cap !== undefined) setDrafts(({ [cap.key]: _gone, ...rest }) => rest);
  };

  const closeLibrary = () => {
    setOpen(false);
    addButton.current?.focus();
  };
  const pickTool = (row: LibraryRowDto) => {
    closeLibrary();
    wait({ change: row.change, group: row.group, name: row.name, action: row.action });
  };

  const commitCap = (key: CapKey, text: string) => {
    const field = CAPS.find((c) => c.key === key)?.field;
    // Left as it was, or saved by Return already.
    if (access === null || field === undefined || !unsent.current.delete(key)) return;
    const micro = parseAmount(text);
    if (micro === undefined) return;
    const now = access.budget[field];
    if (micro === now) {
      drop(`cap:${key}`);
      return;
    }
    const next: SeatChangeDto = { kind: "cap", cap: key, micro };
    if (raises(now, micro)) {
      wait({ change: next, group: "budget", name: "", action: micro === null ? "Remove the cap" : "Raise the cap" });
      return;
    }
    setWaiting((all) => all.filter((w) => changeKey(w.change) !== changeKey(next)));
    void ask([next]);
  };

  // The sheet goes away with a cap typed and not left: a lower one is saved,
  // a higher one is dropped, as every change that waits for a review.
  const flush = useRef<() => void>(() => {});
  flush.current = () => {
    if (access === null) return;
    for (const { key, field } of CAPS) {
      const typed = drafts[key];
      if (typed === undefined || !unsent.current.has(key)) continue;
      const micro = parseAmount(typed);
      const now = access.budget[field];
      if (micro === undefined || micro === now || raises(now, micro)) continue;
      void ask([{ kind: "cap", cap: key, micro }]);
    }
  };
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      flush.current();
    };
  }, []);

  const again = unread !== null && (
    <>
      <p className="sheet-note">{unread}</p>
      <button type="button" className="button-secondary model-alone" onClick={() => void refresh()}>
        Try again
      </button>
    </>
  );
  if (access === null) {
    return (
      again && (
        <section className="sheet-section" aria-label="Tools & connectors">
          <h3 className="sheet-heading">Tools & connectors</h3>
          {again}
        </section>
      )
    );
  }

  const { budget, touch } = access;
  const waits = (key: string) => waiting.find((w) => changeKey(w.change) === key);
  const rows = access.library.filter(
    (row) => !waiting.some((w) => JSON.stringify(w.change) === JSON.stringify(row.change)),
  );

  const removeChip = (chip: ToolChipDto) => {
    if (chip.remove === null) {
      setDetail(chip.id);
      return;
    }
    addButton.current?.focus();
    setDetail(null);
    void ask([chip.remove]);
  };
  const isDelete = (event: React.KeyboardEvent) => event.key === "Backspace" || event.key === "Delete";

  const waitingChip = (w: Waiting) => {
    const key = changeKey(w.change);
    const undo = () => {
      addButton.current?.focus();
      drop(key);
    };
    return (
      <li key={key}>
        <button
          type="button"
          className="tool-chip"
          data-waiting="true"
          title="Waits for your review. Press to take it off the list."
          onClick={undo}
          onKeyDown={(event) => {
            if (!isDelete(event)) return;
            event.preventDefault();
            undo();
          }}
        >
          {w.name} <span className="tool-chip-note">not on yet</span>
          <span aria-hidden="true">×</span>
        </button>
      </li>
    );
  };

  const toolChip = (chip: ToolChipDto) => (
    <li key={chip.id}>
      <button
        type="button"
        className="tool-chip"
        aria-expanded={detail === chip.id}
        title={[classWords(chip.class), chip.hosts.join(", "), chip.note].filter((t) => t !== "").join(" · ")}
        onClick={() => setDetail(detail === chip.id ? null : chip.id)}
        onKeyDown={(event) => {
          if (!isDelete(event)) return;
          event.preventDefault();
          removeChip(chip);
        }}
      >
        {chip.name}
        {chip.hosts.length > 0 && (
          <>
            {" "}
            <span className="tool-chip-note">
              {chip.id === "read_website" || chip.id === "read_url" || chip.id === "arxiv"
                ? hostsWords(chip.hosts.length)
                : chip.hosts.join(", ")}
            </span>
          </>
        )}
      </button>
    </li>
  );

  /** A place to drop says so when a drag enters it and while it is over, and
      asks for what the row allows: a copy. Else the drop may be refused. */
  const takeDrag = (event: React.DragEvent) => {
    if (dragged.current === null) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "copy";
  };

  const chips = access.groups.flatMap((g) => g.chips);
  const detailed = chips.find((c) => c.id === detail) ?? null;
  const lines = touchLines(touch);
  const breachWaits = waits("on-breach") !== undefined;

  return (
    <div ref={root} className="access" aria-busy={saving > 0}>
      {!access.human && (
        <section
          className="sheet-section"
          aria-label="Tools & connectors"
          onDragEnter={takeDrag}
          onDragOver={takeDrag}
          onDrop={(event) => {
            const row = dragged.current;
            dragged.current = null;
            // Let go over the library itself, it was not moved.
            if (row === null || (event.target as Element).closest(".model-picker") !== null) return;
            event.preventDefault();
            pickTool(row);
          }}
        >
          <h3 className="sheet-heading">Tools & connectors</h3>
          {/* What follows may be old: the last read failed. */}
          {again}
          {access.groups.map((group) => {
            const next = waiting.filter((w) => w.group === group.id);
            return (
              <div key={group.id} className="tool-group">
                <span className="sheet-field-label">{group.name}</span>
                {group.chips.length + next.length === 0 ? (
                  <span className="sheet-hint">None</span>
                ) : (
                  <ul className="tool-chips" aria-label={group.name}>
                    {group.chips.map(toolChip)}
                    {next.map(waitingChip)}
                  </ul>
                )}
              </div>
            );
          })}
          {detailed !== null && (
            <div className="tool-detail">
              <p className="sheet-note">
                {`${detailed.name}: ${classWords(detailed.class)}. ${
                  detailed.hosts.length > 0 ? `Reaches ${detailed.hosts.join(", ")}. ` : ""
                }${detailed.note}`}
              </p>
              {detailed.remove !== null && (
                <button type="button" className="button-secondary" onClick={() => removeChip(detailed)}>
                  {`Remove ${detailed.name}`}
                </button>
              )}
            </div>
          )}
          <div className="model-slot">
            <button
              ref={addButton}
              type="button"
              className="tool-add"
              aria-haspopup="dialog"
              aria-expanded={open}
              aria-keyshortcuts="A"
              // Pressing it while the library is open closes it, once.
              onPointerDown={(event) => open && event.nativeEvent.stopPropagation()}
              onClick={() => (open ? closeLibrary() : setOpen(true))}
            >
              <span aria-hidden="true">+ </span>Add tool
            </button>
            {open && (
              <ToolsLibrary
                rows={rows}
                onPick={pickTool}
                onClose={closeLibrary}
                onDrag={(row) => {
                  dragged.current = row;
                }}
              />
            )}
          </div>
          <div className="tool-group">
            <span className="sheet-field-label">Allowed hosts</span>
            <ul className="tool-chips" aria-label="Allowed hosts">
              {access.hosts.map((h) => (
                <li key={h} className="tool-host">
                  {h}
                  <button
                    type="button"
                    className="tool-host-remove"
                    aria-label={`Remove ${h}`}
                    onClick={() => {
                      addButton.current?.focus();
                      void ask([{ kind: "host", host: h, on: false }]);
                    }}
                  >
                    <span aria-hidden="true">×</span>
                  </button>
                </li>
              ))}
              {waiting.filter((w) => w.group === "hosts").map(waitingChip)}
              <li>
                <input
                  className="sheet-input"
                  type="text"
                  aria-label="Allow a host"
                  placeholder="Allow a host, then Return"
                  autoComplete="off"
                  autoCapitalize="off"
                  spellCheck={false}
                  value={host}
                  onChange={(event) => setHost(event.target.value)}
                  onKeyDown={(event) => {
                    const typed = host.trim();
                    if (event.key !== "Enter" || typed === "") return;
                    event.preventDefault();
                    setHost("");
                    wait({
                      change: { kind: "host", host: typed, on: true },
                      group: "hosts",
                      name: typed,
                      action: `Allow ${typed}`,
                    });
                  }}
                />
              </li>
            </ul>
          </div>
          <p className="sheet-hint">
            Sources run on their own schedule, without a model. To watch pages for changes, add a Crawler or HTTP Reader
            Source; it loads only what changed.
          </p>
        </section>
      )}
      {!access.human && (
        <section className="sheet-section" aria-label="Budget">
          <h3 className="sheet-heading">Budget</h3>
          <div className="budget-grid">
            {CAPS.map(({ key, field, label }) => {
              const text = drafts[key] ?? amountText(budget[field]);
              const micro = parseAmount(text);
              const now = budget[field];
              const wrong = micro === undefined;
              const more = waits(`cap:${key}`) !== undefined && micro !== undefined && raises(now, micro);
              return (
                <div key={key} className="sheet-field">
                  <label className="sheet-field">
                    <span className="sheet-field-label">{label}</span>
                    <input
                      className="sheet-input"
                      type="text"
                      inputMode="decimal"
                      data-cap={key}
                      placeholder="No cap"
                      aria-invalid={wrong || undefined}
                      aria-describedby={wrong || more ? `cap-${key}-words` : undefined}
                      value={text}
                      onChange={(event) => {
                        const value = event.target.value;
                        unsent.current.add(key);
                        // The amount that waited is not the one typed now.
                        setWaiting((all) => all.filter((w) => changeKey(w.change) !== `cap:${key}`));
                        setDrafts((d) => ({ ...d, [key]: value }));
                      }}
                      onBlur={(event) => {
                        const value = event.target.value;
                        // A line that comes or goes waits for a pressed button.
                        void afterPress(Promise.resolve()).then(() => {
                          if (alive.current) commitCap(key, value);
                        });
                      }}
                      onKeyDown={(event) => {
                        if (event.key !== "Enter") return;
                        event.preventDefault();
                        commitCap(key, text);
                      }}
                    />
                  </label>
                  {wrong && (
                    <p id={`cap-${key}-words`} className="model-warning">
                      Write an amount from 0 up, such as 1.50, or nothing for no cap.
                    </p>
                  )}
                  {more && now !== null && (
                    <p id={`cap-${key}-words`} className="model-warning">
                      {micro === null
                        ? `No cap; it is ${moneyWords(now, budget.currency)} now. Not saved until you review it.`
                        : `${moneyWords(micro - now, budget.currency)} more than now. Not saved until you review it.`}
                    </p>
                  )}
                </div>
              );
            })}
          </div>
          <p className="sheet-hint">{`Amounts in ${budget.currency}. A run nobody starts by hand is held to the lower of the two run caps.`}</p>
          <label className="sheet-field">
            <span className="sheet-field-label">On breach</span>
            <select
              className="sheet-input"
              aria-label="On breach"
              value={budget.stopOnBreach && !breachWaits ? "stop" : "ask"}
              onChange={(event) => {
                const stop = event.target.value === "stop";
                if (stop === budget.stopOnBreach) {
                  drop("on-breach");
                } else if (stop) {
                  void ask([{ kind: "on-breach", stop }]);
                } else {
                  wait({ change: { kind: "on-breach", stop }, group: "budget", name: "", action: "Ask me instead" });
                }
              }}
            >
              <option value="ask">Stop and ask</option>
              <option value="stop">Stop</option>
            </select>
            {breachWaits && <span className="model-warning">Not saved until you review it.</span>}
          </label>
        </section>
      )}
      {waiting.length > 0 && (
        <div className="access-review">
          <button
            type="button"
            className="button-secondary"
            aria-disabled={saving > 0 || undefined}
            onClick={() => {
              if (saving === 0) void ask(waiting.map((w) => w.change));
            }}
          >
            {reviewLabel(waiting.length)}
          </button>
          <span className="sheet-hint">Nothing here is on until you confirm it.</span>
        </div>
      )}
      {error !== null && (
        <p className="sheet-error" role="alert">
          {error}
        </p>
      )}
      <section className="sheet-section touch" aria-label="What this seat can touch">
        <h3 className="sheet-heading">What this seat can touch</h3>
        <p className="sheet-hint">Worked out by the app from the seat's tools, hosts, folders and models. Read-only.</p>
        {TOUCH.map(({ row, name }) => (
          <div key={row} className="touch-row">
            <span className="sheet-field-label">{name}</span>
            {lines[row].length === 0 && row !== "leaves" ? (
              <span className="sheet-hint">Nothing</span>
            ) : (
              <ul className="touch-list" aria-label={name}>
                {lines[row].length === 0 && <li>Nothing</li>}
                {lines[row].map((line) => (
                  <li key={line} data-new={fresh.has(`${row} ${line}`) || undefined}>
                    {line}
                  </li>
                ))}
              </ul>
            )}
          </div>
        ))}
        {touch.note !== null && <p className="sheet-hint">{touch.note}</p>}
        <p className="sheet-note">{touch.summary}</p>
      </section>
      {/* The dialog mounts outside the sheet, but its keys would still reach
          it through React: an Escape there is its alone. */}
      <div className="model-dialogs" onKeyDown={(event) => event.stopPropagation()}>
        {review !== null && (
          <WideningDialog
            open
            sentences={review.sentences}
            words={review.words}
            // One of a list may give nothing more.
            listLead="Taken together, these changes widen what this seat can touch. They apply together, or not at all."
            sourceIdsToType={[]}
            pageCount={review.sentences.length}
            busy={saving > 0}
            refusal={refusal === null ? null : { message: refusal }}
            confirmWords={
              review.body.changes.length === 1
                ? sent.current.find((w) => w.change === review.body.changes[0])?.action
                : `Make these ${review.body.changes.length} changes`
            }
            onKeep={() => {
              waiter.clear();
              setReview(null);
            }}
            onConfirm={() => void confirm(review)}
          />
        )}
      </div>
    </div>
  );
}
