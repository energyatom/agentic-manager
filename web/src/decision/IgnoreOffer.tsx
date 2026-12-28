// Story 5.19 (AD-32; EXPERIENCE "Open marker not ignored by git"): after an
// open, one click adds the open marker's line to the project's .gitignore.
// The app never writes there on its own, and Not now writes nothing: it is
// kept for this page only.
import { useEffect, useState } from "react";
import type { Api } from "../api/client";
import type { ProjectIgnoreDto } from "../api/generated/ProjectIgnoreDto";
import { wizardWords } from "../wizard/words";
import { IGNORE_PATH } from "./decision";
import "../confirm/confirm.css";
import "./decision.css";

/** The sign-ins whose person said Not now. */
const declined = new WeakSet<Api>();

export function IgnoreOffer({ api }: { api: Api }) {
  const [offer, setOffer] = useState(false);
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);

  useEffect(() => {
    if (declined.has(api)) return;
    let open = true;
    void api.get<ProjectIgnoreDto>(IGNORE_PATH).then((answer) => {
      if (open && answer.ok) setOffer(answer.data.offer);
    });
    return () => {
      open = false;
    };
  }, [api]);

  if (!offer) return null;
  /** The buttons are gone: the page has the focus, not nothing. */
  const close = () => {
    setOffer(false);
    document.getElementById("main")?.focus();
  };
  const add = async () => {
    if (busy) return;
    setBusy(true);
    setRefusal(null);
    const answer = await api.post<ProjectIgnoreDto>(IGNORE_PATH, {});
    setBusy(false);
    if (answer.ok) close();
    else setRefusal(wizardWords(answer.error));
  };
  return (
    <section className="ignore-offer" aria-label="Open marker and git">
      <p className="ignore-title">Git can see this project's open marker, .agentic-open.</p>
      <p>Add one line to .gitignore so it is not committed.</p>
      {refusal !== null && <p role="alert">{refusal}</p>}
      <div className="decision-actions">
        <button type="button" className="button-secondary" aria-disabled={busy} onClick={() => void add()}>
          Add to .gitignore
        </button>
        <button
          type="button"
          className="button-secondary"
          onClick={() => {
            declined.add(api);
            close();
          }}
        >
          Not now
        </button>
      </div>
    </section>
  );
}
