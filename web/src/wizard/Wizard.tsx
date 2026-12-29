// Story 5.16 (EXPERIENCE "Wizard step"; mockups/key-first-run.html): the
// first-run wizard. The server says which step to show (`GET
// /api/v1/status`), so a reload shows the same one. Step 1 names the company
// and creates it; step 2 leads to one working model. Steps 3 and 4 are story
// 5.12's. Return advances and Escape does nothing.
import { useCallback, useEffect, useState } from "react";
import type { Api } from "../api/client";
import type { ProjectStatusDto } from "../api/generated/ProjectStatusDto";
import type { WizardDto } from "../api/generated/WizardDto";
import { DialogRoot } from "../app/DialogRoot";
import type { TokenWaiter } from "../confirm/confirm";
import { CompanyStep } from "./CompanyStep";
import { ModelsStep } from "./ModelsStep";
import { wizardWords } from "./words";
import "../confirm/confirm.css";
import "./wizard.css";

export const STATUS_PATH = "/api/v1/status";
export const WIZARD_PATH = "/api/v1/wizard";
const STEPS = [1, 2, 3, 4];

export interface WizardProps {
  api: Api;
  waiter: TokenWaiter;
  step: number;
  /** The status a finished step answered with. */
  onStatus(status: ProjectStatusDto): void;
}

export function Wizard({ api, waiter, step, onStatus }: WizardProps) {
  const [facts, setFacts] = useState<WizardDto | null>(null);
  const [error, setError] = useState<string | null>(null);

  const read = useCallback(async () => {
    setError(null);
    const answer = await api.get<WizardDto>(WIZARD_PATH);
    if (answer.ok) setFacts(answer.data);
    else setError(wizardWords(answer.error));
  }, [api]);

  useEffect(() => {
    void read();
  }, [read]);

  return (
    <>
      <main className="panel-page">
        <div className="wizard">
          <div className="wizard-progress" aria-hidden="true">
            {STEPS.map((n) => (
              <span key={n} className="wizard-segment" data-on={n <= step} />
            ))}
          </div>
          <p className="wizard-count">
            Step {step} of {STEPS.length}
          </p>
          {error !== null && (
            <>
              <p className="refusal" role="alert">
                {error}
              </p>
              <div className="wizard-foot">
                <button type="button" className="button-secondary" onClick={() => void read()}>
                  Try again
                </button>
              </div>
            </>
          )}
          {error === null && facts === null && <p role="status">Loading…</p>}
          {facts !== null && step === 1 && <CompanyStep api={api} facts={facts} onStatus={onStatus} />}
          {facts !== null && step === 2 && (
            <ModelsStep api={api} waiter={waiter} builtIn={facts.builtIn} onStatus={onStatus} />
          )}
        </div>
      </main>
      <DialogRoot />
    </>
  );
}

/** The served folder holds nothing that can be opened: why, and nothing to press. */
export function FolderRefused({ words }: { words: string }) {
  return (
    <main className="panel-page">
      <div className="panel" role="alert">
        <h1 className="panel-title">This project cannot be opened.</h1>
        <p className="panel-text">{words}</p>
      </div>
    </main>
  );
}
