// Story 5.2: live status from the events socket and spend from the budgets
// read (plan D3, D4). Written first.
import { describe, expect, it } from "vitest";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import {
  applyEvent,
  EMPTY_LIVE,
  moneyWords,
  seatSpend,
  seatStatus,
  teamSpend,
  teamStatus,
} from "./live";
import { seat } from "./testOrg";

const gather = seat("a", { stepKeys: ["gather"] });
const other = seat("b", { stepKeys: ["summarise"] });

function step(id: string, stepKey: string, status: string) {
  return JSON.stringify({ seq: 1, kind: "step.updated", data: { id, runId: "r1", stepKey, seq: 1, status } });
}

function budgets(lines: Array<[string, string, number]>): BudgetsDto {
  return {
    caps: lines.map(([scope, key, settled]) => ({
      scope,
      key,
      period: "2026-W52",
      currency: "INR",
      settledMicro: settled,
      reservedMicro: 0,
      capMicro: 600_000_000,
      unchecked: 0,
    })),
    alerts: [],
  };
}

describe("seat status from step events", () => {
  it("a running step makes the seats that run its key work, and only them", () => {
    const live = applyEvent(EMPTY_LIVE, step("s1", "gather", "running"));
    expect(seatStatus(gather, live)).toEqual({ kind: "running", words: "Working…" });
    expect(seatStatus(other, live)).toEqual({ kind: "idle", words: "Idle" });
  });

  it("a finished step is idle again and a failed one says so", () => {
    let live = applyEvent(EMPTY_LIVE, step("s1", "gather", "running"));
    live = applyEvent(live, step("s1", "gather", "succeeded"));
    expect(seatStatus(gather, live).kind).toBe("idle");
    live = applyEvent(live, step("s1", "gather", "failed"));
    expect(seatStatus(gather, live)).toEqual({ kind: "failed", words: "Failed" });
    live = applyEvent(live, step("s2", "gather", "running"));
    expect(seatStatus(gather, live).kind).toBe("running");
  });

  it("ignores frames that are not step events, and malformed ones", () => {
    expect(applyEvent(EMPTY_LIVE, JSON.stringify({ seq: 2, kind: "run.updated", data: {} }))).toBe(EMPTY_LIVE);
    expect(applyEvent(EMPTY_LIVE, "not json")).toBe(EMPTY_LIVE);
    expect(applyEvent(EMPTY_LIVE, JSON.stringify({ kind: "step.updated", data: { id: 3 } }))).toBe(EMPTY_LIVE);
    expect(applyEvent(EMPTY_LIVE, 42)).toBe(EMPTY_LIVE);
  });

  it("a team says how many of its seats are working, or that a step failed, or that it is idle", () => {
    const seats = [gather, other];
    expect(teamStatus(seats, EMPTY_LIVE)).toEqual({ kind: "idle", words: "Idle" });
    const running = applyEvent(EMPTY_LIVE, step("s1", "gather", "running"));
    expect(teamStatus(seats, running)).toEqual({ kind: "running", words: "1 working" });
    const failed = applyEvent(running, step("s2", "summarise", "failed"));
    expect(teamStatus(seats, failed)).toEqual({ kind: "failed", words: "A step failed" });
    expect(teamStatus([], EMPTY_LIVE)).toEqual({ kind: "idle", words: "No seats yet." });
  });
});

describe("spend from the budgets read", () => {
  it("a seat's figure is its seat_week line's settled amount; no line means no figure", () => {
    const read = budgets([
      ["seat_week", "a", 66_000_000],
      ["seat_week", "b", 0],
      ["run", "a", 5_000_000],
    ]);
    expect(seatSpend(read, "a")).toEqual({ micro: 66_000_000, currency: "INR" });
    expect(seatSpend(read, "b")).toEqual({ micro: 0, currency: "INR" });
    expect(seatSpend(read, "c")).toBeNull();
    expect(seatSpend(null, "a")).toBeNull();
  });

  it("a team adds the seats it has figures for, and has none when no seat does", () => {
    const read = budgets([
      ["seat_week", "a", 66_000_000],
      ["seat_week", "b", 4_000_000],
    ]);
    expect(teamSpend(read, ["a", "b", "c"])).toEqual({ micro: 70_000_000, currency: "INR" });
    expect(teamSpend(read, ["c"])).toBeNull();
  });

  it("says a figure in the company currency, shows zero as a figure, and a dash for none", () => {
    expect(moneyWords({ micro: 66_000_000, currency: "INR" })).toMatch(/66/);
    expect(moneyWords({ micro: 0, currency: "INR" })).toMatch(/0/);
    expect(moneyWords({ micro: 0, currency: "INR" })).not.toBe("—");
    expect(moneyWords(null)).toBe("—");
  });
});
