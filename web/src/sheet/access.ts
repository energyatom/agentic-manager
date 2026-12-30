// Story 5.9 (AD-15): the calls and words behind the seat sheet's Tools &
// connectors, Budget and "What this seat can touch", with no screen. A list
// of changes that widens nothing is written by one call. One that widens is
// answered with what to confirm; its single-use token arrives on this
// session's socket (`TokenWaiter`, in memory only) and call 2 repeats the
// same request with it. The server decides which it is.
import type { Api } from "../api/client";
import type { ConfirmIssuedDto } from "../api/generated/ConfirmIssuedDto";
import type { EditedDto } from "../api/generated/EditedDto";
import type { SeatBudgetDto } from "../api/generated/SeatBudgetDto";
import type { SeatChangeDto } from "../api/generated/SeatChangeDto";
import type { SeatTouchDto } from "../api/generated/SeatTouchDto";
import type { SetAccessBody } from "../api/generated/SetAccessBody";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";
import { TOKEN_WAIT_MS, type TokenWaiter } from "../confirm/confirm";
import { errorWords, readable } from "./models";

const UNIT = 1_000_000;

export const accessPath = (seatId: string) => `/api/v1/seats/${encodeURIComponent(seatId)}/access`;

/** What widening changes ask the person to read, and the request it was for. */
export interface AccessReview {
  body: SetAccessBody;
  requestId: string;
  sentences: UntrustedTextDto[];
  words: string;
}

export type Asked =
  | { kind: "saved"; edited: EditedDto }
  | { kind: "review"; review: AccessReview }
  | { kind: "refused"; words: string };

/** Call 1 of `changes`. */
export async function askChanges(
  api: Api,
  waiter: TokenWaiter,
  seatId: string,
  changes: SeatChangeDto[],
  beforeSha256: string,
): Promise<Asked> {
  waiter.clear();
  const body: SetAccessBody = { changes, beforeSha256 };
  const answer = await readable(api.post<EditedDto | ConfirmIssuedDto>(accessPath(seatId), body));
  if (!answer.ok) return { kind: "refused", words: errorWords(answer.error) };
  if (answer.status !== 202) return { kind: "saved", edited: answer.data as EditedDto };
  const issued = answer.data as ConfirmIssuedDto;
  if (!(await waiter.wait(issued.requestId, TOKEN_WAIT_MS))) {
    waiter.clear();
    return {
      kind: "refused",
      words:
        "The confirmation did not reach this window, so nothing can be confirmed here. Nothing was written. Reload this page, then try again.",
    };
  }
  return {
    kind: "review",
    review: { body, requestId: issued.requestId, sentences: issued.preview?.widenings ?? [], words: issued.words },
  };
}

/** Call 2: the same request, with its token. */
export async function confirmChanges(
  api: Api,
  waiter: TokenWaiter,
  seatId: string,
  review: AccessReview,
): Promise<Exclude<Asked, { kind: "review" }>> {
  const confirmToken = waiter.take(review.requestId);
  waiter.clear();
  if (confirmToken === null) {
    return {
      kind: "refused",
      words: "This confirmation is no longer held by this window. Nothing was written. Review the changes again.",
    };
  }
  const answer = await readable(api.post<EditedDto>(accessPath(seatId), { ...review.body, confirmToken }));
  if (!answer.ok) return { kind: "refused", words: errorWords(answer.error) };
  return { kind: "saved", edited: answer.data };
}

/** What a change is about: a later one about the same thing replaces it. */
export function changeKey(change: SeatChangeDto): string {
  switch (change.kind) {
    case "capability":
      return `capability:${change.capability}`;
    case "tool":
      return `tool:${change.tool}`;
    case "host":
      return `host:${change.host.toLowerCase()}`;
    case "cap":
      return `cap:${change.cap}`;
    case "link-folder":
      return `folder-at:${change.path}`;
    case "folder-access":
    case "unlink-folder":
      return `folder:${change.folder}`;
    case "skill":
      return `skill:${change.skill}`;
    case "add-link":
    case "remove-link":
      return `link:${change.url}`;
    case "reference":
      return `reference:${change.file}`;
    default:
      return change.kind;
  }
}

/** A seat's caps, in the order the sheet shows them. */
export const CAPS = [
  { key: "per_run", field: "perRun", label: "Per run (manual)" },
  { key: "scheduled_per_run", field: "scheduledPerRun", label: "Per run (started by a trigger)" },
  { key: "per_week", field: "perWeek", label: "Per week" },
  { key: "per_month", field: "perMonth", label: "Per month" },
] as const satisfies ReadonlyArray<{ key: string; field: keyof SeatBudgetDto; label: string }>;

export type CapKey = (typeof CAPS)[number]["key"];

/** Micro-units as the field shows them: `40`, `52.5`; empty for no cap. */
export function amountText(micro: number | null): string {
  if (micro === null) return "";
  const rest = micro % UNIT;
  const whole = String((micro - rest) / UNIT);
  return rest === 0 ? whole : `${whole}.${String(rest).padStart(6, "0").replace(/0+$/, "")}`;
}

/** A typed amount in micro-units, null for an empty field, undefined when it is not one. */
export function parseAmount(text: string): number | null | undefined {
  const typed = text.trim();
  if (typed === "") return null;
  const parts = /^(\d{1,9})(?:\.(\d{1,6}))?$/.exec(typed);
  if (parts === null) return undefined;
  return Number(parts[1]) * UNIT + Number((parts[2] ?? "").padEnd(6, "0"));
}

/** `22.50 INR`: two decimals at least, more only when it has them. */
export function moneyWords(micro: number, currency: string): string {
  const [whole, digits = ""] = amountText(micro).split(".");
  return `${whole}.${digits.padEnd(2, "0")} ${currency}`;
}

/** Whether `next` lets a seat spend more than `now` (null: no cap). */
export function raises(now: number | null, next: number | null): boolean {
  if (now === null) return false;
  return next === null || next > now;
}

export type TouchRow = "reads" | "writes" | "sendsOut" | "leaves" | "never";

/** The panel's lines, in words. */
export function touchLines(touch: SeatTouchDto): Record<TouchRow, string[]> {
  return {
    reads: touch.reads,
    writes: touch.writes,
    sendsOut: touch.sendsOut.map((s) => `${s.host}: ${s.what}`),
    leaves: touch.leaves.map((l) => `${l.files}, to ${l.host}`),
    never: touch.never,
  };
}

/** The lines `after` has and `before` had not, as `row line`. */
export function newLines(before: SeatTouchDto, after: SeatTouchDto): Set<string> {
  const had = touchLines(before);
  const out = new Set<string>();
  for (const [row, lines] of Object.entries(touchLines(after)) as Array<[TouchRow, string[]]>) {
    for (const line of lines) if (!had[row].includes(line)) out.add(`${row} ${line}`);
  }
  return out;
}
