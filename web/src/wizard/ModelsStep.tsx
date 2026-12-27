// Story 5.16 (EXPERIENCE "Wizard: built in, no key needed", "Wizard: no local
// server found", "Local server: no model loaded"; RULE-20): step 2 of the
// first-run wizard leads to one working model, one on this Mac first. The
// server is asked again every few seconds only while no model works and no
// dialog is open. Detect again also moves on by itself once a model is there;
// one the page finds without it only turns Continue on. A key is optional,
// behind one closed row, and typed only into the Accounts' own dialog.
//
// A keyless server the person added is listed unasked, so each look asks it by
// a call of its own (story 5.24): it works once it answers so, and a slow one
// holds up no other card.
//
// A card's own words from the server may name other tools of the app, so this
// step says each state in its own words.
import { type KeyboardEvent, useCallback, useEffect, useRef, useState } from "react";
import { AddDialog, type StartProvider } from "../accounts/AddDialog";
import { ACCOUNTS_PATH, healthPath } from "../accounts/calls";
import type { Api } from "../api/client";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountsDto } from "../api/generated/AccountsDto";
import type { BuiltInDto } from "../api/generated/BuiltInDto";
import type { ProjectStatusDto } from "../api/generated/ProjectStatusDto";
import type { WizardStepBody } from "../api/generated/WizardStepBody";
import type { TokenWaiter } from "../confirm/confirm";
import { wizardWords } from "./words";
import "../accounts/accounts.css";

export const COMPLETE_PATH = "/api/v1/wizard/complete";
/** How often the models are looked for while none works. */
export const LOOK_AGAIN_MS = 4000;

/** The two free apps, their cards' ids and their own download pages. */
const LM_STUDIO = { id: "local-lmstudio", name: "LM Studio", host: "lmstudio.ai", page: "https://lmstudio.ai" };
const OLLAMA = { id: "local-ollama", name: "Ollama", host: "ollama.com", page: "https://ollama.com" };
const APPS = [LM_STUDIO, OLLAMA];

const works = (card: AccountCardDto) => card.state === "ready";
/** A keyless server that was not asked yet. */
const unasked = (card: AccountCardDto) => card.state === "checking";
/** An unasked card as it last answered, until it answers again. Never as
    ready: that is not known now. */
function asBefore(card: AccountCardDto, before: AccountCardDto[] | null): AccountCardDto {
  const last = before?.find((b) => b.id === card.id && b.provider === card.provider && b.baseUrl === card.baseUrl);
  return unasked(card) && last && !works(last) ? { ...card, state: last.state } : card;
}
/** One of the two apps, not started or not there: nothing to show. */
const absent = (card: AccountCardDto) =>
  card.state === "not-running" && APPS.some((app) => app.id === card.id);

/** What a card that does not work says. */
function sentence(card: AccountCardDto): string {
  switch (card.state) {
    case "checking":
      return "Checking…";
    case "not-confirmed":
      return "Nobody confirmed where its calls go. You can do that later in Models & Costs.";
    case "no-model":
      if (card.id === LM_STUDIO.id) {
        return "LM Studio is running, but no model is loaded. Load one in LM Studio, then Check again.";
      }
      if (card.id === OLLAMA.id) {
        return "Ollama is running, but no model is there yet. Get one in Ollama, then Check again.";
      }
      return "It is running, but no model is loaded. Load one there, then Check again.";
    case "not-running":
      return "It is not answering. Start it, then Check again.";
    case "key-missing":
      return "Its key is not in this Mac's Keychain. You can replace it later in Models & Costs.";
    case "key-refused":
      return "Its key was refused. You can replace it later in Models & Costs.";
    case "unfinished":
      return "It was being removed. You can finish that later in Models & Costs.";
    case "not-in-file":
      return "It is no longer in this Mac's Accounts file.";
    default:
      return "It could not be checked.";
  }
}

function ModelCard({ card }: { card: AccountCardDto }) {
  return (
    <li className="account-card">
      <div className="account-line">
        <span className="account-dot" data-state={card.state} aria-hidden="true" />
        <span className="account-name">{card.name}</span>
        {card.onThisMac && <span className="account-badge">On this Mac</span>}
        {works(card) && <span className="account-fact">Ready</span>}
      </div>
      {!works(card) && (
        <p className="account-words" data-state={card.state}>
          {sentence(card)}
        </p>
      )}
      {card.models.length > 0 && <p className="account-fact">Models: {card.models.join(", ")}</p>}
    </li>
  );
}

function GetApp({ onDetect }: { onDetect(): void }) {
  return (
    <section className="wizard-well" aria-label="Get a free local model app">
      <p className="wizard-lead">No model server found on this Mac.</p>
      <p>Get a free local model app, or add a key.</p>
      <ol className="wizard-path-steps">
        <li>
          <span className="wizard-apps">
            {APPS.map((app) => (
              <span key={app.id} className="wizard-app">
                <a
                  className="button-secondary wizard-link"
                  href={app.page}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  Get {app.name}
                </a>
                <span className="account-fact">opens {app.host}</span>
              </span>
            ))}
          </span>
        </li>
        <li>Open it and load a model.</li>
        <li>
          Come back and press{" "}
          <button type="button" className="button-secondary" onClick={onDetect}>
            Detect again
          </button>
        </li>
      </ol>
    </section>
  );
}

function BuiltIn({ items }: { items: BuiltInDto[] }) {
  return (
    <section className="wizard-well" aria-labelledby="wizard-built-in">
      <h2 id="wizard-built-in" className="wizard-label">
        Built in, no key needed
      </h2>
      <ul className="wizard-built-in">
        {items.map((item) => (
          <li key={item.name}>
            <span className="account-dot" data-state={item.state} aria-hidden="true" />
            <span className="wizard-grow">
              {item.name} · {item.provider}
            </span>
            <span className="account-fact">{item.state === "ready" ? "Ready" : "Starting…"}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

export interface ModelsStepProps {
  api: Api;
  waiter: TokenWaiter;
  builtIn: BuiltInDto[];
  onStatus(status: ProjectStatusDto): void;
}

export function ModelsStep({ api, waiter, builtIn, onStatus }: ModelsStepProps) {
  const [cards, setCards] = useState<AccountCardDto[] | null>(null);
  /** The Accounts could not be read, now or in part. */
  const [unread, setUnread] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState("");
  const [later, setLater] = useState(false);
  const [adding, setAdding] = useState(false);
  /** What the button that opened the dialog names; Add API key names none. */
  const [startProvider, setStartProvider] = useState<StartProvider>();
  /** Counts the answers, so the next look waits for the last one. */
  const [looks, setLooks] = useState(0);
  const latest = useRef(0);
  /** Detect again was pressed: move on once a model works. */
  const moveOn = useRef(false);
  const sending = useRef(false);
  const title = useRef<HTMLHeadingElement>(null);
  /** The caller's newest: a new one is no reason to look again. */
  const finished = useRef(onStatus);
  finished.current = onStatus;

  const next = useCallback(async () => {
    if (sending.current) return;
    sending.current = true;
    setError(null);
    const body: WizardStepBody = { step: 2 };
    const answer = await api.post<ProjectStatusDto>(COMPLETE_PATH, body);
    sending.current = false;
    if (answer.ok) return finished.current(answer.data);
    moveOn.current = false;
    setError(wizardWords(answer.error));
  }, [api]);

  const look = useCallback(async () => {
    latest.current += 1;
    const mine = latest.current;
    const answer = await api.get<AccountsDto>(ACCOUNTS_PATH);
    if (mine !== latest.current) return;
    setUnread(!answer.ok || answer.data.problem !== null);
    if (answer.ok) {
      const found = answer.data.cards;
      setCards((before) => found.map((card) => asBefore(card, before)));
      if (moveOn.current && found.some(works)) void next();
      await Promise.all(
        found.filter(unasked).map(async (card) => {
          // An answer cut off half way rejects: it must not end the looking.
          const health = await api.get<AccountCardDto>(healthPath(card.id)).catch(() => null);
          if (mine !== latest.current) return;
          const now = health?.ok ? health.data : { ...card, state: "unknown" };
          setCards((cards) => cards && cards.map((c) => (c.id === card.id ? now : c)));
          if (moveOn.current && works(now)) void next();
        }),
      );
      if (mine !== latest.current) return;
    }
    setLooks((n) => n + 1);
  }, [api, next]);

  useEffect(() => {
    void look();
    return () => {
      latest.current += 1;
    };
  }, [look]);

  // The step before is gone, and the focus with it.
  useEffect(() => title.current?.focus(), []);

  const ready = cards?.some(works) ?? false;
  useEffect(() => {
    if (looks === 0 || ready || adding) return;
    const timer = setTimeout(() => void look(), LOOK_AGAIN_MS);
    return () => clearTimeout(timer);
  }, [looks, ready, adding, look]);

  const detect = () => {
    moveOn.current = true;
    void look();
  };
  const add = (provider?: StartProvider) => {
    moveOn.current = false;
    setNote("");
    setStartProvider(provider);
    setAdding(true);
  };
  const close = useCallback(() => setAdding(false), []);
  const added = (done: AccountDoneDto) => {
    setAdding(false);
    setNote(done.models.length > 0 ? `${done.id} is added. Models: ${done.models.join(", ")}.` : `${done.id} is added.`);
    void look();
  };
  // Return advances from anywhere that has no use for it itself.
  const onKeyDown = (event: KeyboardEvent) => {
    const own = event.target instanceof Element && event.target.closest("a, button, input, select") !== null;
    if (event.key === "Enter" && !event.repeat && !own && ready) void next();
  };

  const shown = (cards ?? []).filter((card) => !absent(card));
  const noServer = cards !== null && !ready && !shown.some((card) => card.onThisMac);
  const lead = !ready
    ? "One working model is all you need to start. A free one on this Mac will do."
    : shown.some((card) => works(card) && card.onThisMac)
      ? "We found a model server on this Mac. That is all you need to start."
      : "You have a working model. That is all you need to start.";

  return (
    <>
      <div className="wizard-step" onKeyDown={onKeyDown}>
        <h1 ref={title} className="wizard-title" tabIndex={-1}>
          Connect your models
        </h1>
        <p className="panel-text">{lead}</p>
        {cards === null && !unread && <p className="account-fact">Looking for models on this Mac…</p>}
        {unread && (
          <p className="refusal" role="alert">
            This Mac's Accounts could not be read completely.
          </p>
        )}
        {noServer && <GetApp onDetect={detect} />}
        {shown.length > 0 && (
          <ul className="wizard-cards" aria-label="Your models">
            {shown.map((card) => (
              <ModelCard key={card.id} card={card} />
            ))}
          </ul>
        )}
        {(unread || (!ready && shown.length > 0)) && (
          <div>
            <button type="button" className="button-secondary" onClick={() => void look()}>
              Check again
            </button>
          </div>
        )}
        {builtIn.length > 0 && <BuiltIn items={builtIn} />}
        <div className="wizard-later">
          <button
            type="button"
            className="wizard-disclosure"
            aria-expanded={later}
            onClick={() => setLater((now) => !now)}
          >
            <span aria-hidden="true">{later ? "⌄" : "›"}</span> Add a key later (optional)
          </button>
          {later && (
            <div className="account-actions">
              <button type="button" className="button-secondary" onClick={() => add()}>
                Add API key
              </button>
              <button type="button" className="button-secondary" onClick={() => add("openai-compatible")}>
                + OpenAI-compatible URL
              </button>
            </div>
          )}
        </div>
        <p className="wizard-note" role="status">
          {note}
        </p>
        {error !== null && (
          <p className="refusal" role="alert">
            {error}
          </p>
        )}
        <div className="wizard-foot">
          <span className="wizard-note" role="status">
            {ready ? "A model is ready." : "Continue turns on when a model is found."}
          </span>
          <button type="button" className="button-primary" disabled={!ready} onClick={() => void next()}>
            Continue
          </button>
        </div>
      </div>
      {adding && (
        <AddDialog api={api} waiter={waiter} startProvider={startProvider} onClose={close} onDone={added} />
      )}
    </>
  );
}
