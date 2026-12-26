// Story 5.5a (mockups/key-models-doctor-history.html §1; EXPERIENCE "Account
// card", "Local server: no model loaded"): Models & Costs › Accounts. One card
// for each Account and for each model server this Mac may run: its state,
// where its calls go, its masked key, its models and who uses it. The servers
// are asked when the page opens, when Check again is pressed and after a
// change or a refused key replacement, never on a timer. A keyless server the
// person added is asked by a call of its own (story 5.24), so a slow one holds
// up no other card, and only when the page opens, after a change made here and
// by its own Check again: never because the config moved.
import { useCallback, useEffect, useRef, useState } from "react";
import { AddDialog } from "../accounts/AddDialog";
import { ACCOUNTS_PATH, errorWords, healthPath } from "../accounts/calls";
import { ChangeDialog } from "../accounts/ChangeDialog";
import { MigrateDialog } from "../accounts/MigrateDialog";
import { RemoveDialog } from "../accounts/RemoveDialog";
import { ReplaceDialog } from "../accounts/ReplaceDialog";
import type { Api } from "../api/client";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountsDto } from "../api/generated/AccountsDto";
import type { TokenWaiter } from "../confirm/confirm";
import "../accounts/accounts.css";
import "../confirm/confirm.css";

/** The card's buttons, as the server names them (`AccountCardDto.action`). */
const CHECK_AGAIN = "Check again";
const FINISH = "Finish removing";
const CONFIRM = "Confirm…";
/** The state of a card whose server was not asked yet. */
const CHECKING = "checking";
const NOT_ASKED = "Whether the server is running is not known. Check again asks it.";

/** The latest question to a keyless server, at `at`; under way until `answer`. */
interface Question {
  at: string;
  answer?: Pick<AccountCardDto, "state" | "words">;
}

const addressOf = (card: AccountCardDto) => JSON.stringify([card.provider, card.baseUrl]);

const STATE_WORDS: Record<string, string> = {
  ready: "Ready",
  [CHECKING]: "Checking…",
  "no-model": "No model",
  "not-running": "Not running",
  "key-missing": "Key missing",
  "key-refused": "Key refused",
  "not-confirmed": "Not confirmed",
  unfinished: "Removal unfinished",
  "not-in-file": "Not in the Accounts file",
  unknown: "Not known",
};

type Open =
  | { kind: "add" }
  | { kind: "remove" | "replace" | "change" | "confirm"; card: AccountCardDto }
  | { kind: "migrate"; rollback: boolean };

interface AccountCardProps {
  card: AccountCardDto;
  onAction(): void;
  onChange(): void;
  onRemove(): void;
}

/** A card whose removal is unfinished is confirmed again, not moved (5.5b). */
const confirmsAgain = (card: AccountCardDto) => card.action === FINISH;

function AccountCard({ card, onAction, onChange, onRemove }: AccountCardProps) {
  // A server this Mac runs is not in the Accounts file: nothing to remove.
  const removable = !card.builtIn && card.action !== FINISH;
  return (
    <li className="account-card">
      <div className="account-line">
        <span className="account-dot" data-state={card.state} aria-hidden="true" />
        <span className="account-name">{card.name}</span>
        {card.name !== card.id && !card.builtIn && <code>{card.id}</code>}
        {card.onThisMac && <span className="account-badge">On this Mac</span>}
        <span className="account-fact">{STATE_WORDS[card.state] ?? card.state}</span>
      </div>
      {card.host !== "" && <p className="account-fact">Calls go to {card.host}</p>}
      {card.key !== null && (
        <p className="account-fact">
          Key <span className="account-key">{card.key}</span>
        </p>
      )}
      {card.words !== null && (
        <p className="account-words" data-state={card.state}>
          {card.words}
        </p>
      )}
      {card.models.length > 0 && <p className="account-fact">Models: {card.models.join(", ")}</p>}
      {card.usedBy.length > 0 && (
        <p className="account-fact">Used by {card.usedBy.map((use) => use.place).join(", ")}</p>
      )}
      <div className="account-actions">
        {card.action !== null && (
          <button type="button" className="button-secondary" onClick={onAction}>
            {card.action}
          </button>
        )}
        {card.canChange && (
          <button type="button" className="button-secondary" onClick={onChange}>
            {confirmsAgain(card) ? CONFIRM : "Change…"}
          </button>
        )}
        {removable && (
          <button type="button" className="button-secondary" onClick={onRemove}>
            Remove
          </button>
        )}
      </div>
    </li>
  );
}

export interface AccountsPageProps {
  api: Api;
  waiter: TokenWaiter;
  /** The cards are read again when it moves: the config did. */
  revision?: string;
  /** Something here may hold the project, or end a hold (story 5.5b). */
  onHold?(): void;
}

export function AccountsPage({ api, waiter, revision = "", onHold }: AccountsPageProps) {
  const [page, setPage] = useState<AccountsDto | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState("");
  const [open, setOpen] = useState<Open | null>(null);
  const showing = useRef(open);
  showing.current = open;
  const add = useRef<HTMLButtonElement>(null);
  /** A finished removal took its card's button away: focus goes to Add. */
  const toAdd = useRef(false);
  const latest = useRef(0);
  /** The questions to the servers of the cards shown now, by Account id. */
  const questions = useRef(new Map<string, Question>());
  /** The next read that lands asks the servers: the page opened, or a change
      was made here. A read that overtakes it takes this over. */
  const owed = useRef(true);

  /** Asks the server of a keyless Account, unless it is being asked. */
  const check = useCallback(
    async (asked: AccountCardDto) => {
      const { id } = asked;
      const last = questions.current.get(id);
      if (last && !last.answer) return;
      const question: Question = { at: addressOf(asked) };
      questions.current.set(id, question);
      const become = (next: (card: AccountCardDto) => AccountCardDto) =>
        setPage((now) => now && { ...now, cards: now.cards.map((card) => (card.id === id ? next(card) : card)) });
      become((card) => ({ ...card, state: CHECKING, words: null }));
      const answer = await api.get<AccountCardDto>(healthPath(id));
      // A read that landed since dropped the question.
      if (questions.current.get(id) !== question) return;
      if (answer.ok && answer.data.action === CHECK_AGAIN) {
        const { state, words } = answer.data;
        const at = addressOf(answer.data);
        // The rest of the card may be of a later read than the question,
        // unless its address was changed elsewhere since.
        become((card) => (at === question.at ? { ...card, state, words } : answer.data));
        questions.current.set(id, { at, answer: { state, words } });
        return;
      }
      // Its server was not asked: nothing to keep.
      questions.current.delete(id);
      become((card) => (answer.ok ? answer.data : { ...card, state: "unknown", words: errorWords(answer.error) }));
    },
    [api],
  );

  const read = useCallback(async () => {
    latest.current += 1;
    const mine = latest.current;
    const answer = await api.get<AccountsDto>(ACCOUNTS_PATH);
    if (mine !== latest.current) return;
    setError(answer.ok ? answer.data.problem : errorWords(answer.error));
    if (!answer.ok) return;
    if (answer.data.problem !== null) {
      // It holds none of the Accounts: what is owed and kept waits for them.
      setPage(answer.data);
      return;
    }
    const asks = owed.current;
    owed.current = false;
    const toAsk = answer.data.cards.filter((card) => card.state === CHECKING);
    const kept = new Map<string, Question>();
    for (const card of toAsk) {
      const question = questions.current.get(card.id);
      if (question?.at === addressOf(card)) kept.set(card.id, question);
    }
    questions.current = kept;
    const shown = (card: AccountCardDto): AccountCardDto => {
      if (asks || card.state !== CHECKING) return card;
      const question = kept.get(card.id);
      return question ? { ...card, ...question.answer } : { ...card, state: "unknown", words: NOT_ASKED };
    };
    setPage({ ...answer.data, cards: answer.data.cards.map(shown) });
    if (asks) for (const card of toAsk) void check(card);
  }, [api, check]);

  /** After a change made here: the servers are asked again. */
  const readAndAsk = () => {
    owed.current = true;
    void read();
  };

  useEffect(() => {
    void read();
    return () => {
      latest.current += 1;
    };
  }, [read, revision]);

  // After the dialog's own clean-up, which gives focus to its opener.
  useEffect(() => {
    if (open !== null || !toAdd.current) return;
    toAdd.current = false;
    add.current?.focus();
  }, [open]);

  const close = useCallback(() => setOpen(null), []);
  /** `from` is the dialog that asked: another one opened since stays. */
  const done = (from: Open) => (answer: AccountDoneDto) => {
    // After these the button that was pressed is still there, and gets it.
    const stays = from.kind === "replace" || from.kind === "change";
    if (showing.current === from && !stays) toAdd.current = true;
    setOpen((now) => (now === from ? null : now));
    setNote(answer.models.length > 0 ? `${answer.words} Models: ${answer.models.join(", ")}.` : answer.words);
    readAndAsk();
    onHold?.();
  };
  /** One cut short changed the card. The page says why once `from` is closed. */
  const refused = (from: Open) => (words: string) => {
    if (showing.current !== from) setNote(words);
    readAndAsk();
    onHold?.();
  };

  const start = (next: Open) => {
    setNote("");
    setOpen(next);
  };
  const act = (card: AccountCardDto) => {
    if (card.action === CHECK_AGAIN) void (card.builtIn ? read() : check(card));
    else if (card.action === FINISH) setOpen({ kind: "remove", card });
    else start({ kind: card.action === CONFIRM ? "confirm" : "replace", card });
  };
  const offer = page?.migrate ?? null;

  return (
    <section aria-labelledby="models-title">
      <h1 id="models-title" className="page-title">
        Models &amp; Costs
      </h1>
      <div className="accounts-head">
        <h2 id="accounts-heading" className="accounts-heading">
          Accounts
        </h2>
        <button
          ref={add}
          type="button"
          className="button-secondary"
          onClick={() => {
            setNote("");
            setOpen({ kind: "add" });
          }}
        >
          Add Account
        </button>
      </div>
      <p className="hold-note" role="status">
        {note}
      </p>
      {error !== null && (
        <p className="widening-refusal" role="alert">
          {error}
        </p>
      )}
      {offer !== null && (
        <div className="account-card account-offer">
          <p className="account-words">{offer.words}</p>
          <div className="account-actions">
            <button
              type="button"
              className="button-secondary"
              onClick={() => start({ kind: "migrate", rollback: offer.rollback })}
            >
              {offer.rollback ? "Put the old file back…" : "Migrate…"}
            </button>
          </div>
        </div>
      )}
      {page === null && error === null && <p className="hold-note">Reading this Mac's Accounts…</p>}
      {page !== null && (
        <ul className="accounts-list" aria-labelledby="accounts-heading">
          {page.cards.map((card) => (
            <AccountCard
              key={card.id}
              card={card}
              onAction={() => act(card)}
              onChange={() => start({ kind: confirmsAgain(card) ? "confirm" : "change", card })}
              onRemove={() => start({ kind: "remove", card })}
            />
          ))}
        </ul>
      )}
      <div className="accounts-facts">
        {page?.pricesUpdated && <p className="account-fact">Prices from prices.yaml, updated {page.pricesUpdated}</p>}
        {page?.defaultModel && <p className="account-fact">Company default model: {page.defaultModel}</p>}
      </div>
      {open?.kind === "add" && <AddDialog api={api} waiter={waiter} onClose={close} onDone={done(open)} />}
      {open?.kind === "remove" && (
        <RemoveDialog api={api} waiter={waiter} card={open.card} onClose={close} onDone={done(open)} />
      )}
      {open?.kind === "replace" && (
        <ReplaceDialog
          api={api}
          waiter={waiter}
          card={open.card}
          onClose={close}
          onDone={done(open)}
          onRefused={refused(open)}
        />
      )}
      {(open?.kind === "change" || open?.kind === "confirm") && (
        <ChangeDialog
          api={api}
          waiter={waiter}
          card={open.card}
          confirmOnly={open.kind === "confirm"}
          onClose={close}
          onDone={done(open)}
          onRefused={refused(open)}
        />
      )}
      {open?.kind === "migrate" && (
        <MigrateDialog
          api={api}
          waiter={waiter}
          rollback={open.rollback}
          onClose={close}
          onDone={done(open)}
          onRefused={refused(open)}
        />
      )}
    </section>
  );
}
