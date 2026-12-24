// Story 5.3 (AD-10; DESIGN "Untrusted well"): one block of text from the
// project's files (a diff of a config file), drawn in the untrusted well with
// its label, apart from the app's own words, and only as text. `SentenceList`
// does the same for a list of sentences; this is for one preformatted text.
import { useId } from "react";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";
import { UNTRUSTED_LABEL } from "./confirm";
import "./confirm.css";

export function UntrustedBlock({ text }: { text: UntrustedTextDto }) {
  const labelId = `untrusted-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  return (
    <div className="untrusted-well" role="group" aria-labelledby={labelId}>
      <p id={labelId} className="untrusted-label">
        {UNTRUSTED_LABEL}
      </p>
      <pre className="untrusted-text untrusted-pre">{text.text}</pre>
    </div>
  );
}
