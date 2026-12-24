// Story 5.5a (EXPERIENCE "Account card"; AD-12, AD-15): Add an Account. First
// what it is; the server answers with where its calls go and the sentence to
// confirm. Then its key, typed into a password field that React never holds:
// it is read once when Add is pressed and emptied at once, so it is in no
// state, no error and no closed dialog. No provider is chosen for the person
// (RULE-20).
import { type FormEvent, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountIssuedDto } from "../api/generated/AccountIssuedDto";
import type { AddAccountBody } from "../api/generated/AddAccountBody";
import type { TokenWaiter } from "../confirm/confirm";
import { AccountDialog } from "./AccountDialog";
import { ADD_PATH, ask, CHANGED, confirm, errorWords } from "./calls";

const COMPATIBLE = "openai-compatible";
const OLLAMA = "ollama";
const PROVIDERS: Array<[string, string]> = [
  ["anthropic", "Anthropic"],
  ["openai", "OpenAI"],
  [COMPATIBLE, "OpenAI-compatible"],
  // The Ollama on its usual port has a card of its own already.
  [OLLAMA, "Ollama on another port"],
];

export interface AddDialogProps {
  api: Api;
  waiter: TokenWaiter;
  onClose(): void;
  onDone(done: AccountDoneDto): void;
}

export function AddDialog({ api, waiter, onClose, onDone }: AddDialogProps) {
  const base = `add-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const [provider, setProvider] = useState("");
  const [id, setId] = useState("");
  const [name, setName] = useState("");
  const [url, setUrl] = useState("");
  const [noKey, setNoKey] = useState(false);
  /** What call 1 said; the dialog's second step while it is there. */
  const [shown, setShown] = useState<AccountIssuedDto | null>(null);
  const [check, setCheck] = useState(true);
  /** The provider refused a key here: the check is no longer a choice. */
  const [mustCheck, setMustCheck] = useState(false);
  const [unusual, setUnusual] = useState<"unasked" | "asked" | "yes">("unasked");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const key = useRef<HTMLInputElement>(null);
  const add = useRef<HTMLButtonElement>(null);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      waiter.clear();
    };
  }, [waiter]);

  const second = shown !== null;
  const [tries, setTries] = useState(0);
  // The second step starts at the key, or at Add when there is none to type;
  // so does each next try, once Add is enabled again.
  useEffect(() => {
    if (second) (key.current ?? add.current)?.focus();
  }, [second, tries]);

  const compatible = provider === COMPATIBLE;
  const takesUrl = compatible || provider === OLLAMA;
  const takesKey = shown?.key === "new" || shown?.key === "same-as-stored";

  const body = (): AddAccountBody => ({
    id,
    provider,
    noKey: provider === OLLAMA || (compatible && noKey),
    ...(name.trim() === "" ? {} : { name: name.trim() }),
    ...(takesUrl ? { baseUrl: url.trim() } : {}),
  });

  /** Call 1; its refusal is shown only when there is nothing else to say. */
  const describe = async (keepError: boolean) => {
    const answer = await ask(api, waiter, ADD_PATH, body());
    if (!live.current) return;
    if (answer.kind === "asked") setShown(answer.issued);
    else if (answer.kind === "done") onDone(answer.done);
    else {
      setShown(null);
      // Another provider may come next; the server still knows who refused.
      setMustCheck(false);
      if (!keepError) setError(errorWords(answer.error));
    }
  };

  const next = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    await describe(false);
    if (live.current) setBusy(false);
  };

  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || shown === null) return;
    const typed = key.current?.value;
    if (key.current) key.current.value = "";
    setBusy(true);
    setError(null);
    const extra = takesKey
      ? { key: typed ?? "", checkKey: check || mustCheck, ...(unusual === "yes" ? { keyLooksWrongOk: true } : {}) }
      : {};
    // The yes was to this key alone; the next one is asked about again.
    setUnusual("unasked");
    const answer = await confirm(api, waiter, ADD_PATH, body(), shown, extra);
    // Done even when the dialog was closed meanwhile: the page says so.
    if (answer.kind === "done") return onDone(answer.done);
    if (!live.current) return;
    if (answer.kind === "changed") {
      setShown(answer.issued);
      setError(CHANGED);
    } else {
      setError(errorWords(answer.error));
      if (answer.error.code === "key-refused") setMustCheck(true);
      if (answer.error.code === "key-looks-wrong") setUnusual("asked");
      // The token is used up: ask again, for the next try.
      await describe(true);
    }
    if (live.current) {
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
  const text = (label: string, field: string, value: string, set: (value: string) => void) => (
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
    <AccountDialog title="Add an Account" onClose={onClose}>
      {shown === null ? (
        <form onSubmit={(event) => void next(event)}>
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
          {takesUrl && text("Server URL", "url", url, setUrl)}
          {compatible && (
            <label className="account-check">
              <input type="checkbox" checked={noKey} onChange={(event) => setNoKey(event.target.checked)} />
              This server needs no key
            </label>
          )}
          {refusal}
          <div className="widening-actions">
            {cancel}
            <button type="submit" className="button-primary" disabled={busy || provider === "" || id === ""}>
              Continue
            </button>
          </div>
        </form>
      ) : (
        <form onSubmit={(event) => void send(event)}>
          <p className="account-host">{shown.hostWords}</p>
          <p className="widening-words">{shown.sentence}</p>
          {takesKey && (
            <>
              <div className="widening-type">
                <label htmlFor={`${base}-key`}>Key</label>
                <input id={`${base}-key`} ref={key} className="field" type="password" autoComplete="off" spellCheck={false} />
              </div>
              <label className="account-check">
                <input
                  type="checkbox"
                  checked={check || mustCheck}
                  disabled={mustCheck}
                  onChange={(event) => setCheck(event.target.checked)}
                />
                Check the key with the provider
              </label>
              {unusual !== "unasked" && (
                <label className="account-check">
                  <input
                    type="checkbox"
                    checked={unusual === "yes"}
                    onChange={(event) => setUnusual(event.target.checked ? "yes" : "asked")}
                  />
                  This key is right, although it looks unusual
                </label>
              )}
            </>
          )}
          {refusal}
          <div className="widening-actions">
            {cancel}
            <button ref={add} type="submit" className="button-primary" disabled={busy}>
              Add
            </button>
          </div>
        </form>
      )}
    </AccountDialog>
  );
}
