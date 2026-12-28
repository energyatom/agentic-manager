// Story 5.2 (D3, D4): what the chart shows that changes while it is open.
// Status comes from `step.updated` events (a step key and its status; the org
// read says which seats run which step keys); spend comes from the budgets
// read. Nothing here is invented: no figure means a dash, no event means idle.
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { SeatDto } from "../api/generated/SeatDto";

export interface LiveStep {
  stepKey: string;
  status: string;
  /** The events-log `seq` this standing is from (0 when no frame said it). */
  seq: number;
}

export interface LiveState {
  /** Each step the events named, by step id, as it last stood. */
  steps: Readonly<Record<string, LiveStep>>;
  /** The newest events-log `seq` seen: what a read that starts now is at least as new as. */
  seq: number;
}

export const EMPTY_LIVE: LiveState = { steps: {}, seq: 0 };

export type StatusKind = "idle" | "running" | "failed" | "waiting";

export interface Status {
  kind: StatusKind;
  words: string;
}

function isStep(value: unknown): value is { id: string; stepKey: string; status: string } {
  if (typeof value !== "object" || value === null) return false;
  const { id, stepKey, status } = value as Record<string, unknown>;
  return typeof id === "string" && typeof stepKey === "string" && typeof status === "string";
}

/**
 * Records one step as it stands at events-log `seq`. A standing from an older
 * `seq` than the one held is dropped, so frames that arrive out of order, or a
 * read that began before a newer event, never win. The same standing again
 * changes nothing (the state comes back as it was).
 */
export function applyStep(state: LiveState, step: unknown, seq = 0): LiveState {
  if (!isStep(step)) return state;
  const before = state.steps[step.id];
  const newest = Math.max(state.seq, seq);
  if (before !== undefined && before.seq > seq) return newest === state.seq ? state : { ...state, seq: newest };
  if (before !== undefined && before.stepKey === step.stepKey && before.status === step.status) {
    return newest === state.seq ? state : { ...state, seq: newest };
  }
  return { steps: { ...state.steps, [step.id]: { stepKey: step.stepKey, status: step.status, seq } }, seq: newest };
}

/** One events frame (the raw socket data): only `step.updated` changes the state. */
export function applyEvent(state: LiveState, raw: unknown): LiveState {
  if (typeof raw !== "string") return state;
  let frame: unknown;
  try {
    frame = JSON.parse(raw);
  } catch {
    return state;
  }
  if (typeof frame !== "object" || frame === null) return state;
  const { kind, data, seq } = frame as { kind?: unknown; data?: unknown; seq?: unknown };
  return kind === "step.updated" ? applyStep(state, data, typeof seq === "number" ? seq : 0) : state;
}

/**
 * Steps read from the server (the running runs' details), taken when the
 * newest event seen was `floor`: they stand at `floor`, so an event that came
 * after the read began (a larger `seq`) is kept over them.
 */
export function applyRead(state: LiveState, steps: unknown[], floor: number): LiveState {
  return steps.reduce<LiveState>((s, step) => applyStep(s, step, floor), state);
}

/**
 * After a fresh read of the running steps (`running` is their ids): a step
 * held as running, from no later than `floor`, that the read does not list
 * has ended while the page was not told. It no longer shows as running (the
 * page does not know how it ended, so it says nothing more than idle).
 */
export function endRunningBefore(state: LiveState, running: string[], floor: number): LiveState {
  const stale = Object.entries(state.steps).filter(
    ([id, s]) => s.status === "running" && s.seq <= floor && !running.includes(id),
  );
  if (stale.length === 0) return state;
  const steps = { ...state.steps };
  for (const [id, s] of stale) steps[id] = { ...s, status: "unknown", seq: floor };
  return { ...state, steps };
}

const NONE: ReadonlySet<string> = new Set();

/** `waiting`: the seats whose calls wait for the network (story 5.6, ./network.ts). */
export function seatStatus(seat: SeatDto, live: LiveState, waiting: ReadonlySet<string> = NONE): Status {
  const mine = Object.values(live.steps).filter((s) => seat.stepKeys.includes(s.stepKey));
  const offline = waiting.has(seat.id);
  if (!offline && mine.some((s) => s.status === "running")) return { kind: "running", words: "Working…" };
  if (mine.some((s) => s.status === "failed")) return { kind: "failed", words: "Failed" };
  return offline ? { kind: "waiting", words: "Waiting for network" } : { kind: "idle", words: "Idle" };
}

export function teamStatus(seats: SeatDto[], live: LiveState, waiting: ReadonlySet<string> = NONE): Status {
  if (seats.length === 0) return { kind: "idle", words: "No seats yet." };
  const all = seats.map((s) => seatStatus(s, live, waiting).kind);
  const working = all.filter((k) => k === "running").length;
  if (all.includes("failed")) return { kind: "failed", words: "A step failed" };
  if (working > 0) return { kind: "running", words: `${working} working` };
  return all.includes("waiting") ? { kind: "waiting", words: "Waiting for network" } : { kind: "idle", words: "Idle" };
}

export interface Money {
  micro: number;
  currency: string;
}

/**
 * A seat's settled spend this week: its `seat_week` line whose `period` is the
 * week the server named (`budgets.week`, by the company's `week_start` and
 * timezone); none when it has no weekly cap, and never a line of another
 * week. The page works out no week itself.
 */
export function seatSpend(budgets: BudgetsDto | null, seatId: string): Money | null {
  if (budgets === null || budgets.week === "") return null;
  const line = budgets.caps.find((c) => c.scope === "seat_week" && c.key === seatId && c.period === budgets.week);
  return line === undefined ? null : { micro: line.settledMicro, currency: line.currency };
}

/** The sum of the figures the team's seats have; none when no seat has one. */
export function teamSpend(budgets: BudgetsDto | null, seatIds: string[]): Money | null {
  const spends = seatIds.map((id) => seatSpend(budgets, id)).filter((s): s is Money => s !== null);
  const first = spends[0];
  if (first === undefined) return null;
  return { micro: spends.reduce((sum, s) => sum + s.micro, 0), currency: first.currency };
}

/** A figure in its currency, zero included; a dash when there is none. */
export function moneyWords(money: Money | null): string {
  if (money === null) return "—";
  const amount = money.micro / 1_000_000;
  try {
    return new Intl.NumberFormat(undefined, {
      style: "currency",
      currency: money.currency,
      minimumFractionDigits: 0,
      maximumFractionDigits: 2,
    }).format(amount);
  } catch {
    return `${amount} ${money.currency}`;
  }
}
