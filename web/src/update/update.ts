// Story 5.33 (AD-7, AD-15, AD-16; mockups/key-config-update.html): the update
// of a project's config files from an earlier version of the app, as calls
// and words with no screen.
//
// Both calls are `POST /api/v1/config/update` (UI class) with `shown`, the
// hashes the page's listing came with. Call 1 answers 202 and sends a
// single-use confirm token on this session's own WebSocket; call 2 carries
// it. The token lives only in the `TokenWaiter`, as in `../confirm/confirm`.
import type { Answer, Api } from "../api/client";
import type { ApiError } from "../api/generated/ApiError";
import type { ConfigUpdateBlockedDto } from "../api/generated/ConfigUpdateBlockedDto";
import type { ConfigUpdateCauseDto } from "../api/generated/ConfigUpdateCauseDto";
import type { ConfigUpdateChangedDto } from "../api/generated/ConfigUpdateChangedDto";
import type { ConfigUpdatedDto } from "../api/generated/ConfigUpdatedDto";
import type { ConfigUpdateDto } from "../api/generated/ConfigUpdateDto";
import type { ConfigUpdateLeftDto } from "../api/generated/ConfigUpdateLeftDto";
import type { ConfigUpdateNoteDto } from "../api/generated/ConfigUpdateNoteDto";
import type { ConfigUpdateShownDto } from "../api/generated/ConfigUpdateShownDto";
import type { ConfigUpdateUnfinishedDto } from "../api/generated/ConfigUpdateUnfinishedDto";
import type { ConfirmIssuedDto } from "../api/generated/ConfirmIssuedDto";
import { TOKEN_WAIT_MS, type TokenWaiter } from "../confirm/confirm";

export const UPDATES_PATH = "/api/v1/config/updates";
export const UPDATE_PATH = "/api/v1/config/update";

/** Whether any file waits: for the update, for a person's fix, or for good. */
export function waits(update: ConfigUpdateDto): boolean {
  return update.files.length + update.blocked.length + update.noPath.length > 0;
}

/** The files that wait (null when none does), or "failed" when they could not be read. */
export async function readUpdate(api: Api): Promise<ConfigUpdateDto | null | "failed"> {
  const answer = await api.get<ConfigUpdateDto>(UPDATES_PATH);
  if (!answer.ok) return "failed";
  return waits(answer.data) ? answer.data : null;
}

/** Why an update did not go through. */
export type Trouble =
  | { kind: "changed"; files: string[] }
  | { kind: "unfinished"; why: ConfigUpdateUnfinishedDto }
  /** `below`: said after `words` only while files are listed below it. */
  | { kind: "refused"; words: string; below?: string };

/** Call 1: asks to update the files `shown`; the token then waits in `waiter`. */
export async function askUpdate(
  api: Api,
  waiter: TokenWaiter,
  shown: ConfigUpdateShownDto[],
  waitMs = TOKEN_WAIT_MS,
): Promise<{ requestId: string } | Trouble> {
  waiter.clear();
  const answer = await api.post<ConfirmIssuedDto>(UPDATE_PATH, { shown });
  if (!answer.ok) return troubleOf(answer.error, false);
  if (!(await waiter.wait(answer.data.requestId, waitMs))) {
    waiter.clear();
    return {
      kind: "refused",
      words:
        "The confirmation did not reach this window, so nothing can be confirmed here. Nothing was written. Reload this page, then try again.",
    };
  }
  return { requestId: answer.data.requestId };
}

/** Call 2: updates exactly the files `shown`, with `requestId`'s token. */
export async function acceptUpdate(
  api: Api,
  waiter: TokenWaiter,
  shown: ConfigUpdateShownDto[],
  requestId: string,
): Promise<ConfigUpdatedDto | Trouble> {
  const confirmToken = waiter.take(requestId);
  waiter.clear();
  if (confirmToken === null) {
    return {
      kind: "refused",
      words: "This confirmation is no longer held by this window. Nothing was written. Try again.",
    };
  }
  const answer: Answer<ConfigUpdatedDto> = await api.post(UPDATE_PATH, { shown, confirmToken });
  return answer.ok ? answer.data : troubleOf(answer.error, true);
}

function troubleOf(error: ApiError, writing: boolean): Trouble {
  const files = () => (error.details as ConfigUpdateChangedDto | undefined)?.files ?? [];
  const refused = (words: string, below = ""): Trouble => ({ kind: "refused", words, below });
  switch (error.code) {
    case "config-changed":
      return { kind: "changed", files: files() };
    case "update-not-finished":
      return { kind: "unfinished", why: error.details as unknown as ConfigUpdateUnfinishedDto };
    case "config-invalid":
      return refused(
        `The updated files would have an error that they do not have now, so nothing was written. Look at ${files().join(", ")}.`,
      );
    case "unreachable":
      return refused(
        writing
          ? "The app stopped answering, so this page cannot say whether the files were updated. Open the project again to see how they stand."
          : "The app is not answering. Nothing was written. Open the project again, then try once more.",
      );
    case "session-required":
    case "csrf-required":
      return refused("This window is signed out. Nothing was written. Open the project again.");
    case "internal":
      return refused(
        "Something went wrong in the app, so this page cannot say whether the files were updated.",
        " Check them below before you try again.",
      );
    case "confirm-token-invalid":
      return refused(
        "This confirmation is no longer valid: it was used already, it is older than two minutes, or the files changed. Nothing was written. Try again.",
      );
    case "websocket-required":
      return refused("This window has lost its live connection to the app. Nothing was written. Reload this page, then try again.");
    case "update-not-ready":
      return refused(
        "The files could not be updated as they were. Nothing was written.",
        " They are shown below as they are now.",
      );
    // The server's own words are for a log: they can name a command.
    default:
      return refused("The app did not take this update.", " Look at the files below before you try again.");
  }
}

// ------------------------------------------------------------------- words

export const plural = (n: number): string => (n === 1 ? "1 file" : `${n} files`);

/** "4 files updated. The project is no longer held." */
export function updatedWords(count: number, held: boolean): string {
  return `${plural(count)} updated. The project is ${held ? "still" : "no longer"} held.`;
}

/** A note as the page says it. Hosts, entries and seats are the files' own text. */
export function noteWords(note: ConfigUpdateNoteDto): string {
  switch (note.kind) {
    case "gains":
      return `Copies ${note.hosts.join(", ")} from tools.yaml egress_hosts into allowed_hosts, because this seat can fetch.`;
    case "dropped":
      return `The egress_hosts entry '${note.entry}' was dropped: ${note.entry.includes("/") ? "a host is a name only, with no scheme or path" : "it is not a host name that the app accepts"}. Add the host name to a seat's allowed_hosts by hand if a seat needs it.`;
    case "dropped-not-host":
      return `An egress_hosts entry was dropped: it is ${note.holds}, not a host name.`;
    case "seat-not-updated":
      return `Seat ${note.seat} can fetch, but its file is not part of this update. Add ${note.hosts.join(", ")} to its allowed_hosts by hand if it needs them.`;
    case "reached-no-seat":
      return `No seat can fetch, so ${note.hosts.join(", ")} reached no seat.`;
  }
}

/** Why a file is blocked and what to do. A value that looks like a key is never named. */
export function blockedWords({ file, why }: ConfigUpdateBlockedDto): string {
  switch (why.kind) {
    case "secret":
      return "This file holds what looks like a key or a password, so its changes are not shown here. Open the file in a text editor, remove the value and save. Keys belong in Models & Costs, which keeps them in this Mac's keychain, never in a file.";
    case "link":
      return why.link === file
        ? "This is a link to a file kept somewhere else, and the app does not write through links. Put the file itself here in place of the link."
        : `${why.link} is a link to a folder kept somewhere else, and the app does not write through links. Put the folder itself here in place of the link.`;
    case "hosts-not-a-list":
      return `The app cannot update this file as it is: its allowed_hosts holds ${why.holds}, not a list. Open the file in a text editor, make allowed_hosts a list of host names and save.`;
    case "other":
      return "The app cannot update this file as it is: it is not laid out the way the app expects. Open the file in a text editor, compare it with another file of its kind, put it right and save.";
  }
}

const GUIDES: Record<string, string> = { seats: "seat", workflows: "workflow", sources: "source" };

/** What to do about a file too old for any update; `alone` when no other file can be updated. */
export function noPathWords(file: string, from: number, to: number, alone: boolean): string {
  const kind = GUIDES[file.split("/")[0] ?? ""];
  const guide = kind === undefined ? "" : `, with another ${kind} file as a guide`;
  const none = `This version of the app has no update from version ${from}.`;
  return alone
    ? `${none} Rewrite the file by hand at version ${to}${guide}${guide === "" ? "" : ","} and save it.`
    : `${none} The file stays as it is and stays an error after the other files are updated. Rewrite it by hand at version ${to}${guide}. Nothing runs until then.`;
}

const CAUSES: Record<ConfigUpdateCauseDto, string> = {
  "disk-full": "the disk is full",
  "no-permission": "the app is not allowed to write there",
  "read-only": "the disk is read-only",
  changed: "someone saved or removed it while the update was running",
  history: "History could not record the change",
  other: "the disk refused the write",
};

const FIRST_DO: Partial<Record<ConfigUpdateCauseDto, string>> = {
  "disk-full": "make room on the disk",
  "no-permission": "let the app write in the project's folder",
  "read-only": "make the disk writable",
};

/**
 * The message above the files; `more`: files are still listed below it;
 * `unread`: how they stand now is not known, so nothing is said of it.
 */
export function troubleWords(trouble: Trouble, more: boolean, unread = false): string {
  switch (trouble.kind) {
    case "refused":
      return trouble.words + (more ? (trouble.below ?? "") : "");
    case "changed": {
      const { files } = trouble;
      const named = files.length === 0 ? "A file" : files.join(", ");
      const again = unread
        ? ""
        : more
          ? " The files below are shown as they are now; read them again before you update."
          : " No file is left to update.";
      return `${named} changed after this page showed ${files.length > 1 ? "them" : "it"}. Nothing was written.${again}`;
    }
    case "unfinished": {
      const { file, cause, left } = trouble.why;
      const why = `${file} could not be written: ${CAUSES[cause]}.`;
      if (left.length === 0) {
        // The file somebody changed is not as it was; every other one is.
        const how = cause === "changed" ? "The app put back every file it had written." : "Every file is as it was.";
        return `The update did not go through. ${how} ${why}`;
      }
      const were = left.length === 1 ? "1 file was" : `${left.length} files were`;
      const kept = left.filter((l) => l.why.kind === "saved-since").map((l) => l.file);
      if (unread) return `The update did not go through, and ${were} not put back. ${why}`;
      const rest = more
        ? " The project is still held, and nothing runs."
        : ` No file is left to update.${kept.length === 0 ? "" : ` ${kept.join(", ")} is as someone saved it while the update was running; check that it says what you want.`}`;
      return `The update did not go through, and ${were} not put back. ${why}${rest}`;
    }
  }
}

/** Why a file was not put back, and how it stands. */
export function leftWords({ why }: ConfigUpdateLeftDto): string {
  switch (why.kind) {
    case "saved-since":
      return "Someone saved this file, or removed it, while the update was running. The app never writes over that, so the file is as they left it. Open it and check that it says what you want.";
    case "refused":
      return `${why.cause === "history" ? "History could not record the change." : "The disk refused the write."} The file holds the update you accepted, and nothing else.`;
    case "stopped-at":
      return `Putting back stopped at ${why.at}, before reaching this file. It holds the update you accepted.`;
  }
}

/** "What you can do" after an update that left files behind. */
export function whatToDo(why: ConfigUpdateUnfinishedDto): string {
  const causes = [why.cause, ...why.left.flatMap((l) => (l.why.kind === "refused" ? [l.why.cause] : []))];
  const first = [...new Set(causes.flatMap((c) => FIRST_DO[c] ?? []))];
  return `It is safe to leave everything as it is. When you are ready, ${first.map((f) => `${f}, `).join("")}read the files that are left (their changes may differ now) and update them. History shows every change the app made.`;
}
