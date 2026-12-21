// Story 5.20 (AD-16; EXPERIENCE State Patterns "Changed on disk · widens
// access"): the held-project page. While `GET /api/v1/config/hold` says the
// project is held, the shell opens here first. It lists every widening by
// its sentence (text only), and one "Review N changes…" opens the one
// confirmation dialog. Confirming is the UI-class Reload with the confirm
// token; nothing else on this page writes anything.
import { useRef, useState } from "react";
import type { Api } from "../api/client";
import type { ConfigHoldDto } from "../api/generated/ConfigHoldDto";
import {
  confirmReview,
  keepCurrentAccess,
  type Refusal,
  reviewLabel,
  startReview,
  type TokenWaiter,
} from "../confirm/confirm";
import "../confirm/confirm.css";
import { WideningDialog } from "../confirm/WideningDialog";

export interface HoldPageProps {
  hold: ConfigHoldDto;
  api: Api;
  waiter: TokenWaiter;
  /** The hold was confirmed: the shell reads it again and opens Org. */
  onConfirmed(): void;
  /** Something may have changed (a refusal): the shell reads the hold again. */
  onRefresh(): void;
  navigate(path: string): void;
}

type Phase =
  | { kind: "idle" }
  | { kind: "starting" }
  | { kind: "open"; requestId: string; sentences: string[] }
  | { kind: "confirming"; requestId: string; sentences: string[] };

const KEPT = "Nothing changed. The project stays held, and nothing runs until you review it.";

export function HoldPage({ hold, api, waiter, onConfirmed, onRefresh, navigate }: HoldPageProps) {
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [refusal, setRefusal] = useState<Refusal | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const busy = useRef(false);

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

  const sentences = hold.widenings.map((w) => w.text);
  const count = sentences.length;

  const review = async () => {
    if (busy.current) return;
    busy.current = true;
    setRefusal(null);
    setNote(null);
    setPhase({ kind: "starting" });
    const started = await startReview(api, waiter);
    busy.current = false;
    if (started.ok) {
      setPhase({ kind: "open", requestId: started.requestId, sentences: started.sentences });
    } else {
      setPhase({ kind: "idle" });
      setRefusal(started.fix === undefined ? { message: started.message } : { message: started.message, fix: started.fix });
      onRefresh();
    }
  };

  const keep = () => {
    keepCurrentAccess(waiter);
    setPhase({ kind: "idle" });
    setRefusal(null);
    setNote(KEPT);
  };

  const confirm = async () => {
    if (phase.kind !== "open" || busy.current) return;
    busy.current = true;
    setPhase({ kind: "confirming", requestId: phase.requestId, sentences: phase.sentences });
    const out = await confirmReview(api, waiter, phase.requestId);
    busy.current = false;
    setPhase({ kind: "idle" });
    if (out.ok) {
      onConfirmed();
      return;
    }
    setRefusal(out.fix === undefined ? { message: out.message } : { message: out.message, fix: out.fix });
    onRefresh();
  };

  const dialogOpen = phase.kind === "open" || phase.kind === "confirming";

  return (
    <section className="hold-page" aria-labelledby="hold-title">
      <h1 id="hold-title" className="page-title">
        This project is held
      </h1>
      <p className="hold-lead">
        {hold.firstLoad
          ? "This project has not been confirmed on this Mac yet. Nothing runs on its own or by hand until you review what it grants."
          : "Its config on disk grants more than you approved on this Mac. Nothing runs on its own or by hand until you review it."}
      </p>
      {count > 0 ? (
        <ul className="hold-list" aria-label="What it grants">
          {sentences.map((sentence, i) => (
            <li key={i} className="hold-item">
              {sentence}
            </li>
          ))}
        </ul>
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
          busy={phase.kind === "confirming"}
          refusal={null}
          onKeep={keep}
          onConfirm={() => void confirm()}
        />
      )}
    </section>
  );
}
