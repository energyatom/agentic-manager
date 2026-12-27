// Story 5.5b (EXPERIENCE "Account card", Change… and Confirm…; AD-15
// *Change*, *New-key check*): move an Account to another address or provider,
// or confirm where one goes. The server answers with both destinations and
// what happens to the key: an address change keeps it and asks for none;
// anything else takes a new one, typed into a field React never holds, read
// once when it is sent and emptied at once. The Account's id and a yes are
// typed to confirm. The token is for all that was asked, the check of the key
// too, so a change of any of it asks again.
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountIssuedDto } from "../api/generated/AccountIssuedDto";
import type { ChangeAccountBody } from "../api/generated/ChangeAccountBody";
import { UNREACHABLE } from "../api/session";
import type { TokenWaiter } from "../confirm/confirm";
import { AccountDialog, useClosed } from "./AccountDialog";
import { ask, CHANGE_PATH, CHANGED, confirm, dialogWords, same } from "./calls";
import { KeyFields, TypedField, type Unusual } from "./KeyFields";

const COMPATIBLE = "openai-compatible";
/** An Account is not changed into an Ollama one: that one is added. */
const PROVIDERS: Array<[string, string]> = [
  ["anthropic", "Anthropic"],
  ["openai", "OpenAI"],
  [COMPATIBLE, "OpenAI-compatible"],
];

export interface ChangeDialogProps {
  api: Api;
  waiter: TokenWaiter;
  card: AccountCardDto;
  /** Confirm where it goes already: the dialog opens at the sentence. */
  confirmOnly: boolean;
  onClose(): void;
  onDone(done: AccountDoneDto): void;
  /** What was confirmed was refused, or changed; also once this is closed. */
  onRefused(words: string): void;
}

/** Where it is to go; with neither, where it was going already. */
type Target = Pick<ChangeAccountBody, "provider" | "baseUrl" | "noKey">;

/** Added when the connection was lost: the server may have gone on alone. */
const MAYBE_DONE =
  "The Account may already have been changed, or its old key deleted: the card shows how it is once this page is loaded again.";

export function ChangeDialog({ api, waiter, card, confirmOnly, onClose, onDone, onRefused }: ChangeDialogProps) {
  const { id } = card;
  const base = `change-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const [provider, setProvider] = useState(card.provider);
  const [url, setUrl] = useState(card.baseUrl ?? "");
  const [noKey, setNoKey] = useState(false);
  /** What call 1 said; the fields that confirm it are there with it. */
  const [shown, setShown] = useState<AccountIssuedDto | null>(null);
  const [check, setCheck] = useState(true);
  /** The provider refused a key here: the check is no longer a choice. */
  const [mustCheck, setMustCheck] = useState(false);
  const [unusual, setUnusual] = useState<Unusual>("unasked");
  const [error, setError] = useState<string | null>(null);
  const [typedId, setTypedId] = useState("");
  const [yes, setYes] = useState("");
  const [busy, setBusy] = useState(false);
  /** A call 1 is on its way: there is no token to confirm with yet. */
  const [asking, setAsking] = useState(confirmOnly);
  const [tries, setTries] = useState(0);
  /** The latest call 1; an older one's answer is dropped. */
  const latest = useRef(0);
  const closed = useClosed();
  /** What the id and the yes were typed under. */
  const read = useRef<AccountIssuedDto | null>(null);
  const key = useRef<HTMLInputElement>(null);
  const form = useRef<HTMLFormElement>(null);

  const compatible = provider === COMPATIBLE;
  const target = (keyless: boolean): Target =>
    confirmOnly
      ? { noKey: keyless }
      : {
          provider,
          ...(compatible ? { baseUrl: url.trim() } : {}),
          noKey: compatible && provider !== card.provider && keyless,
        };

  const show = useCallback((issued: AccountIssuedDto) => {
    // They are typed under one sentence, never for the next one.
    if (read.current === null || !same(issued, read.current)) {
      setTypedId("");
      setYes("");
    }
    read.current = issued;
    setShown(issued);
  }, []);

  /** Call 1; its refusal is shown after an error that is kept, once. */
  const describe = useCallback(
    async (to: Target, checkKey: boolean, keepError: boolean) => {
      latest.current += 1;
      const mine = latest.current;
      setAsking(true);
      if (!keepError) setError(null);
      const answer = await ask(api, waiter, CHANGE_PATH, { id, ...to, checkKey }, closed);
      if (mine !== latest.current) return;
      setAsking(false);
      if (answer.kind === "asked") return show(answer.issued);
      read.current = null;
      setShown(null);
      // Another provider may come next; the server still knows who refused.
      setMustCheck(false);
      setCheck(true);
      const words = dialogWords(answer.error);
      setError((said) => {
        if (said === null) return words;
        return said.includes(words) ? said : `${said} ${words}`;
      });
    },
    [api, waiter, id, show, closed],
  );

  useEffect(() => {
    if (confirmOnly) void describe({ noKey: false }, true, false);
    return () => {
      latest.current += 1;
      waiter.clear();
    };
  }, [confirmOnly, describe, waiter]);

  const second = shown !== null;
  // The second step, and each next try in it, starts at its first field.
  useEffect(() => {
    if (second) form.current?.querySelector<HTMLInputElement>("input.field")?.focus();
  }, [second, tries]);

  // A key typed and not sent is in no closed step or dialog.
  useEffect(() => {
    const field = key.current;
    return () => {
      if (field) field.value = "";
    };
  }, [shown?.key]);

  const ready = second && !busy && !asking && typedId === id && yes === "yes";
  const takesKey = shown?.key === "new";

  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || shown === null) return;
    const sure = unusual === "yes" ? { keyLooksWrongOk: true } : {};
    // The only copy of the key: `confirm` drops it once this has closed.
    const extra = { typedId, yes: true, ...(takesKey ? { key: key.current?.value ?? "", ...sure } : {}) };
    if (key.current) key.current.value = "";
    setBusy(true);
    setError(null);
    // Both were to this key alone; the next one is asked about again.
    setUnusual("unasked");
    setYes("");
    const to = target(noKey);
    const answer = await confirm(api, waiter, CHANGE_PATH, { id, ...to, checkKey: check }, shown, extra, closed);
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
      const refused = answer.error.code === "key-refused";
      if (refused) {
        setMustCheck(true);
        setCheck(true);
      }
      if (answer.error.code === "key-looks-wrong") setUnusual("asked");
      // The token is used up: ask again, for the next try.
      await describe(to, check || refused, true);
    }
    setBusy(false);
    setTries((n) => n + 1);
  };

  const next = (event: FormEvent) => {
    event.preventDefault();
    if (!asking) void describe(target(noKey), check, false);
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
  const keyless = (set: (on: boolean) => void) => (
    <label className="account-check">
      <input type="checkbox" checked={noKey} disabled={busy} onChange={(event) => set(event.target.checked)} />
      This server needs no key
    </label>
  );

  if (!confirmOnly && !second) {
    return (
      <AccountDialog title={`Change ${id}`} onClose={onClose}>
        <form onSubmit={next}>
          <div className="widening-type">
            <label htmlFor={`${base}-provider`}>Provider</label>
            <select
              id={`${base}-provider`}
              className="field"
              value={provider}
              onChange={(event) => setProvider(event.target.value)}
            >
              {PROVIDERS.map(([value, label]) => (
                <option key={value} value={value}>
                  {label}
                </option>
              ))}
            </select>
          </div>
          {compatible && <TypedField id={`${base}-url`} label="Server URL" value={url} set={setUrl} />}
          {/* The same provider keeps its key, or its having none. */}
          {compatible && provider !== card.provider && keyless(setNoKey)}
          {refusal}
          <div className="widening-actions">
            {cancel}
            <button type="submit" className="button-primary" disabled={asking}>
              Continue
            </button>
          </div>
        </form>
      </AccountDialog>
    );
  }

  return (
    <AccountDialog title={`${confirmOnly ? "Confirm" : "Change"} ${id}`} onClose={onClose}>
      <form ref={form} onSubmit={(event) => void send(event)}>
        <div aria-live="polite">
          {shown?.from !== undefined && <p className="account-host">Now: {shown.from}</p>}
          {shown?.to !== undefined && <p className="account-host">After this: {shown.to}</p>}
          {shown?.hostWords !== undefined && <p className="account-fact">{shown.hostWords}</p>}
          <p className="widening-words">{shown?.sentence ?? (error === null ? "Checking this Account…" : "")}</p>
        </div>
        {confirmOnly &&
          card.provider === COMPATIBLE &&
          card.onThisMac &&
          keyless((on) => {
            setNoKey(on);
            void describe(target(on), check, false);
          })}
        {takesKey && (
          <KeyFields
            id={`${base}-key`}
            label="New key"
            field={key}
            check={{
              on: check,
              disabled: mustCheck || busy,
              set: (on) => {
                setCheck(on);
                void describe(target(noKey), on, false);
              },
            }}
            unusual={unusual}
            setUnusual={setUnusual}
          />
        )}
        {second && (
          <>
            <TypedField id={`${base}-id`} label={`Type ${id} to confirm`} value={typedId} set={setTypedId} />
            <TypedField
              id={`${base}-yes`}
              label={`Type yes to ${confirmOnly ? "confirm" : "change"} it`}
              value={yes}
              set={setYes}
            />
          </>
        )}
        {refusal}
        <div className="widening-actions">
          {cancel}
          <button type="submit" className="button-primary" disabled={!ready}>
            {confirmOnly ? "Confirm" : "Change"}
          </button>
        </div>
      </form>
    </AccountDialog>
  );
}
