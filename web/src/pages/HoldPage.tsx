// Story 5.20 (AD-16; EXPERIENCE State Patterns "Changed on disk · widens
// access"): the held-project page. While `GET /api/v1/config/hold` says the
// project is held, the shell opens here first. It lists everything the
// confirmation dialog lists (each widening and, story 5.28, each Account
// destination that waits) by its sentence (text only; an untrusted one in the untrusted well, security
// review round 1), and one "Review N changes…" opens the one
// confirmation dialog. Confirming is the UI-class Reload with the confirm
// token; nothing else on this page writes anything.
import { useEffect, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { ConfigHoldDto } from "../api/generated/ConfigHoldDto";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";
import {
  confirmReview,
  keepCurrentAccess,
  type Refusal,
  reviewLabel,
  startReview,
  type TokenWaiter,
} from "../confirm/confirm";
import "../confirm/confirm.css";
import { SentenceList } from "../confirm/SentenceList";
import { WideningDialog } from "../confirm/WideningDialog";

export interface HoldPageProps {
  hold: ConfigHoldDto;
  /** Story 5.33: what an update of the config files, just made, came to; "" for none. */
  said: string;
  /** Story 5.33: whether config files wait for an update could not be read. */
  unread: boolean;
  api: Api;
  waiter: TokenWaiter;
  /** The hold was confirmed: the shell reads it again and opens Org. */
  onConfirmed(): void;
  /** Something may have changed (a refusal): the shell reads the hold again. False when it could not. */
  onRefresh(): Promise<boolean>;
  navigate(path: string): void;
}

/** What call 1 gave to review (security review round 1: flags, words, ids kept). */
interface Review {
  requestId: string;
  sentences: UntrustedTextDto[];
  words: string;
  sourceIdsToType: string[];
}

type Phase =
  | { kind: "idle" }
  | { kind: "starting" }
  | ({ kind: "open" } & Review)
  | ({ kind: "confirming" } & Review);

const KEPT = "Nothing changed. The project stays held, and nothing runs until you review it.";

export function HoldPage({ hold, said, unread, api, waiter, onConfirmed, onRefresh, navigate }: HoldPageProps) {
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [refusal, setRefusal] = useState<Refusal | null>(null);
  const [note, setNote] = useState<string | null>(said === "" ? null : said);
  const busy = useRef(false);
  const title = useRef<HTMLHeadingElement>(null);
  // The update's button is gone: focus goes to what took the page's place.
  useEffect(() => {
    if (said !== "") title.current?.focus();
  }, [said]);

  const checkAgain = async () => {
    if (busy.current) return;
    busy.current = true;
    setNote(null);
    const read = await onRefresh();
    busy.current = false;
    if (!read) setNote("The app still could not read the files. Try again.");
  };

  const again = (
    <div className="hold-actions">
      <button type="button" className="button-secondary" onClick={() => void checkAgain()}>
        Check again
      </button>
    </div>
  );

  // Story 5.33: a hold that could not be read is not "nothing is held".
  if (!hold.held && unread) {
    return (
      <section className="hold-page" aria-labelledby="hold-title">
        <h1 id="hold-title" ref={title} className="page-title" tabIndex={-1}>
          The app could not tell whether this project is held
        </h1>
        {again}
        <p className="hold-note" role="status">
          {note}
        </p>
      </section>
    );
  }

  if (!hold.held) {
    return (
      <section className="hold-page" aria-labelledby="hold-title">
        <h1 id="hold-title" className="page-title">
          Nothing is held
        </h1>
        <p className="hold-lead">The config on disk grants nothing beyond what you approved on this Mac.</p>
        <a
          href="/"
          onClick={(event) => {
            event.preventDefault();
            navigate("/");
          }}
        >
          Open the org chart
        </a>
      </section>
    );
  }

  const count = hold.widenings.length;

  const review = async () => {
    if (busy.current) return;
    busy.current = true;
    setRefusal(null);
    setNote(null);
    setPhase({ kind: "starting" });
    const started = await startReview(api, waiter);
    busy.current = false;
    if (started.ok) {
      const { requestId, sentences, words, sourceIdsToType } = started;
      setPhase({ kind: "open", requestId, sentences, words, sourceIdsToType });
    } else {
      setPhase({ kind: "idle" });
      setRefusal(started.fix === undefined ? { message: started.message } : { message: started.message, fix: started.fix });
      void onRefresh();
    }
  };

  const keep = () => {
    keepCurrentAccess(waiter);
    setPhase({ kind: "idle" });
    setRefusal(null);
    setNote(KEPT);
  };

  const confirm = async (typedSourceIds: string[]) => {
    if (phase.kind !== "open" || busy.current) return;
    busy.current = true;
    setPhase({ ...phase, kind: "confirming" });
    const out = await confirmReview(api, waiter, phase.requestId, typedSourceIds);
    busy.current = false;
    setPhase({ kind: "idle" });
    if (out.ok) {
      onConfirmed();
      return;
    }
    setRefusal(out.fix === undefined ? { message: out.message } : { message: out.message, fix: out.fix });
    void onRefresh();
  };

  const dialogOpen = phase.kind === "open" || phase.kind === "confirming";

  return (
    <section className="hold-page" aria-labelledby="hold-title">
      <h1 id="hold-title" ref={title} className="page-title" tabIndex={-1}>
        This project is held
      </h1>
      <p className="hold-lead">
        {count === 0
          ? "Nothing runs on its own or by hand until this is settled."
          : hold.firstLoad
            ? "This project has not been confirmed on this Mac yet. Nothing runs on its own or by hand until you review what it grants."
            : "What it may do now goes beyond what you approved on this Mac. Nothing runs on its own or by hand until you review it."}
      </p>
      {count > 0 ? (
        <SentenceList
          sentences={hold.widenings}
          label="What it grants"
          ordered={false}
          listClass="hold-list"
          itemClass="hold-item"
        />
      ) : unread ? (
        <>
          <p className="hold-item">The app could not read this project's config files, so it cannot say what they wait for.</p>
          {again}
        </>
      ) : (
        <p className="hold-item">{hold.words}</p>
      )}
      {hold.changedFiles.length > 0 && <p className="hold-files">Files: {hold.changedFiles.join(", ")}</p>}
      {count > 0 && (
        <div className="hold-actions">
          <button type="button" className="button-primary" onClick={() => setNote(KEPT)}>
            Keep current access
          </button>
          <button
            type="button"
            className="button-secondary"
            aria-haspopup="dialog"
            disabled={phase.kind === "starting"}
            onClick={() => void review()}
          >
            {reviewLabel(count)}
          </button>
        </div>
      )}
      {refusal !== null && (
        <p className="widening-refusal" role="alert">
          {refusal.fix === undefined ? refusal.message : `${refusal.message} ${refusal.fix}`}
        </p>
      )}
      <p className="hold-note" role="status">
        {note}
      </p>
      {dialogOpen && (
        <WideningDialog
          open
          sentences={phase.sentences}
          words={phase.words}
          sourceIdsToType={phase.sourceIdsToType}
          pageCount={count}
          busy={phase.kind === "confirming"}
          refusal={null}
          onKeep={keep}
          onConfirm={(typed) => void confirm(typed)}
        />
      )}
    </section>
  );
}
