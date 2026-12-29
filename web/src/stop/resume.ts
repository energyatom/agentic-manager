// Resuming one paused schedule (story 5.6's Resume schedules; epic
// org-seats-ui story 7's Workflows list). Each is the person's own press on
// its own schedule. One that lets another team start runs takes a second,
// named press, with the confirm token this window was sent.
import { useEffect, useRef, useState } from "react";
import { errorWords } from "../accounts/calls";
import type { Answer, Api } from "../api/client";
import type { ConfirmIssuedDto } from "../api/generated/ConfirmIssuedDto";
import { TOKEN_WAIT_MS, type TokenWaiter } from "../confirm/confirm";

/** `am_store::PAUSED_STOP`: a schedule or trigger the stop paused. */
export const PAUSED_STOP = "paused:stop";

/** A resume that another team's runs hang on: the server's words, and the press that confirms them. */
interface Asked {
  id: string;
  requestId: string;
  words: string;
}

export interface Resume {
  busy: boolean;
  /** Whether a resume is on its way: its answer belongs on its row. */
  sending(): boolean;
  /** Why the last press did not resume the schedule `id`. */
  failed: { id: string; words: string } | null;
  asked: Asked | null;
  press(id: string): Promise<void>;
}

/** `onResumed` is told which one was resumed, and reads again what that changed. */
export function useResume(api: Api, waiter: TokenWaiter, onResumed: (id: string) => Promise<void>): Resume {
  const [failed, setFailed] = useState<Resume["failed"]>(null);
  const [asked, setAsked] = useState<Asked | null>(null);
  const [busy, setBusy] = useState(false);
  const sent = useRef(false);
  // A confirmation not given is forgotten with the page or dialog.
  useEffect(() => () => waiter.clear(), [waiter]);

  /** Resumes one; why it was not, or null (it was, or it now asks for a second press). */
  const resume = async (id: string): Promise<string | null> => {
    const path = `/api/v1/schedules/${encodeURIComponent(id)}/resume`;
    let answer: Answer<ConfirmIssuedDto>;
    if (asked?.id === id) {
      const token = waiter.take(asked.requestId);
      setAsked(null);
      if (token === null) return "This confirmation is no longer held by this window. Press Resume again.";
      answer = await api.post(path, { confirmToken: token });
    } else {
      waiter.clear();
      setAsked(null);
      answer = await api.post(path, {});
      if (answer.ok && answer.status === 202) {
        const { requestId, words } = answer.data;
        if (!(await waiter.wait(requestId, TOKEN_WAIT_MS))) {
          return "The confirmation did not reach this window, so it was not resumed. Reload this page, then try again.";
        }
        setAsked({ id, requestId, words });
        return null;
      }
    }
    if (!answer.ok) return errorWords(answer.error);
    if (answer.status !== 200) return "It was not resumed: the server did not take the confirmation. Press Resume again.";
    await onResumed(id);
    return null;
  };

  const press = async (id: string) => {
    if (sent.current) return;
    sent.current = true;
    setBusy(true);
    setFailed(null);
    try {
      const why = await resume(id);
      if (why !== null) setFailed({ id, words: why });
    } finally {
      sent.current = false;
      setBusy(false);
    }
  };

  return { busy, sending: () => sent.current, failed, asked, press };
}
