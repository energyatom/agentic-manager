// Story 5.20, security review round 1 (M1; AD-10; DESIGN "Untrusted well"):
// the effect sentences of a widening, as the API sent them. A sentence the
// API marks untrusted carries text from the project's files (a seat file, a
// value a model proposed), so it is drawn inside the untrusted well, with its
// label, apart from the app's own words, and only as text. A sentence not so
// marked is drawn apart, in a plain list.
import { useId } from "react";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";
import { UNTRUSTED_LABEL } from "./confirm";
import "./confirm.css";

export interface SentenceListProps {
  sentences: UntrustedTextDto[];
  /** The list's accessible name ("Changes", "What it grants"). */
  label: string;
  /** Numbered (the dialog) or not (the page). */
  ordered: boolean;
  /** The plain list's own classes. */
  listClass: string;
  itemClass: string;
  /** What the untrusted well is headed, when the text is not from the project's own files. */
  flag?: string | undefined;
}

export function SentenceList({
  sentences,
  label,
  ordered,
  listClass,
  itemClass,
  flag = UNTRUSTED_LABEL,
}: SentenceListProps) {
  const labelId = `untrusted-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const List = ordered ? "ol" : "ul";
  const fenced = sentences.filter((s) => s.untrusted);
  const plain = sentences.filter((s) => !s.untrusted);
  return (
    <>
      {fenced.length > 0 && (
        <div className="untrusted-well" role="group" aria-labelledby={labelId}>
          <p id={labelId} className="untrusted-label">
            {flag}
          </p>
          <List className="untrusted-list" aria-label={label}>
            {fenced.map((sentence, i) => (
              <li key={i} className="untrusted-text">
                {sentence.text}
              </li>
            ))}
          </List>
        </div>
      )}
      {plain.length > 0 && (
        <List className={listClass} aria-label={fenced.length > 0 ? `${label} (the app's own)` : label}>
          {plain.map((sentence, i) => (
            <li key={i} className={itemClass}>
              {sentence.text}
            </li>
          ))}
        </List>
      )}
    </>
  );
}
