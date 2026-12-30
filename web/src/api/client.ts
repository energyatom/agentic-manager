// Story 5.1 (AD-14): the one typed way the UI reads /api/v1. It carries the
// session's CSRF value (the cookie travels by itself) and turns a refusal
// into the server's error envelope. Story 5.20 adds `post` (a UI-class
// command; the answer keeps its status, because 200 and 202 mean different
// things on a two-call route) and the events WebSocket (`events.ts`).
import type { ApiError } from "./generated/ApiError";
import type { ConfigHoldDto } from "./generated/ConfigHoldDto";
import type { OrgDto } from "./generated/OrgDto";
import { envelopeOf, UNREACHABLE } from "./session";

export type Answer<T> = { ok: true; status: number; data: T } | { ok: false; error: ApiError };

export interface Api {
  get<T>(path: string): Promise<Answer<T>>;
  post<T>(path: string, body: unknown): Promise<Answer<T>>;
}

export function createApi(doFetch: typeof fetch, csrf: string): Api {
  const send = async <T>(path: string, init: RequestInit): Promise<Answer<T>> => {
    let response: Response;
    try {
      response = await doFetch(path, init);
    } catch {
      return { ok: false, error: UNREACHABLE };
    }
    if (!response.ok) return { ok: false, error: await envelopeOf(response) };
    return { ok: true, status: response.status, data: (await response.json()) as T };
  };
  return {
    get: <T>(path: string) => send<T>(path, { headers: { "x-am-csrf": csrf } }),
    // A file goes as its own bytes (story 5.17); all else is JSON.
    post: <T>(path: string, body: unknown) =>
      send<T>(path, {
        method: "POST",
        headers: {
          "x-am-csrf": csrf,
          "content-type": body instanceof Blob ? "application/octet-stream" : "application/json",
        },
        body: body instanceof Blob ? body : JSON.stringify(body),
      }),
  };
}

/** `GET /api/v1/config/hold`: whether the project is held (story 4.18a). */
export function getHold(api: Api): Promise<Answer<ConfigHoldDto>> {
  return api.get<ConfigHoldDto>("/api/v1/config/hold");
}

/** `GET /api/v1/org`: the company name and its teams. */
export function getOrg(api: Api): Promise<Answer<OrgDto>> {
  return api.get<OrgDto>("/api/v1/org");
}
