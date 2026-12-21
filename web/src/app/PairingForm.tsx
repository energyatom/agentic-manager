// Story 5.1 (AD-13): the page the owner sees when it was not opened by
// `agentic serve` with a launch code: the pairing code the terminal printed.
import { type FormEvent, useState } from "react";

export interface Refusal {
  message: string;
  fix?: string;
}

export function PairingForm({ refusal, onSubmit }: { refusal: Refusal | null; onSubmit(code: string): void }) {
  const [code, setCode] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    onSubmit(code);
  };
  return (
    <main className="panel-page">
      <form className="panel" onSubmit={submit}>
        <h1 className="panel-title">Agentic Manager</h1>
        <p className="panel-text">
          Open this page with <code>agentic serve</code>, or enter the pairing code it printed in its terminal.
        </p>
        {refusal !== null && (
          <p className="refusal" role="alert">
            {refusal.message}
            {refusal.fix !== undefined && <span className="refusal-fix"> {refusal.fix}</span>}
          </p>
        )}
        <label className="field-label" htmlFor="pairing-code">
          Pairing code
        </label>
        <input
          id="pairing-code"
          className="field"
          value={code}
          onChange={(event) => setCode(event.target.value)}
          autoComplete="off"
          autoCapitalize="characters"
          spellCheck={false}
        />
        <button type="submit" className="button-primary">
          Sign in
        </button>
      </form>
    </main>
  );
}
