// Story 5.1 (AD-13): the page the owner sees when it was not opened by
// `agentic serve` with a launch code: the pairing code the terminal printed.
// Round 2 (owner check): the words say exactly what `agentic serve` does
// (opens the browser signed in unless `--no-browser`), and what to do by hand.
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
          <code>agentic serve</code> opens this page in your browser, signed in, unless it was started with{" "}
          <code>--no-browser</code>. If you opened this page yourself, or the browser did not open, type the pairing
          code shown in the terminal where <code>agentic serve</code> is running. A code works once and expires after
          60 seconds; press Enter in that terminal for a new one. You can also run <code>agentic open</code> in another
          terminal.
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
