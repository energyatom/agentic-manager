// Story 5.4 (EXPERIENCE "Account › Model picker", "Test this model";
// key-seat-sheet.html §3): the sheet's Brain section. Model and Fallback open
// the one picker; a pick is saved at once with Undo, or after the two-step
// confirmation when it widens what the seat can call (the server decides).
// Test this model says its cost first and never blocks a pick. A person has
// no model, so a human seat has no Brain. Story 5.17: the seat's instructions
// are its `children`, there before the models are read; a person's stand alone.
import { type ReactNode, useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import type { Api } from "../api/client";
import type { ModelPickerDto } from "../api/generated/ModelPickerDto";
import type { ModelRefDto } from "../api/generated/ModelRefDto";
import type { ModelTestedDto } from "../api/generated/ModelTestedDto";
import type { TestModelBody } from "../api/generated/TestModelBody";
import { AddDialog } from "../accounts/AddDialog";
import type { TokenWaiter } from "../confirm/confirm";
import { WideningDialog } from "../confirm/WideningDialog";
import type { EditsStore } from "./edits";
import { Chips, ModelPicker } from "./ModelPicker";
import { confirmPick, errorWords, pick, type Picked, type PickReview, readable, seatPath, type Slot } from "./models";
import { afterPress } from "./press";
import { Section } from "./Section";
import "./models.css";

export interface BrainProps {
  waiter: TokenWaiter;
  /** Starts Reload's own confirmation; answers why there is none, or null. */
  onReview(): Promise<string | null>;
  onManageAccounts(): void;
}

/**
 * One write of the seat file in the sheet's save queue: `work` gets the hash
 * the last save left and gives back the new one, so a pick and an edit of a
 * field never meet a false "changed on disk".
 */
export type Change = <T>(work: (sha: string) => Promise<{ value: T; sha?: string }>) => Promise<T>;

export interface ModelSectionProps extends BrainProps {
  api: Api;
  seatId: string;
  edits: EditsStore;
  change: Change;
  children?: ReactNode;
}

/** What the last test of `of` came to. */
type Tested = { of: ModelRefDto; result: ModelTestedDto } | { of: ModelRefDto; refused: string };

const same = (a: ModelRefDto | null, b: ModelRefDto | null) => a?.account === b?.account && a?.model === b?.model;

export function ModelSection({
  api,
  seatId,
  edits,
  waiter,
  change,
  onReview,
  onManageAccounts,
  children,
}: ModelSectionProps) {
  const { revision } = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
  const [picker, setPicker] = useState<ModelPickerDto | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [open, setOpen] = useState<Slot | null>(null);
  const [adding, setAdding] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [review, setReview] = useState<PickReview | null>(null);
  const [refusal, setRefusal] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [tested, setTested] = useState<Tested | null>(null);
  const buttons = useRef<Partial<Record<Slot, HTMLButtonElement | null>>>({});
  const working = useRef(false);
  const read = useRef(0);
  /** A pick was saved that the list on screen does not show yet. */
  const stale = useRef(false);

  // Only the newest read is shown: an older one may answer after it.
  const refresh = useCallback(async () => {
    read.current += 1;
    const mine = read.current;
    const answer = await readable(api.get<ModelPickerDto>(seatPath(seatId, "models")));
    if (mine !== read.current) return;
    if (answer.ok) {
      stale.current = false;
      setPicker(answer.data);
      setUnread(null);
    } else {
      setUnread(errorWords(answer.error));
    }
  }, [api, seatId]);

  // Read when the sheet opens and after an undo, a redo or a Reload.
  useEffect(() => {
    void refresh();
    return () => {
      read.current += 1;
    };
  }, [refresh, revision]);

  // One frame for every answer, so a field in `children` keeps its focus and text.
  const frame = (name: string, body: ReactNode, note?: string) => (
    <Section name={name} group="brain" className="card-tight" note={note} aria-busy={saving}>
      {body}
      {children}
    </Section>
  );
  if (picker?.human) return children === undefined ? null : frame("Instructions", null);
  const again = unread !== null && (
    <>
      <p className="sheet-note">{unread}</p>
      <button type="button" className="button-secondary model-alone" onClick={() => void refresh()}>
        Try again
      </button>
    </>
  );
  if (picker === null) {
    return again || children !== undefined ? frame("Brain", again) : null;
  }

  const closePicker = () => {
    const slot = open;
    setOpen(null);
    if (slot !== null) buttons.current[slot]?.focus();
  };

  /** One write at a time, through the sheet's save queue; the list is read
   *  again after it, which a next pick need not wait for. */
  const write = async (call: (sha: string) => Promise<Picked>): Promise<Picked> => {
    if (working.current) {
      return { kind: "refused", words: "The last choice is still being saved. Choose again in a moment." };
    }
    working.current = true;
    setSaving(true);
    try {
      const done = await change<Picked>(async (sha) => {
        const value = await call(sha);
        return value.kind === "saved" ? { value, sha: value.set.edited.sha256 } : { value };
      });
      if (done.kind === "saved") {
        stale.current = true;
        edits.saved(done.set.edited.label);
        void refresh();
      }
      return done;
    } finally {
      working.current = false;
      setSaving(false);
    }
  };

  const choose = async (slot: Slot, choice: ModelRefDto | null) => {
    setError(null);
    const done = await write((sha) => afterPress(pick(api, waiter, seatId, slot, choice, sha)));
    if (done.kind === "refused") setError(done.words);
    if (done.kind === "review") {
      setRefusal(null);
      setReview(done.review);
    }
  };

  const confirm = async (asked: PickReview) => {
    const done = await write(() => confirmPick(api, waiter, seatId, asked));
    if (done.kind === "saved") setReview(null);
    if (done.kind === "refused") setRefusal(done.words);
  };

  const { current, fallback } = picker;
  const slots: Record<Slot, ModelRefDto | null> = { model: current, fallback: fallback[0] ?? null };

  const runTest = async () => {
    if (current === null || current.testCost === null || testing) return;
    const body: TestModelBody = { account: current.account, model: current.model, cost: current.testCost };
    const of = { account: current.account, model: current.model };
    setTesting(true);
    setTested(null);
    const answer = await readable(api.post<ModelTestedDto>(seatPath(seatId, "test-model"), body));
    setTested(answer.ok ? { of, result: answer.data } : { of, refused: errorWords(answer.error) });
    await refresh();
    setTesting(false);
  };

  const slotButton = (slot: Slot, title: string, label: string) => (
    <div className="model-slot">
      <button
        ref={(el) => {
          buttons.current[slot] = el;
        }}
        type="button"
        className="model-button"
        aria-label={`${title}: ${label}`}
        aria-haspopup="dialog"
        aria-expanded={open === slot}
        // Pressing it while its picker is open closes the picker, once.
        onPointerDown={(event) => open === slot && event.nativeEvent.stopPropagation()}
        onClick={() => (open === slot ? closePicker() : setOpen(slot))}
      >
        <span className="sheet-field-label">{title}</span>
        <span className="model-name">{label}</span>
        <span aria-hidden="true">▾</span>
      </button>
      {open === slot && (
        <ModelPicker
          groups={picker.groups}
          current={slots[slot]}
          onPick={(choice) => {
            closePicker();
            // The company default can be picked too: the seat then names it.
            const own = slot === "fallback" || picker.source === "seat";
            if (stale.current || !own || !same(choice, slots[slot])) void choose(slot, choice);
          }}
          onClose={closePicker}
          onAddAccount={() => {
            closePicker();
            setAdding(true);
          }}
          onManageAccounts={onManageAccounts}
        />
      )}
    </div>
  );

  const warnings = [...new Set([...picker.warnings, ...(current?.warnings ?? [])])];
  const warned = warnings.map((words) => (
    <p key={words} className="model-warning">
      {words}
    </p>
  ));
  const counted = warnings.length > 1 ? `${warnings.length} warnings` : undefined;
  const last = tested !== null && same(tested.of, current) ? tested : null;
  return frame(
    "Brain",
    <>
      {/* What follows may be old: the last read failed. */}
      {again}
      <div className="brain-models">
        {slotButton("model", "Model", picker.currentLabel ?? "None")}
        {slotButton("fallback", "Fallback", fallback[0]?.label ?? "None")}
      </div>
      {picker.notes.map((words) => (
        <p key={words} className="sheet-note">
          {words}
        </p>
      ))}
      {current !== null && (
        <div className="model-line">
          <Chips chips={current.chips} files={current.files} />
          <span className="model-cost">{current.cost}</span>
        </div>
      )}
      {/* Several share a few lines that scroll, or they push the capabilities
          off the first screen. Their number is beside the section's name. */}
      {counted === undefined ? (
        warned
      ) : (
        <div className="brain-warnings" role="group" aria-label={counted} tabIndex={0}>
          {warned}
        </div>
      )}
      {picker.review !== null && (
        <div className="model-review">
          <p className="model-warning">{picker.review}</p>
          <button
            type="button"
            className="button-secondary model-alone"
            onClick={() => {
              setError(null);
              void afterPress(onReview()).then(setError);
            }}
          >
            Review where its calls go…
          </button>
        </div>
      )}
      {(current !== null || fallback.length > 0) && (
        <div className="model-line">
          {current !== null && (
            <>
              <button
                type="button"
                className="button-secondary"
                // Not `disabled` while it runs: that would drop the focus, and
                // with it the sheet's Escape. `runTest` refuses a second press.
                aria-disabled={testing || undefined}
                disabled={current.testCost === null}
                onClick={() => void runTest()}
              >
                Test this model
              </button>
              <span className="sheet-hint">
                {testing ? "Testing…" : current.testCost !== null ? `Cost: ${current.testCost}` : current.testBlocked}
              </span>
            </>
          )}
          {fallback.length > 0 && (
            <button
              type="button"
              className="card-text-button"
              onClick={() => {
                // The button may go away with the last fallback.
                buttons.current.fallback?.focus();
                void choose("fallback", null);
              }}
            >
              Remove fallback
            </button>
          )}
        </div>
      )}
      <div className="model-result" role="status">
        {last !== null &&
          ("refused" in last ? (
            <p>{last.refused}</p>
          ) : (
            <>
              {/* The sentence repeats the lines that failed. */}
              {last.result.lines
                .filter((line) => !last.result.sentence.includes(line))
                .map((line) => (
                  <p key={line}>{line}</p>
                ))}
              <p>{last.result.sentence}</p>
              {last.result.notes.map((line) => (
                <p key={line}>{line}</p>
              ))}
            </>
          ))}
      </div>
      {fallback.length > 1 && (
        <p className="sheet-note">{`Then ${fallback
          .slice(1)
          .map((f) => f.label)
          .join(", then ")}.`}</p>
      )}
      {error !== null && (
        <p className="sheet-error" role="alert">
          {error}
        </p>
      )}
      {/* The dialogs mount outside the sheet, but their keys would still reach
          it through React: an Escape there is theirs alone. */}
      <div className="model-dialogs" onKeyDown={(event) => event.stopPropagation()}>
        {adding && (
          <AddDialog
            api={api}
            waiter={waiter}
            onClose={() => setAdding(false)}
            onDone={() => {
              setAdding(false);
              void refresh();
            }}
          />
        )}
        {review !== null && (
          <WideningDialog
            open
            sentences={review.sentences}
            words={review.words}
            sourceIdsToType={[]}
            pageCount={review.sentences.length}
            busy={saving}
            refusal={refusal === null ? null : { message: refusal }}
            onKeep={() => {
              waiter.clear();
              setReview(null);
            }}
            onConfirm={() => void confirm(review)}
          />
        )}
      </div>
    </>,
    counted,
  );
}
