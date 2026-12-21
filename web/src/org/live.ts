// Story 5.2 (D3, D4): what the chart shows that changes while it is open.
// Status comes from `step.updated` events (a step key and its status; the org
// read says which seats run which step keys); spend comes from the budgets
// read. Nothing here is invented: no figure means a dash, no event means idle.
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { SeatDto } from "../api/generated/SeatDto";

export interface LiveStep {
  stepKey: string;
  status: string;
}

export interface LiveState {
  /** Each step the events named, by step id, as it last stood. */
  steps: Readonly<Record<string, LiveStep>>;
}

export const EMPTY_LIVE: LiveState = { steps: {} };

export type StatusKind = "idle" | "running" | "failed";

export interface Status {
  kind: StatusKind;
  words: string;
}

function isStep(value: unknown): value is { id: string; stepKey: string; status: string } {
  if (typeof value !== "object" || value === null) return false;
  const { id, stepKey, status } = value as Record<string, unknown>;
  return typeof id === "string" && typeof stepKey === "string" && typeof status === "string";
}

/** Records one step as it stands (an event, or a run's detail read on load). */
export function applyStep(state: LiveState, step: unknown): LiveState {
  if (!isStep(step)) return state;
  const before = state.steps[step.id];
  if (before !== undefined && before.stepKey === step.stepKey && before.status === step.status) return state;
  return { steps: { ...state.steps, [step.id]: { stepKey: step.stepKey, status: step.status } } };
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
  const { kind, data } = frame as { kind?: unknown; data?: unknown };
  return kind === "step.updated" ? applyStep(state, data) : state;
}

export function seatStatus(seat: SeatDto, live: LiveState): Status {
  const mine = Object.values(live.steps).filter((s) => seat.stepKeys.includes(s.stepKey));
  if (mine.some((s) => s.status === "running")) return { kind: "running", words: "Working…" };
  if (mine.some((s) => s.status === "failed")) return { kind: "failed", words: "Failed" };
  return { kind: "idle", words: "Idle" };
}

export function teamStatus(seats: SeatDto[], live: LiveState): Status {
  if (seats.length === 0) return { kind: "idle", words: "No seats yet." };
  const all = seats.map((s) => seatStatus(s, live).kind);
  const working = all.filter((k) => k === "running").length;
  if (all.includes("failed")) return { kind: "failed", words: "A step failed" };
  if (working > 0) return { kind: "running", words: `${working} working` };
  return { kind: "idle", words: "Idle" };
}

export interface Money {
  micro: number;
  currency: string;
}

/** A seat's settled spend this week: its `seat_week` line; none when it has no weekly cap. */
export function seatSpend(budgets: BudgetsDto | null, seatId: string): Money | null {
  const line = budgets?.caps.find((c) => c.scope === "seat_week" && c.key === seatId);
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
