// Story 5.4 (AD-15): the calls behind the seat sheet's Brain section, with no
// screen. A pick is one call when it widens nothing. One that widens is
// answered with what to confirm, and its single-use token arrives on this
// session's socket (`TokenWaiter`, in memory only); call 2 repeats the same
// request with the token.
import type { Answer, Api } from "../api/client";
import type { ApiError } from "../api/generated/ApiError";
import type { ConfirmIssuedDto } from "../api/generated/ConfirmIssuedDto";
import type { ModelRefDto } from "../api/generated/ModelRefDto";
import type { ModelSetDto } from "../api/generated/ModelSetDto";
import type { SetModelBody } from "../api/generated/SetModelBody";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";
import { TOKEN_WAIT_MS, type TokenWaiter } from "../confirm/confirm";

export type Slot = "model" | "fallback";

export const seatPath = (seatId: string, what: "models" | "model" | "test-model") =>
  `/api/v1/seats/${encodeURIComponent(seatId)}/${what}`;

/** What a widening pick asks the person to read, and the request it was for. */
export interface PickReview {
  body: SetModelBody;
  requestId: string;
  sentences: UntrustedTextDto[];
  words: string;
}

export type Picked =
  | { kind: "saved"; set: ModelSetDto }
  | { kind: "review"; review: PickReview }
  | { kind: "refused"; words: string };

export function errorWords(error: ApiError): string {
  return error.fix ? `${error.message} ${error.fix}` : error.message;
}

/** An answer that cannot be read is a refusal like any other. */
export async function readable<T>(answer: Promise<Answer<T>>): Promise<Answer<T>> {
  try {
    return await answer;
  } catch {
    return { ok: false, error: { code: "unreadable-answer", message: "The app's answer could not be read." } };
  }
}

/** Call 1 of a pick (`choice: null` removes the first fallback). */
export async function pick(
  api: Api,
  waiter: TokenWaiter,
  seatId: string,
  slot: Slot,
  choice: ModelRefDto | null,
  beforeSha256: string,
): Promise<Picked> {
  waiter.clear();
  const body: SetModelBody = { slot, choice, beforeSha256 };
  const answer = await readable(api.post<ModelSetDto | ConfirmIssuedDto>(seatPath(seatId, "model"), body));
  if (!answer.ok) return { kind: "refused", words: errorWords(answer.error) };
  if (answer.status !== 202) return { kind: "saved", set: answer.data as ModelSetDto };
  const issued = answer.data as ConfirmIssuedDto;
  if (!(await waiter.wait(issued.requestId, TOKEN_WAIT_MS))) {
    waiter.clear();
    return {
      kind: "refused",
      words:
        "The confirmation did not reach this window, so nothing can be confirmed here. Nothing was written. Reload this page, then choose again.",
    };
  }
  return {
    kind: "review",
    review: {
      body,
      requestId: issued.requestId,
      sentences: issued.preview?.widenings ?? [],
      words: issued.words,
    },
  };
}

/** Call 2: the same request, with its token. */
export async function confirmPick(
  api: Api,
  waiter: TokenWaiter,
  seatId: string,
  review: PickReview,
): Promise<Exclude<Picked, { kind: "review" }>> {
  const confirmToken = waiter.take(review.requestId);
  waiter.clear();
  if (confirmToken === null) {
    return {
      kind: "refused",
      words: "This confirmation is no longer held by this window. Nothing was written. Choose the model again.",
    };
  }
  const body: SetModelBody = { ...review.body, confirmToken };
  const answer = await readable(api.post<ModelSetDto>(seatPath(seatId, "model"), body));
  if (!answer.ok) return { kind: "refused", words: errorWords(answer.error) };
  return { kind: "saved", set: answer.data };
}
