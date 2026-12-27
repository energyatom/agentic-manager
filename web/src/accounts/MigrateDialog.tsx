// Story 5.5b (EXPERIENCE "Account card", Migrate… and Put the old file back…;
// AD-15 *Migrate*, *Migrate while the project is open*): move the open
// project's old Accounts file to this Mac, or put it back from its backup.
// The server lists each Account, where its calls go and what becomes of it.
// An id this Mac has at another destination needs a new one first. No key is
// asked for here. Every id that is added is typed, and a yes.
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountIssuedDto } from "../api/generated/AccountIssuedDto";
import type { RenameAccountBody } from "../api/generated/RenameAccountBody";
import { UNREACHABLE } from "../api/session";
import type { TokenWaiter } from "../confirm/confirm";
import { AccountDialog, useClosed } from "./AccountDialog";
import { ask, CHANGED, type Clash, clashesIn, confirm, dialogWords, MIGRATE_PATH, same } from "./calls";
import { TypedField } from "./KeyFields";

export interface MigrateDialogProps {
  api: Api;
  waiter: TokenWaiter;
  /** Put the old file back, instead of moving it. */
  rollback: boolean;
  onClose(): void;
  onDone(done: AccountDoneDto): void;
  /** What was confirmed was refused, or changed; also once this is closed. */
  onRefused(words: string): void;
}

/** Added when the connection was lost: the server may have gone on alone. */
const MAYBE_DONE = "It may have been done all the same: this page shows how it is once it is loaded again.";

export function MigrateDialog({ api, waiter, rollback, onClose, onDone, onRefused }: MigrateDialogProps) {
  const base = `migrate-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const [shown, setShown] = useState<AccountIssuedDto | null>(null);
  /** The ids that need a new one, and the new ones typed, by the old. */
  const [clashes, setClashes] = useState<Clash[]>([]);
  /** The last answer asked for a new id: none may be left empty. */
  const [needed, setNeeded] = useState(false);
  const [names, setNames] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [yes, setYes] = useState("");
  const [busy, setBusy] = useState(false);
  /** A call 1 is on its way: there is no token to confirm with yet. */
  const [asking, setAsking] = useState(true);
  const [tries, setTries] = useState(0);
  /** The latest call 1; an older one's answer is dropped. */
  const latest = useRef(0);
  const closed = useClosed();
  /** What the ids and the yes were typed under. */
  const read = useRef<AccountIssuedDto | null>(null);
  const form = useRef<HTMLFormElement>(null);

  const show = useCallback((issued: AccountIssuedDto) => {
    // They are typed under one sentence, never for the next one.
    if (read.current === null || !same(issued, read.current)) {
      setTyped({});
      setYes("");
    }
    read.current = issued;
    setShown(issued);
  }, []);

  /** Call 1; its refusal is shown after an error that is kept, once. */
  const describe = useCallback(
    async (renames: RenameAccountBody[], keepError: boolean) => {
      latest.current += 1;
      const mine = latest.current;
      setAsking(true);
      if (!keepError) setError(null);
      const answer = await ask(api, waiter, MIGRATE_PATH, { renames, rollback }, closed);
      if (mine !== latest.current) return;
      setAsking(false);
      if (answer.kind === "asked") return show(answer.issued);
      read.current = null;
      setShown(null);
      const found = clashesIn(answer.error);
      setNeeded(found.length > 0);
      setClashes((known) => [...known.filter((c) => !found.some((f) => f.id === c.id)), ...found]);
      const words = dialogWords(answer.error);
      setError((said) => {
        if (said === null) return words;
        return said.includes(words) ? said : `${said} ${words}`;
      });
    },
    [api, waiter, rollback, show, closed],
  );

  useEffect(() => {
    void describe([], false);
    return () => {
      latest.current += 1;
      waiter.clear();
    };
  }, [describe, waiter]);

  // One left empty is not sent: its clash may be gone, else it is asked again.
  const renames = clashes.map(({ id }) => ({ old: id, new: (names[id] ?? "").trim() })).filter((r) => r.new !== "");
  const second = shown !== null;
  // Each step, and each next try, starts at its first field.
  useEffect(() => {
    if (second || clashes.length > 0) form.current?.querySelector<HTMLInputElement>("input.field")?.focus();
  }, [second, clashes.length, tries]);

  const ids = shown?.typed ?? [];
  const ready = second && !busy && !asking && ids.every((id) => typed[id] === id) && yes === "yes";

  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || shown === null) return;
    setBusy(true);
    setError(null);
    setYes("");
    const extra = { typedIds: ids.map((id) => typed[id] ?? ""), yes: true };
    const answer = await confirm(api, waiter, MIGRATE_PATH, { renames, rollback }, shown, extra, closed);
    // Done even when the dialog was closed meanwhile: the page says so.
    if (answer.kind === "done") return onDone(answer.done);
    if (answer.kind === "closed") return;
    if (answer.kind === "changed") {
      if (closed.aborted) return onRefused(CHANGED);
      show(answer.issued);
      setError(CHANGED);
    } else {
      const lost = answer.error.code === UNREACHABLE.code;
      const words = lost ? `${dialogWords(answer.error)} ${MAYBE_DONE}` : dialogWords(answer.error);
      onRefused(words);
      if (closed.aborted) return;
      setError(words);
      // The token is used up: ask again, for the next try.
      await describe(renames, true);
    }
    setBusy(false);
    setTries((n) => n + 1);
  };

  const next = (event: FormEvent) => {
    event.preventDefault();
    if (!asking) void describe(renames, false);
  };

  const refusal = error !== null && (
    <p className="widening-refusal" role="alert">
      {error}
    </p>
  );
  const cancel = (
    <button type="button" className="button-secondary" onClick={onClose}>
      Cancel
    </button>
  );
  const title = rollback ? "Put the old Accounts file back" : "Move the old Accounts file to this Mac";

  if (!second && clashes.length > 0) {
    return (
      <AccountDialog title={title} onClose={onClose}>
        <form ref={form} onSubmit={next}>
          <p className="widening-lead">This Mac already has an Account under the same id that goes elsewhere.</p>
          {clashes.map((clash) => (
            <div key={clash.id}>
              <p className="account-host">{clash.id}</p>
              <p className="account-fact">On this Mac: {clash.ours}</p>
              <p className="account-fact">In this project: {clash.theirs}</p>
              <TypedField
                id={`${base}-new-${clash.id}`}
                label={`New id for ${clash.id}`}
                value={names[clash.id] ?? ""}
                set={(value) => setNames((now) => ({ ...now, [clash.id]: value }))}
              />
            </div>
          ))}
          {refusal}
          <div className="widening-actions">
            {cancel}
            <button
              type="submit"
              className="button-primary"
              disabled={asking || (needed && renames.length < clashes.length)}
            >
              Continue
            </button>
          </div>
        </form>
      </AccountDialog>
    );
  }

  return (
    <AccountDialog title={title} onClose={onClose}>
      <form ref={form} onSubmit={(event) => void send(event)}>
        <div aria-live="polite">
          <p className="widening-words">{shown?.sentence ?? (error === null ? "Reading the old file…" : "")}</p>
          {(shown?.entries ?? []).map((entry) => (
            <div key={entry.id}>
              <p className="account-host">
                {entry.newId === null ? entry.id : `${entry.id} as ${entry.newId}`}: {entry.destination}
              </p>
              <p className="account-fact">{entry.words}</p>
            </div>
          ))}
        </div>
        {ids.map((id) => (
          <TypedField
            key={id}
            id={`${base}-id-${id}`}
            label={`Type ${id} to confirm`}
            value={typed[id] ?? ""}
            set={(value) => setTyped((now) => ({ ...now, [id]: value }))}
          />
        ))}
        {second && (
          <TypedField
            id={`${base}-yes`}
            label={rollback ? "Type yes to put it back" : "Type yes to move it"}
            value={yes}
            set={setYes}
          />
        )}
        {refusal}
        <div className="widening-actions">
          {cancel}
          <button type="submit" className="button-primary" disabled={!ready}>
            {rollback ? "Put it back" : "Migrate"}
          </button>
        </div>
      </form>
    </AccountDialog>
  );
}
