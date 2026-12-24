// Story 5.5a (EXPERIENCE "Account card", Remove; DR-425): Remove an Account.
// The server says what goes, the key included, and asks for the Account's id
// and a yes, both typed. While anything names the Account the dialog lists
// each place with its fix and has no Remove button. "Keep the key" is off
// until the person turns it on, which asks again: the sentence changes.
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountIssuedDto } from "../api/generated/AccountIssuedDto";
import type { AccountUseDto } from "../api/generated/AccountUseDto";
import type { TokenWaiter } from "../confirm/confirm";
import { AccountDialog } from "./AccountDialog";
import { ask, CHANGED, confirm, errorWords, REMOVE_PATH, usesIn } from "./calls";

export interface RemoveDialogProps {
  api: Api;
  waiter: TokenWaiter;
  card: AccountCardDto;
  onClose(): void;
  onDone(done: AccountDoneDto): void;
}

export function RemoveDialog({ api, waiter, card, onClose, onDone }: RemoveDialogProps) {
  const { id } = card;
  const base = `remove-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const [keepKey, setKeepKey] = useState(false);
  const [shown, setShown] = useState<AccountIssuedDto | null>(null);
  const [uses, setUses] = useState<AccountUseDto[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [typedId, setTypedId] = useState("");
  const [yes, setYes] = useState("");
  const [busy, setBusy] = useState(false);
  /** The latest call 1; an older one's answer is dropped. */
  const latest = useRef(0);
  const finished = useRef(onDone);
  finished.current = onDone;

  const describe = useCallback(
    async (keep: boolean, keepError: boolean) => {
      latest.current += 1;
      const mine = latest.current;
      setShown(null);
      // A yes is to the sentence it was typed under, never to the next one.
      setYes("");
      if (!keepError) setError(null);
      const answer = await ask(api, waiter, REMOVE_PATH, { id, keepKey: keep });
      // Nothing was left to confirm: it is removed, whatever is open now.
      if (answer.kind === "done") return finished.current(answer.done);
      if (mine !== latest.current) return;
      if (answer.kind === "asked") {
        setShown(answer.issued);
        // Nor is one typed while it was on its way.
        setYes("");
      } else {
        setUses(usesIn(answer.error));
        if (!keepError) setError(errorWords(answer.error));
      }
    },
    [api, waiter, id],
  );

  useEffect(() => {
    void describe(false, false);
    return () => {
      latest.current += 1;
      waiter.clear();
    };
  }, [describe, waiter]);

  const ready = shown !== null && !busy && typedId === id && yes === "yes";

  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || shown === null) return;
    const mine = latest.current;
    setBusy(true);
    setError(null);
    const answer = await confirm(api, waiter, REMOVE_PATH, { id, keepKey }, shown, { typedId, yes: true });
    if (answer.kind === "done") return onDone(answer.done);
    if (mine !== latest.current) return;
    if (answer.kind === "changed") {
      setShown(answer.issued);
      setYes("");
      setError(CHANGED);
    } else {
      setError(errorWords(answer.error));
      // The token is used up: ask again, for the next try.
      await describe(keepKey, true);
    }
    setBusy(false);
  };

  const typed = (label: string, field: string, value: string, set: (value: string) => void) => (
    <div className="widening-type">
      <label htmlFor={`${base}-${field}`}>{label}</label>
      <input
        id={`${base}-${field}`}
        className="field"
        type="text"
        value={value}
        autoComplete="off"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        onChange={(event) => set(event.target.value)}
      />
    </div>
  );

  return (
    <AccountDialog title={`Remove ${id}`} onClose={onClose}>
      <form onSubmit={(event) => void send(event)}>
        {uses.length === 0 && (
          <p className="widening-words" aria-live="polite">
            {shown?.sentence ?? (error === null ? "Checking what uses it…" : "")}
          </p>
        )}
        {error !== null && (
          <p className="widening-refusal" role="alert">
            {error}
          </p>
        )}
        {uses.length > 0 ? (
          <ul className="hold-list" aria-label="What to change first">
            {uses.map((use) => (
              <li key={`${use.place} ${use.fix}`} className="hold-item">
                <span className="account-place">{use.place}</span> {use.fix}
              </li>
            ))}
          </ul>
        ) : (
          <>
            {/* Also for a keyless Account: an earlier setup may have left a key. */}
            <label className="account-check">
              <input
                type="checkbox"
                role="switch"
                checked={keepKey}
                disabled={busy}
                onChange={(event) => {
                  setKeepKey(event.target.checked);
                  void describe(event.target.checked, false);
                }}
              />
              Keep the key in the Keychain
            </label>
            {typed(`Type ${id} to confirm`, "id", typedId, setTypedId)}
            {typed("Type yes to remove it", "yes", yes, setYes)}
          </>
        )}
        <div className="widening-actions">
          <button type="button" className="button-secondary" onClick={onClose}>
            {uses.length > 0 ? "Close" : "Cancel"}
          </button>
          {uses.length === 0 && (
            <button type="submit" className="account-danger" disabled={!ready}>
              Remove
            </button>
          )}
        </div>
      </form>
    </AccountDialog>
  );
}
