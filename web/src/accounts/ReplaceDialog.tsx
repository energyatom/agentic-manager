// Story 5.21 (EXPERIENCE "Account card", Replace key…; AD-15 *Key
// replacement*): replace an Account's stored key. The server says where its
// calls go and what is done; the new key is typed into a field React never
// holds, read once when Replace key is pressed and emptied at once. The
// Account's id and a yes are typed to confirm. The token is also for whether
// the key is checked, so turning the check on or off asks again.
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountIssuedDto } from "../api/generated/AccountIssuedDto";
import { UNREACHABLE } from "../api/session";
import type { TokenWaiter } from "../confirm/confirm";
import { AccountDialog, useClosed } from "./AccountDialog";
import { ask, CHANGED, confirm, dialogWords, REPLACE_PATH, same } from "./calls";
import { KeyFields, TypedField, type Unusual } from "./KeyFields";

export interface ReplaceDialogProps {
  api: Api;
  waiter: TokenWaiter;
  card: AccountCardDto;
  onClose(): void;
  onDone(done: AccountDoneDto): void;
  /**
   * What was confirmed was refused; also called once the dialog is closed,
   * and then for something that changed too.
   */
  onRefused(words: string): void;
}

/** Added when the connection was lost: the server may have gone on alone. */
const MAYBE_DONE =
  "The key may already have been replaced, or the old one deleted: the card shows how it is once this page is loaded again.";

export function ReplaceDialog({ api, waiter, card, onClose, onDone, onRefused }: ReplaceDialogProps) {
  const { id } = card;
  const base = `replace-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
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
  const [asking, setAsking] = useState(true);
  const [tries, setTries] = useState(0);
  /** The latest call 1; an older one's answer is dropped. */
  const latest = useRef(0);
  const closed = useClosed();
  /** What the id and the yes were typed under. */
  const read = useRef<AccountIssuedDto | null>(null);
  const key = useRef<HTMLInputElement>(null);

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
    async (checkKey: boolean, keepError: boolean) => {
      latest.current += 1;
      const mine = latest.current;
      setAsking(true);
      if (!keepError) setError(null);
      const answer = await ask(api, waiter, REPLACE_PATH, { id, checkKey }, closed);
      if (mine !== latest.current) return;
      setAsking(false);
      if (answer.kind === "asked") return show(answer.issued);
      read.current = null;
      setShown(null);
      const words = dialogWords(answer.error);
      setError((said) => {
        if (said === null) return words;
        return said.includes(words) ? said : `${said} ${words}`;
      });
    },
    [api, waiter, id, show, closed],
  );

  useEffect(() => {
    const field = key.current;
    void describe(true, false);
    return () => {
      latest.current += 1;
      waiter.clear();
      if (field) field.value = "";
    };
  }, [describe, waiter]);

  // Each next try starts at the emptied key.
  useEffect(() => {
    if (tries > 0) key.current?.focus();
  }, [tries]);

  const ready = shown !== null && !busy && !asking && typedId === id && yes === "yes";

  const send = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready || shown === null) return;
    const sure = unusual === "yes" ? { keyLooksWrongOk: true } : {};
    const extra = { typedId, yes: true, key: key.current?.value ?? "", ...sure };
    if (key.current) key.current.value = "";
    setBusy(true);
    setError(null);
    // Both were to this key alone; the next one is asked about again.
    setUnusual("unasked");
    setYes("");
    const answer = await confirm(api, waiter, REPLACE_PATH, { id, checkKey: check }, shown, extra, closed);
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
      await describe(check || refused, true);
    }
    setBusy(false);
    setTries((n) => n + 1);
  };

  return (
    <AccountDialog title={`Replace the key of ${id}`} onClose={onClose}>
      <form onSubmit={(event) => void send(event)}>
        <div aria-live="polite">
          {shown !== null && <p className="account-host">{shown.hostWords}</p>}
          <p className="widening-words">{shown?.sentence ?? (error === null ? "Checking this Account…" : "")}</p>
        </div>
        <KeyFields
          id={`${base}-key`}
          label="New key"
          field={key}
          check={{
            on: check,
            disabled: mustCheck || busy,
            set: (on) => {
              setCheck(on);
              void describe(on, false);
            },
          }}
          unusual={unusual}
          setUnusual={setUnusual}
        />
        <TypedField id={`${base}-id`} label={`Type ${id} to confirm`} value={typedId} set={setTypedId} />
        <TypedField id={`${base}-yes`} label="Type yes to replace it" value={yes} set={setYes} />
        {error !== null && (
          <p className="widening-refusal" role="alert">
            {error}
          </p>
        )}
        <div className="widening-actions">
          <button type="button" className="button-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="button-primary" disabled={!ready}>
            Replace key
          </button>
        </div>
      </form>
    </AccountDialog>
  );
}
