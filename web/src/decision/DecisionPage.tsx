// Story 5.19 (EXPERIENCE "Open decision"; mockups/key-states-keyboard.html
// §5): one page per reason a project stays closed, in the wizard's panel
// because no project is open yet. Every button is secondary: none is chosen
// for the person. Each action opens a confirmation whose default (Return or
// Escape) keeps the project closed.
import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { ProjectActionDto } from "../api/generated/ProjectActionDto";
import type { ProjectDecisionDto } from "../api/generated/ProjectDecisionDto";
import type { ProjectStatusDto } from "../api/generated/ProjectStatusDto";
import { DialogPortal, DialogRoot } from "../app/DialogRoot";
import type { TokenWaiter } from "../confirm/confirm";
import { STATUS_PATH } from "../wizard/Wizard";
import { wizardWords } from "../wizard/words";
import { type ActionWords, actionWords, CHECK_PATH, decide, pageWords, type Refused } from "./decision";
import "../confirm/confirm.css";
import "../wizard/wizard.css";
import "./decision.css";

interface DialogProps {
  words: ActionWords;
  /** The decision is being carried out: both buttons wait. */
  deciding: boolean;
  onKeep(): void;
  onYes(): void;
}

/** A native <dialog>, as ../update/UpdateDialog. */
function ConfirmDecision({ words, deciding, onKeep, onYes }: DialogProps) {
  const base = `decide-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const yes = useRef<HTMLButtonElement>(null);
  const opener = useRef<Element | null>(null);
  const attach = useCallback((d: HTMLDialogElement | null) => {
    if (d === null || d.open) return;
    opener.current = document.activeElement;
    if (typeof d.showModal === "function") d.showModal();
    else d.setAttribute("open", "");
    d.querySelector<HTMLButtonElement>("[data-keep]")?.focus();
  }, []);
  // Closing gives focus back to the button that opened it.
  useEffect(
    () => () => {
      if (opener.current instanceof HTMLElement && opener.current.isConnected) opener.current.focus();
    },
    [],
  );
  const keep = () => {
    if (!deciding) onKeep();
  };
  return (
    <DialogPortal>
      <dialog
        ref={attach}
        className="widening-dialog"
        aria-labelledby={`${base}-title`}
        aria-describedby={`${base}-body`}
        onCancel={(event) => {
          event.preventDefault();
          keep();
        }}
        onClose={keep}
        onKeyDown={(event) => {
          if (event.key === "Escape" || (event.key === "Enter" && event.target !== yes.current)) {
            event.preventDefault();
            keep();
          }
        }}
      >
        <h2 id={`${base}-title`} className="widening-title">
          {words.title}
        </h2>
        <p id={`${base}-body`} className="widening-words">
          {words.body}
        </p>
        <div className="widening-actions">
          <button type="button" className="button-primary" data-keep aria-disabled={deciding} onClick={keep}>
            Keep closed <span aria-hidden="true">↩</span>
          </button>
          <button
            ref={yes}
            type="button"
            className="button-secondary"
            aria-disabled={deciding}
            onClick={() => {
              if (!deciding) onYes();
            }}
          >
            {deciding ? "Opening…" : words.yes}
          </button>
        </div>
      </dialog>
    </DialogPortal>
  );
}

export interface DecisionPageProps {
  api: Api;
  waiter: TokenWaiter;
  why: ProjectDecisionDto;
  folder: string;
  /** How the folder stands now: open, or closed for this or another reason. */
  onStatus(status: ProjectStatusDto): void;
}

export function DecisionPage({ api, waiter, why, folder, onStatus }: DecisionPageProps) {
  // With the reason it was opened on: the page may move on behind it.
  const [asking, setAsking] = useState<{ action: ProjectActionDto; on: ProjectDecisionDto } | null>(null);
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<Refused | null>(null);
  const [checked, setChecked] = useState("");
  const heading = useRef<HTMLHeadingElement>(null);
  const alert = useRef<HTMLDivElement>(null);
  const page = pageWords(why, folder);

  // Another reason is another page; what went wrong is said first.
  useEffect(() => heading.current?.focus(), [why.shown]);
  useEffect(() => alert.current?.focus(), [refused]);

  const check = async () => {
    if (busy) return;
    setBusy(true);
    setRefused(null);
    setChecked("");
    const answer = await api.post<ProjectStatusDto>(CHECK_PATH, {});
    setBusy(false);
    if (!answer.ok) return setRefused({ kind: "refused", words: wizardWords(answer.error) });
    if (answer.data.decision?.shown === why.shown) setChecked("Checked just now. Nothing has changed.");
    onStatus(answer.data);
  };

  const yes = async (action: ProjectActionDto, on: ProjectDecisionDto) => {
    setBusy(true);
    setRefused(null);
    setChecked("");
    const done = await decide(api, waiter, action, on.shown);
    // What a refused decision left is read again.
    const now = "kind" in done ? await api.get<ProjectStatusDto>(STATUS_PATH) : null;
    setBusy(false);
    setAsking(null);
    if (!("kind" in done)) return onStatus(done);
    setRefused(done);
    if (now?.ok) onStatus(now.data);
  };

  return (
    <>
      <main className="panel-page">
        <div className="wizard">
          {refused !== null && (
            <div ref={alert} className="decision-alert" role="alert" tabIndex={-1}>
              {refused.kind === "changed" ? (
                <>
                  <p className="wizard-label">This changed since the page opened. Nothing was done.</p>
                  <p>The page now shows the reason as it is. Decide again.</p>
                </>
              ) : (
                <p>{refused.words}</p>
              )}
            </div>
          )}
          <h1 ref={heading} className="wizard-title" tabIndex={-1}>
            {page.title}
          </h1>
          <p className="decision-lead">{page.lead}</p>
          {why.waiting !== null && (
            <p className="decision-lead">
              You already chose {actionWords(why.waiting, null, null).yes}. It is carried out together with this decision.
            </p>
          )}
          <dl className="wizard-well decision-facts">
            {page.facts.map(({ label, value, path }) => (
              <div key={label}>
                <dt className="wizard-note">{label}</dt>
                <dd className={path ? "decision-path" : undefined}>{value}</dd>
              </div>
            ))}
          </dl>
          <div className="wizard-foot decision-foot">
            <p className="wizard-note">The project stays closed until you decide. Nothing runs.</p>
            <div className="decision-actions">
              {page.again && (
                <button type="button" className="button-secondary" aria-disabled={busy} onClick={() => void check()}>
                  Check again
                </button>
              )}
              {why.actions.map((action) => (
                <button
                  key={action}
                  type="button"
                  className="button-secondary"
                  aria-haspopup="dialog"
                  aria-disabled={busy}
                  onClick={() => {
                    if (!busy) setAsking({ action, on: why });
                  }}
                >
                  {actionWords(action, why.mac, why.waiting).yes}…
                </button>
              ))}
            </div>
          </div>
          <p className="wizard-note" role="status">
            {checked}
          </p>
        </div>
      </main>
      <DialogRoot />
      {asking !== null && (
        <ConfirmDecision
          words={actionWords(asking.action, asking.on.mac, asking.on.waiting)}
          deciding={busy}
          onKeep={() => setAsking(null)}
          onYes={() => void yes(asking.action, asking.on)}
        />
      )}
    </>
  );
}
