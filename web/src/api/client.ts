// Story 5.1 (AD-14): the one typed way the UI reads /api/v1. It carries the
// session's CSRF value (the cookie travels by itself) and turns a refusal
// into the server's error envelope. The events WebSocket (subprotocol
// `am.csrf.<csrf>`) joins here in the story that needs events.
import type { ApiError } from "./generated/ApiError";
import type { ConfigHoldDto } from "./generated/ConfigHoldDto";
import type { OrgDto } from "./generated/OrgDto";
import { envelopeOf, UNREACHABLE } from "./session";

export type Answer<T> = { ok: true; data: T } | { ok: false; error: ApiError };

export interface Api {
  get<T>(path: string): Promise<Answer<T>>;
}

export function createApi(doFetch: typeof fetch, csrf: string): Api {
  return {
    async get<T>(path: string): Promise<Answer<T>> {
      let response: Response;
      try {
        response = await doFetch(path, { headers: { "x-am-csrf": csrf } });
      } catch {
        return { ok: false, error: UNREACHABLE };
      }
      if (!response.ok) return { ok: false, error: await envelopeOf(response) };
      return { ok: true, data: (await response.json()) as T };
    },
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
