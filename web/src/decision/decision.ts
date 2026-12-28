// Story 5.19 (AD-15, AD-32; mockups/key-states-keyboard.html §5): what a
// person decides about a project that stays closed, as calls and words with
// no screen.
//
// Both calls to decide are `POST /api/v1/project/decide` (UI class) with the
// action and `shown`, which stands for what the page showed. Call 1 answers
// 202 and sends a single-use confirm token on this session's own WebSocket;
// call 2 carries it. The token lives only in the `TokenWaiter`.
import type { Api } from "../api/client";
import type { ApiError } from "../api/generated/ApiError";
import type { ConfirmIssuedDto } from "../api/generated/ConfirmIssuedDto";
import type { ProjectActionDto } from "../api/generated/ProjectActionDto";
import type { ProjectDecisionDto } from "../api/generated/ProjectDecisionDto";
import type { ProjectStatusDto } from "../api/generated/ProjectStatusDto";
import { TOKEN_WAIT_MS, type TokenWaiter } from "../confirm/confirm";
import { wizardWords } from "../wizard/words";

export const CHECK_PATH = "/api/v1/project/check";
export const DECIDE_PATH = "/api/v1/project/decide";
export const IGNORE_PATH = "/api/v1/project/ignore";

/** Why a decision did not go through. */
export type Refused = { kind: "changed" } | { kind: "refused"; words: string };

const refusal = (error: ApiError): Refused => {
  if (error.code === "decision-changed") return { kind: "changed" };
  if (error.code === "confirm-token-invalid") {
    return {
      kind: "refused",
      words: "This confirmation is no longer valid: it was used already, or it is older than two minutes. Nothing was done. Try again.",
    };
  }
  if (error.code === "websocket-required") {
    return {
      kind: "refused",
      words: "This window has lost its live connection to the app. Nothing was done. Reload this page, then try again.",
    };
  }
  return { kind: "refused", words: wizardWords(error) };
};

/** Carries out `action` on what was `shown`: both calls. */
export async function decide(
  api: Api,
  waiter: TokenWaiter,
  action: ProjectActionDto,
  shown: string,
): Promise<ProjectStatusDto | Refused> {
  waiter.clear();
  const asked = await api.post<ConfirmIssuedDto>(DECIDE_PATH, { action, shown });
  if (!asked.ok) return refusal(asked.error);
  const { requestId } = asked.data;
  const arrived = await waiter.wait(requestId, TOKEN_WAIT_MS);
  const confirmToken = waiter.take(requestId);
  waiter.clear();
  if (!arrived || confirmToken === null) {
    return {
      kind: "refused",
      words: "The confirmation did not reach this window, so nothing can be decided here. Nothing was done. Reload this page, then try again.",
    };
  }
  const done = await api.post<ProjectStatusDto>(DECIDE_PATH, { action, shown, confirmToken });
  return done.ok ? done.data : refusal(done.error);
}

// ------------------------------------------------------------------- words

export interface PageWords {
  title: string;
  lead: string;
  /** What the well shows; `path`: in the font of paths and ids. */
  facts: Array<{ label: string; value: string; path: boolean }>;
  /** Whether looking again can change anything. */
  again: boolean;
}

/** "21 Nov" and "14:02" in this browser's words; the year when it is not this one. */
function when(since: string, now: Date): { day: string; time: string } {
  const at = new Date(since);
  const year = at.getFullYear() === now.getFullYear() ? {} : ({ year: "numeric" } as const);
  return {
    day: new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", ...year }).format(at),
    time: new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(at),
  };
}

export function pageWords(why: ProjectDecisionDto, folder: string, now = new Date()): PageWords {
  const here = (label: string) => ({ label, value: folder, path: true });
  const there = (label: string) => ({ label, value: why.folder ?? "", path: true });
  switch (why.kind) {
    case "another-mac": {
      const mac = why.mac ?? "Another Mac";
      const at = why.since === null ? null : when(why.since, now);
      return {
        title: "This project is open on another Mac",
        lead: `${mac} opened it${at === null ? "" : ` on ${at.day} at ${at.time}`} and has not closed it. If it is still in use there, close it there first: two Macs working on one project can overwrite each other's files.`,
        facts: [
          { label: "Open on", value: at === null ? mac : `${mac} · since ${at.day}, ${at.time}`, path: false },
          here("This folder"),
        ],
        again: true,
      };
    }
    case "disk-away":
      return {
        title: "This project was last opened from a disk that is not connected",
        lead: "If this folder is the project, moved here, confirm the move. If it is a copy, treat it as a new project. The app cannot tell which while that disk is away; connect it and check again if you are not sure.",
        facts: [there("Last opened from"), here("This folder")],
        again: true,
      };
    case "id-changed":
      return {
        title: why.foundId === null ? "This project's id is missing" : "This project's id has changed",
        lead: "The id in company.yaml is not the one this Mac recorded for this folder. Keep this project's state to go on where you left off, or treat the folder as a new project.",
        facts: [
          { label: "Recorded on this Mac", value: why.recordedId ?? "", path: true },
          { label: "In company.yaml now", value: why.foundId ?? "none", path: true },
        ],
        again: false,
      };
    case "copy":
      return {
        title: "This folder is a copy of another project",
        lead: "Both folders carry the same project id, and its runs, spend and history belong to the original. To start another company from this copy, treat it as a new project.",
        facts: [there("Original"), here("This folder, the copy")],
        again: false,
      };
  }
}

export interface ActionWords {
  /** The button that does it; on the page with "…". */
  yes: string;
  title: string;
  body: string;
}

/** `waiting`: the action already chosen, carried out with this one. */
export function actionWords(action: ProjectActionDto, mac: string | null, waiting: ProjectActionDto | null): ActionWords {
  switch (action) {
    case "open-here":
      return {
        yes: "Open here anyway",
        title: "Open this project here anyway?",
        body: `${mac ?? "The other Mac"}'s open marker is replaced with this Mac's. ${waiting === null ? "Nothing else in the folder changes." : `${actionWords(waiting, null, null).yes} is carried out too.`} If ${mac ?? "the other Mac"} still has the project open, close it there.`,
      };
    case "confirm-move":
      return {
        yes: "Confirm move",
        title: "Is this folder the project now?",
        body: "Its runs, spend and history continue in this folder. The folder on the other disk is not changed.",
      };
    case "keep-state":
      return {
        yes: "Keep this project's state",
        title: "Keep this project's state?",
        body: "The recorded id is written back into company.yaml, that one line only. Runs, spend and history continue.",
      };
    case "treat-as-new":
      return {
        yes: "Treat as new project",
        title: "Treat this folder as a new project?",
        body: "It gets its own id, the only line of its company.yaml that changes, and starts with no runs, spend or history. Nothing is deleted, and the other project is not changed. You review what it grants before anything runs.",
      };
  }
}
