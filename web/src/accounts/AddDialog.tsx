// Story 5.5a (EXPERIENCE "Account card"; AD-12, AD-15): Add an Account. First
// what it is; the server answers with where its calls go and the sentence to
// confirm. Then its key, typed into a password field that React never holds:
// it is read once when Add is pressed and emptied at once, so it is in no
// state, no error and no closed dialog. The Account's id is typed to confirm.
// The token is also for whether a new key is checked, so turning the check on
// or off asks again. No provider is chosen for the person (RULE-20), except
// OpenAI-compatible when what they pressed names it (story 5.31).
import { type FormEvent, type RefObject, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountIssuedDto } from "../api/generated/AccountIssuedDto";
import type { AddAccountBody } from "../api/generated/AddAccountBody";
import type { TokenWaiter } from "../confirm/confirm";
import { AccountDialog, useClosed } from "./AccountDialog";
import { ADD_PATH, ask, CHANGED, confirm, dialogWords, same } from "./calls";
import { KeyFields, type Unusual } from "./KeyFields";

const COMPATIBLE = "openai-compatible";
const OLLAMA = "ollama";
const PROVIDERS: Array<[string, string]> = [
  ["anthropic", "Anthropic"],
  ["openai", "OpenAI"],
  [COMPATIBLE, "OpenAI-compatible"],
  // The Ollama on its usual port has a card of its own already.
  [OLLAMA, "Ollama on another port"],
];

/** The one provider the dialog may open with: never a named, paid one (RULE-20). */
export type StartProvider = typeof COMPATIBLE;

export interface AddDialogProps {
  api: Api;
  waiter: TokenWaiter;
  /** Chosen when the dialog opens, with the focus in its address; none without it. */
  startProvider?: StartProvider;
  onClose(): void;
  onDone(done: AccountDoneDto): void;
}

export function AddDialog({ api, waiter, startProvider, onClose, onDone }: AddDialogProps) {
  const base = `add-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const [provider, setProvider] = useState<string>(startProvider ?? "");
  const [id, setId] = useState("");
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [noKey, setNoKey] = useState(false);
  /** What call 1 said; the dialog's second step while it is there. */
  const [shown, setShown] = useState<AccountIssuedDto | null>(null);
  const [check, setCheck] = useState(true);
  /** The provider refused a key here: the check is no longer a choice. */
  const [mustCheck, setMustCheck] = useState(false);
  const [unusual, setUnusual] = useState<Unusual>("unasked");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  /** A call 1 is on its way: there is no token to confirm with yet. */
  const [asking, setAsking] = useState(false);
  const [typedId, setTypedId] = useState("");
  /** The latest call 1; an older one's answer is dropped. */
  const latest = useRef(0);
  const address = useRef<HTMLInputElement>(null);
  const key = useRef<HTMLInputElement>(null);
  const typed = useRef<HTMLInputElement>(null);
  const add = useRef<HTMLButtonElement>(null);
  const closed = useClosed();
  useEffect(() => () => waiter.clear(), [waiter]);
  // The address is there from the start only with a provider that has one.
  useEffect(() => address.current?.focus(), []);

  const second = shown !== null;
  const [tries, setTries] = useState(0);
  // The second step starts at the key, or with none to type at the id, or at
  // Add once that is typed; so does each next try, when Add is enabled again.
  useEffect(() => {
    if (second) (key.current ?? (add.current?.disabled ? typed.current : add.current))?.focus();
  }, [second, tries]);

  const compatible = provider === COMPATIBLE;
  const takesUrl = compatible || provider === OLLAMA;
  const takesKey = shown?.key === "new" || shown?.key === "same-as-stored";
  const ready = !busy && !asking && typedId === id;
  // The key field is emptied when it goes, with the dialog or before it.
  useEffect(() => {
    const field = key.current;
    return () => {
      if (field) field.value = "";
    };
  }, [takesKey]);

  const body = (checkKey: boolean): AddAccountBody => ({
    id,
    provider,
    checkKey,
    noKey: provider === OLLAMA || (compatible && noKey),
    ...(name.trim() === "" ? {} : { name: name.trim() }),
    ...(takesUrl ? { baseUrl: url.trim() } : {}),
  });

  const show = (issued: AccountIssuedDto) => {
    // An id is typed under one sentence, never for the next one.
    if (shown === null || !same(issued, shown)) setTypedId("");
    setShown(issued);
  };

  /** Call 1; its refusal is shown only when there is nothing else to say. */
  const describe = async (checkKey: boolean, keepError: boolean) => {
    latest.current += 1;
    const mine = latest.current;
    setAsking(true);
    if (!keepError) setError(null);
    const answer = await ask(api, waiter, ADD_PATH, body(checkKey), closed);
    if (closed.aborted || mine !== latest.current) return;
    setAsking(false);
    if (answer.kind === "asked") return show(answer.issued);
    setShown(null);
    // Another provider may come next; the server still knows who refused.
    setMustCheck(false);
    setCheck(true);
    if (!keepError) setError(dialogWords(answer.error));
  };

  const next = (event: FormEvent) => {
    event.preventDefault();
    if (!asking) void describe(check, false);
  };

  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || shown === null) return;
    const extra: Partial<AddAccountBody> = { typedId };
    if (takesKey) extra.key = key.current?.value ?? "";
    if (takesKey && unusual === "yes") extra.keyLooksWrongOk = true;
    if (key.current) key.current.value = "";
    setBusy(true);
    setError(null);
    // The yes was to this key alone; the next one is asked about again.
    setUnusual("unasked");
    const answer = await confirm(api, waiter, ADD_PATH, body(check), shown, extra, closed);
    // Done even when the dialog was closed meanwhile: the page says so.
    if (answer.kind === "done") return onDone(answer.done);
    if (closed.aborted || answer.kind === "closed") return;
    if (answer.kind === "changed") {
      show(answer.issued);
      setError(CHANGED);
    } else {
      setError(dialogWords(answer.error));
      const refused = answer.error.code === "key-refused";
      if (refused) {
        setMustCheck(true);
        setCheck(true);
      }
      if (answer.error.code === "key-looks-wrong") setUnusual("asked");
      // The token is used up: ask again, for the next try.
      await describe(check || refused, true);
    }
    if (!closed.aborted) {
      setBusy(false);
      setTries((n) => n + 1);
    }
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
  const text = (
    label: string,
    field: string,
    value: string,
    set: (value: string) => void,
    ref?: RefObject<HTMLInputElement | null>,
  ) => (
    <div className="widening-type">
      <label htmlFor={`${base}-${field}`}>{label}</label>
      <input
        id={`${base}-${field}`}
        ref={ref}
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
    <AccountDialog title="Add an Account" onClose={onClose}>
      {shown === null ? (
        <form onSubmit={next}>
          <p className="widening-lead">
            An Account is optional: everything works with a model on this Mac. Its key goes to this Mac's Keychain.
          </p>
          <div className="widening-type">
            <label htmlFor={`${base}-provider`}>Provider</label>
            <select
              id={`${base}-provider`}
              className="field"
              value={provider}
              onChange={(event) => setProvider(event.target.value)}
            >
              <option value="" disabled>
                Choose a provider
              </option>
              {PROVIDERS.map(([value, label]) => (
                <option key={value} value={value}>
                  {label}
                </option>
              ))}
            </select>
          </div>
          {text("Id", "id", id, setId)}
          {text("Name (optional)", "name", name, setName)}
          {takesUrl && text("Server URL", "url", url, setUrl, address)}
          {compatible && (
            <label className="account-check">
              <input type="checkbox" checked={noKey} onChange={(event) => setNoKey(event.target.checked)} />
              This server needs no key
            </label>
          )}
          {refusal}
          <div className="widening-actions">
            {cancel}
            <button type="submit" className="button-primary" disabled={asking || provider === "" || id === ""}>
              Continue
            </button>
          </div>
        </form>
      ) : (
        <form onSubmit={(event) => void send(event)}>
          <p className="account-host">{shown.hostWords}</p>
          <p className="widening-words">{shown.sentence}</p>
          {takesKey && (
            <KeyFields
              id={`${base}-key`}
              label="Key"
              field={key}
              // A key the Keychain already holds is compared, never sent.
              check={
                shown.key !== "new"
                  ? null
                  : {
                      on: check,
                      disabled: mustCheck || busy,
                      set: (on) => {
                        setCheck(on);
                        void describe(on, false);
                      },
                    }
              }
              unusual={unusual}
              setUnusual={setUnusual}
            />
          )}
          {text(`Type ${id} to confirm`, "typed", typedId, setTypedId, typed)}
          {refusal}
          <div className="widening-actions">
            {cancel}
            <button ref={add} type="submit" className="button-primary" disabled={!ready}>
              Add
            </button>
          </div>
        </form>
      )}
    </AccountDialog>
  );
}
