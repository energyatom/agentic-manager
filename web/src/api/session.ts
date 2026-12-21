// Story 5.1 (AD-13): signing the page in. `agentic serve` opens the browser
// with a launch code in the URL fragment; without one (or with a malformed
// one) the owner types the pairing code the terminal printed. A failed
// exchange invalidates every outstanding launch code, so only a well-formed
// code is ever sent, once, and the fragment is stripped at once. The CSRF
// value this returns lives in page memory only.
import { browserSocket, eventsUrl, type OpenSocket } from "./events";
import type { ApiError } from "./generated/ApiError";
import type { PairBody } from "./generated/PairBody";
import type { SessionBody } from "./generated/SessionBody";

/** What the sign-in needs from the page, so tests can give it a fake. */
export interface SignInEnv {
  fetch: typeof fetch;
  /** `location.hash`, with its `#`. */
  hash: string;
  pathname: string;
  /** Replaces the address with `url` (no new history entry). */
  replaceUrl(url: string): void;
  /** Story 5.20: moves to `url` inside the page (a new history entry, no load). */
  pushUrl?(url: string): void;
  /** Story 5.20: opens the session's events socket; absent, no socket opens. */
  openSocket?: OpenSocket;
  /** Story 5.20: the events socket's URL on the page's own origin. */
  eventsUrl?: string;
}

export type SignInResult =
  | { kind: "signed-in"; csrf: string; pendingItem: string | null }
  | { kind: "needs-pairing"; pendingItem: string | null }
  | { kind: "failed"; message: string; fix?: string; pendingItem: string | null };

const LAUNCH_CODE = /^[0-9a-f]{64}$/;
const ITEM_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

/** The environment of the real page. */
export function browserEnv(): SignInEnv {
  return {
    fetch: (input, init) => window.fetch(input, init),
    hash: window.location.hash,
    pathname: window.location.pathname,
    replaceUrl: (url) => window.history.replaceState(null, "", url),
    pushUrl: (url) => window.history.pushState(null, "", url),
    openSocket: browserSocket,
    eventsUrl: eventsUrl(window.location),
  };
}

/** The server's error envelope in a response, or words of our own. */
export async function envelopeOf(response: Response): Promise<ApiError> {
  const body: unknown = await response.json().catch(() => null);
  if (typeof body === "object" && body !== null && "message" in body && typeof body.message === "string") {
    return body as ApiError;
  }
  return { code: "unexpected-answer", message: `The local server answered ${response.status}.` };
}

export const UNREACHABLE: ApiError = {
  code: "unreachable",
  message: "Could not reach the local server.",
  fix: "Check that `agentic serve` is still running, then reload this page.",
};

async function exchange(
  env: SignInEnv,
  path: "/api/v1/session" | "/api/v1/pair",
  body: SessionBody | PairBody,
  pendingItem: string | null,
): Promise<SignInResult> {
  let response: Response;
  try {
    response = await env.fetch(path, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
  } catch {
    return failed(UNREACHABLE, pendingItem);
  }
  if (!response.ok) return failed(await envelopeOf(response), pendingItem);
  const opened: unknown = await response.json().catch(() => null);
  if (typeof opened === "object" && opened !== null && "csrf" in opened && typeof opened.csrf === "string") {
    return { kind: "signed-in", csrf: opened.csrf, pendingItem };
  }
  return failed({ code: "unexpected-answer", message: "The local server's sign-in answer was not understood." }, pendingItem);
}

function failed(error: ApiError, pendingItem: string | null): SignInResult {
  return error.fix
    ? { kind: "failed", message: error.message, fix: error.fix, pendingItem }
    : { kind: "failed", message: error.message, pendingItem };
}

/** Signs in with the launch code in the address, if there is a good one. */
export async function signInFromLocation(env: SignInEnv): Promise<SignInResult> {
  const params = new URLSearchParams(env.hash.replace(/^#/, ""));
  const code = params.get("code");
  const item = params.get("item");
  const pendingItem = item !== null && ITEM_ID.test(item) ? item : null;
  env.replaceUrl(env.pathname); // the fragment never stays in the address bar
  if (code === null || !LAUNCH_CODE.test(code)) return { kind: "needs-pairing", pendingItem };
  return exchange(env, "/api/v1/session", { code }, pendingItem);
}

/** Signs in with the pairing code the owner typed. */
export async function pairWithCode(env: SignInEnv, typed: string, pendingItem: string | null): Promise<SignInResult> {
  const code = typed.trim().toUpperCase();
  if (code === "") {
    return failed(
      { code: "pairing-code-missing", message: "Enter the pairing code that `agentic serve` printed in its terminal." },
      pendingItem,
    );
  }
  return exchange(env, "/api/v1/pair", { code }, pendingItem);
}
