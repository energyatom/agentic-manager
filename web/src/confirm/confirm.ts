// Story 5.20 (AD-15, AD-16; epic 4 stories 4.3 and 4.18a): the two-step
// privilege-widening confirmation, as state and calls with no screen.
//
// Call 1 is `POST /api/v1/config/reload {}` (UI class): the server answers
// 202 with each widening's sentence and sends a single-use confirm token on
// this session's own WebSocket (`confirm.token`). Call 2 carries the token.
// The token lives only in a `TokenWaiter` in page memory: never in storage,
// the address, a log or the React state; it is sent once, with the named
// widening's confirm, and every token is forgotten after a keep or a confirm.
import type { Api } from "../api/client";
import type { ConfigReloadedDto } from "../api/generated/ConfigReloadedDto";
import type { ConfirmIssuedDto } from "../api/generated/ConfirmIssuedDto";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";

export const RELOAD_PATH = "/api/v1/config/reload";
export const HOLD_PATH = "/hold";
const FRAME_KIND = "confirm.token";
const TOKEN = /^[0-9a-f]{64}$/;
/** How long call 1 waits for its token on the socket. */
export const TOKEN_WAIT_MS = 10_000;
/** The most tokens held at once (a frame for a request not yet answered). */
const MAX_HELD = 4;

export function reviewLabel(count: number): string {
  return count === 1 ? "Review 1 change…" : `Review ${count} changes…`;
}

/** With no sentence nothing widens, and the change is confirmed all the same. */
export function dialogTitle(count: number): string {
  if (count === 0) return "Confirm this change";
  return count === 1 ? "Review 1 change" : `Review ${count} changes`;
}

/** The widening button, named by its effect (mockups/key-seat-sheet.html §2). */
export function confirmLabel(count: number): string {
  if (count === 0) return "Yes, make this change";
  return count === 1 ? "Yes, allow this access" : `Yes, apply all ${count}`;
}

export interface TokenFrame {
  requestId: string;
  token: string;
}

/** A `confirm.token` frame from the events socket, or null for anything else. */
export function parseTokenFrame(raw: unknown): TokenFrame | null {
  if (typeof raw !== "string") return null;
  let frame: unknown;
  try {
    frame = JSON.parse(raw);
  } catch {
    return null;
  }
  if (typeof frame !== "object" || frame === null) return null;
  const { kind, data } = frame as { kind?: unknown; data?: unknown };
  if (kind !== FRAME_KIND || typeof data !== "object" || data === null) return null;
  const { requestId, token } = data as { requestId?: unknown; token?: unknown };
  if (typeof requestId !== "string" || requestId === "") return null;
  if (typeof token !== "string" || !TOKEN.test(token)) return null;
  return { requestId, token };
}

/**
 * The confirm tokens this page has received, by request, in memory only. A
 * frame may arrive before call 1's answer, so a few are held until asked for.
 * It prints and serialises as nothing.
 */
export class TokenWaiter {
  #held = new Map<string, string>();
  #waiting = new Map<string, () => void>();

  receive(frame: TokenFrame): void {
    if (this.#held.size >= MAX_HELD) {
      const oldest = this.#held.keys().next().value;
      if (oldest !== undefined) this.#held.delete(oldest);
    }
    this.#held.set(frame.requestId, frame.token);
    this.#waiting.get(frame.requestId)?.();
  }

  /** Whether `requestId`'s token is held, waiting up to `ms` for it. */
  wait(requestId: string, ms: number): Promise<boolean> {
    if (this.#held.has(requestId)) return Promise.resolve(true);
    return new Promise((done) => {
      const timer = setTimeout(() => {
        this.#waiting.delete(requestId);
        done(false);
      }, ms);
      this.#waiting.set(requestId, () => {
        clearTimeout(timer);
        this.#waiting.delete(requestId);
        done(true);
      });
    });
  }

  /** `requestId`'s token, once; null when none is held. */
  take(requestId: string): string | null {
    const token = this.#held.get(requestId) ?? null;
    this.#held.delete(requestId);
    return token;
  }

  /** Forgets every token. */
  clear(): void {
    this.#held.clear();
  }

  get size(): number {
    return this.#held.size;
  }

  toJSON(): Record<string, never> {
    return {};
  }

  toString(): string {
    return "TokenWaiter";
  }
}

export interface Refusal {
  message: string;
  fix?: string;
}

/**
 * What call 1 gave to review: each sentence as the API sent it (its
 * `untrusted` flag kept, AD-10), the server's words, and the Source ids the
 * person must type (story 4.18c), none when nothing deletes.
 */
export type ReviewStart =
  | { ok: true; requestId: string; sentences: UntrustedTextDto[]; words: string; sourceIdsToType: string[] }
  | ({ ok: false } & Refusal);
export type ConfirmOutcome = { ok: true } | ({ ok: false } & Refusal);

const refused = (message: string, fix?: string): { ok: false } & Refusal =>
  fix === undefined ? { ok: false, message } : { ok: false, message, fix };

const NOT_CONFIRMED =
  "The change was not confirmed: the server did not take a confirmation from this window. Nothing was written, and the project stays held.";

/** Call 1: what would be confirmed, with the token waiting in `waiter`. */
export async function startReview(api: Api, waiter: TokenWaiter, waitMs = TOKEN_WAIT_MS): Promise<ReviewStart> {
  waiter.clear();
  const answer = await api.post<ConfirmIssuedDto>(RELOAD_PATH, {});
  if (!answer.ok) return refused(answer.error.message, answer.error.fix ?? undefined);
  if (answer.status !== 202) {
    return refused("Nothing waited for a confirmation: the config on disk widened nothing, so it was taken in as it is.");
  }
  const issued = answer.data;
  if (!(await waiter.wait(issued.requestId, waitMs))) {
    waiter.clear();
    return refused(
      "The confirmation did not reach this window, so nothing can be confirmed here. Nothing was written.",
      "Reload this page, then review the changes again.",
    );
  }
  return {
    ok: true,
    requestId: issued.requestId,
    sentences: issued.preview?.widenings ?? [],
    words: issued.words,
    sourceIdsToType: issued.sourceIdsToType ?? [],
  };
}

/**
 * Call 2: the named widening's confirm, with `requestId`'s token only, and
 * the Source ids the person typed (sent only when a Source deletes).
 */
export async function confirmReview(
  api: Api,
  waiter: TokenWaiter,
  requestId: string,
  typedSourceIds: string[] = [],
): Promise<ConfirmOutcome> {
  const token = waiter.take(requestId);
  waiter.clear();
  if (token === null) {
    return refused(
      "This confirmation is no longer held by this window. Nothing was sent or written.",
      "Review the changes again.",
    );
  }
  const body = typedSourceIds.length > 0 ? { confirmToken: token, typedSourceIds } : { confirmToken: token };
  const answer = await api.post<ConfigReloadedDto>(RELOAD_PATH, body);
  waiter.clear();
  if (!answer.ok) return refused(answer.error.message, answer.error.fix ?? undefined);
  if (answer.status !== 200) return refused(NOT_CONFIRMED, "Review the changes again.");
  return { ok: true };
}

/**
 * Story 5.3 (AD-16): what the changed-on-disk banner's Reload came to. A
 * change that widens nothing is taken in by the one call (200); one that
 * widens answers 202 and goes on to the same two-step confirmation the held
 * page uses (`confirmReview` with `requestId`).
 */
export type ReloadOutcome =
  | { kind: "taken-in" }
  | {
      kind: "review";
      requestId: string;
      sentences: UntrustedTextDto[];
      words: string;
      sourceIdsToType: string[];
    }
  | { kind: "refused"; message: string; fix?: string };

/** The banner's Reload: call 1 of the UI-class reload, waiting for the token when it widens. */
export async function reloadOutside(api: Api, waiter: TokenWaiter, waitMs = TOKEN_WAIT_MS): Promise<ReloadOutcome> {
  const answer = await api.post<ConfirmIssuedDto>(RELOAD_PATH, {});
  if (!answer.ok) {
    const { message, fix } = answer.error;
    return fix ? { kind: "refused", message, fix } : { kind: "refused", message };
  }
  if (answer.status !== 202) return { kind: "taken-in" };
  const issued = answer.data;
  if (!(await waiter.wait(issued.requestId, waitMs))) {
    waiter.clear();
    return {
      kind: "refused",
      message: "The confirmation did not reach this window, so nothing can be confirmed here. Nothing was written.",
      fix: "Reload this page, then try again.",
    };
  }
  return {
    kind: "review",
    requestId: issued.requestId,
    sentences: issued.preview?.widenings ?? [],
    words: issued.words,
    sourceIdsToType: issued.sourceIdsToType ?? [],
  };
}

/** The words the untrusted well wears (DESIGN "Untrusted well"). */
export const UNTRUSTED_LABEL = "⚠ Untrusted · from the project's files";

/** Keep current access: forgets the token; nothing is sent. */
export function keepCurrentAccess(waiter: TokenWaiter): void {
  waiter.clear();
}

/** Where the shell opens: the held page first while the project is held. */
export function landingPath(held: boolean, pathname: string): string {
  if (held) return HOLD_PATH;
  return pathname === HOLD_PATH ? "/" : pathname;
}

/** The banner shows on every route but the held page, while held. */
export function showBanner(held: boolean, pathname: string): boolean {
  return held && pathname !== HOLD_PATH;
}
