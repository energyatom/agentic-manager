// Story 5.5a (AD-15): the two calls that add or remove an Account, or replace
// its key (5.21), with no screen. Call 1 says what would be done and is answered with the sentence to
// confirm, while a single-use token arrives on this session's socket
// (`TokenWaiter`, in memory only). Call 2 repeats the request with the token.
// A key travels only in call 2's body, from the caller's hand to `fetch`:
// nothing here keeps, logs or returns it.
import { UNREACHABLE } from "../api/session";
import type { Api } from "../api/client";
import type { AccountDoneDto } from "../api/generated/AccountDoneDto";
import type { AccountIssuedDto } from "../api/generated/AccountIssuedDto";
import type { AccountUseDto } from "../api/generated/AccountUseDto";
import type { AddAccountBody } from "../api/generated/AddAccountBody";
import type { ApiError } from "../api/generated/ApiError";
import type { ChangeAccountBody } from "../api/generated/ChangeAccountBody";
import type { MigrateAccountsBody } from "../api/generated/MigrateAccountsBody";
import type { RemoveAccountBody } from "../api/generated/RemoveAccountBody";
import type { ReplaceKeyBody } from "../api/generated/ReplaceKeyBody";
import { TOKEN_WAIT_MS, type TokenWaiter } from "../confirm/confirm";

export const ACCOUNTS_PATH = "/api/v1/accounts";
export const ADD_PATH = "/api/v1/accounts/add";
export const REMOVE_PATH = "/api/v1/accounts/remove";
export const REPLACE_PATH = "/api/v1/accounts/replace-key";
export const CHANGE_PATH = "/api/v1/accounts/change";
export const MIGRATE_PATH = "/api/v1/accounts/migrate";
/** Story 5.24: the card of a keyless Account, once its server was asked. */
export const healthPath = (id: string) => `/api/v1/accounts/${encodeURIComponent(id)}/health`;

type Body = AddAccountBody | RemoveAccountBody | ReplaceKeyBody | ChangeAccountBody | MigrateAccountsBody;

export type Asked = { kind: "asked"; issued: AccountIssuedDto } | { kind: "refused"; error: ApiError };

export type Sent =
  | { kind: "done"; done: AccountDoneDto }
  | { kind: "changed"; issued: AccountIssuedDto }
  /** The dialog closed first: nothing was sent. */
  | { kind: "closed" }
  | { kind: "refused"; error: ApiError };

const refused = (message: string, fix: string): { kind: "refused"; error: ApiError } => ({
  kind: "refused",
  error: { code: "not-confirmed", message, fix },
});

/**
 * Call 1: it writes nothing. `closed` is aborted once its dialog has closed:
 * from then on the waiter may hold a newer dialog's token, so a late answer
 * forgets its own token and touches no other.
 */
export async function ask(
  api: Api,
  waiter: TokenWaiter,
  path: string,
  body: Body,
  closed: AbortSignal,
): Promise<Asked> {
  waiter.clear();
  const answer = await api.post<AccountIssuedDto>(path, body);
  if (!answer.ok) return { kind: "refused", error: answer.error };
  const issued = answer.data;
  const came = await waiter.wait(issued.requestId, TOKEN_WAIT_MS);
  if (closed.aborted) waiter.take(issued.requestId);
  if (!came) {
    return refused(
      "The confirmation did not reach this window, so nothing can be confirmed here. Nothing was written.",
      "Reload this page, then try again.",
    );
  }
  return { kind: "asked", issued };
}

/** A token is not used this close to its end (it lives two minutes). */
const NEARLY_OVER_MS = 5_000;

/** Whether both say the same to the person. */
export const same = (a: AccountIssuedDto, b: AccountIssuedDto) =>
  a.sentence === b.sentence &&
  a.hostWords === b.hostWords &&
  a.key === b.key &&
  a.finish === b.finish &&
  a.from === b.from &&
  a.to === b.to &&
  JSON.stringify([a.entries, a.typed]) === JSON.stringify([b.entries, b.typed]);

/**
 * Call 2 for what `shown` said, with what only it carries. A token that ran
 * out while the person read or typed is asked for again; when the answer is
 * no longer what they were shown, nothing is confirmed and it is `changed`.
 * Once `closed` is aborted nothing more is sent; a call sent before is not
 * taken back. A key in `extra` is then taken out of it at once, so give it
 * the only copy.
 */
export async function confirm(
  api: Api,
  waiter: TokenWaiter,
  path: string,
  body: Body,
  shown: AccountIssuedDto,
  extra: Partial<AddAccountBody & RemoveAccountBody & ReplaceKeyBody & ChangeAccountBody & MigrateAccountsBody>,
  closed: AbortSignal,
): Promise<Sent> {
  let issued = shown;
  if (Date.parse(shown.expiresAt) - Date.now() < NEARLY_OVER_MS) {
    // The answer may take long: a closed dialog's key does not wait for it.
    const forget = () => delete extra.key;
    closed.addEventListener("abort", forget);
    const again = await ask(api, waiter, path, body, closed).finally(() =>
      closed.removeEventListener("abort", forget),
    );
    if (again.kind === "asked" && !same(again.issued, shown)) return { kind: "changed", issued: again.issued };
    if (closed.aborted) return { kind: "closed" };
    if (again.kind !== "asked") return again;
    issued = again.issued;
  }
  const confirmToken = waiter.take(issued.requestId);
  waiter.clear();
  if (confirmToken === null) {
    return refused("This confirmation is no longer held by this window. Nothing was written.", "Try again.");
  }
  const answer = await api.post<AccountDoneDto>(path, { ...body, ...extra, confirmToken });
  return answer.ok ? { kind: "done", done: answer.data } : { kind: "refused", error: answer.error };
}

/** What a `changed` answer says above the new sentence. */
export const CHANGED = "Something changed since this was shown. Read it again before you confirm. Nothing was written.";

/**
 * Story 5.30 (DR-468): what an Account dialog says when the app stops
 * answering. A person in the first-run wizard may never have used a terminal,
 * so it names no command. The shared `UNREACHABLE` text stays as it is, for
 * the sign-in page, where the pairing code really is in the terminal, and for
 * the cards and the page, which are not dialogs; the code is the same, because the Replace, Change and Migrate dialogs read it.
 */
const NOT_ANSWERING = "The app is not answering. Open the app again, then reload this page.";

export function errorWords(error: ApiError): string {
  return error.fix ? `${error.message} ${error.fix}` : error.message;
}

/** An error as an Account dialog says it. */
export function dialogWords(error: ApiError): string {
  return error.code === UNREACHABLE.code ? NOT_ANSWERING : errorWords(error);
}

/** An id this Mac has at another destination than the old file's. */
export interface Clash {
  id: string;
  ours: string;
  theirs: string;
}

/** The ids a refused migrate needs a new one for. */
export function clashesIn(error: ApiError): Clash[] {
  const { clashes } = (error.details ?? {}) as { clashes?: Clash[] };
  return Array.isArray(clashes) ? clashes : [];
}

/** The places a refusal says name the Account. */
export function usesIn(error: ApiError): AccountUseDto[] {
  const details: unknown = error.details;
  const { usedBy } = (details ?? {}) as { usedBy?: AccountUseDto[] };
  return Array.isArray(usedBy) ? usedBy : [];
}
