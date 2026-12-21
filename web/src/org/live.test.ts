// Story 5.2: live status from the events socket and spend from the budgets
// read (plan D3, D4). Written first.
import { describe, expect, it } from "vitest";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import {
  applyEvent,
  applyRead,
  EMPTY_LIVE,
  endRunningBefore,
  moneyWords,
  seatSpend,
  seatStatus,
  teamSpend,
  teamStatus,
  weekStart,
} from "./live";
import { seat } from "./testOrg";

const gather = seat("a", { stepKeys: ["gather"] });
const other = seat("b", { stepKeys: ["summarise"] });

/** An events frame; `at` is the frame's `seq` (the step's own `seq` is a different number). */
function step(id: string, stepKey: string, status: string, at = 1) {
  return JSON.stringify({ seq: at, kind: "step.updated", data: { id, runId: "r1", stepKey, seq: 1, status } });
}

const NOW = new Date("2026-12-23T10:00:00Z"); // a Wednesday; its week starts Monday 2026-12-21
const THIS_WEEK = "2026-12-21";

function budgets(lines: Array<[string, string, number]>, period = THIS_WEEK): BudgetsDto {
  return {
    caps: lines.map(([scope, key, settled]) => ({
      scope,
      key,
      period,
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

  it("an older event never overwrites a newer one (frames can arrive out of order)", () => {
    let live = applyEvent(EMPTY_LIVE, step("s1", "gather", "succeeded", 9));
    live = applyEvent(live, step("s1", "gather", "running", 4)); // older: seq 4 < 9
    expect(seatStatus(gather, live).kind).toBe("idle");
    live = applyEvent(live, step("s1", "gather", "failed", 12));
    expect(seatStatus(gather, live).kind).toBe("failed");
    live = applyEvent(live, step("s1", "gather", "running", 10)); // still older than 12
    expect(seatStatus(gather, live).kind).toBe("failed");
  });

  it("a frame with no seq still applies (nothing to compare), and a replayed one changes nothing", () => {
    const bare = JSON.stringify({ kind: "step.updated", data: { id: "s1", runId: "r1", stepKey: "gather", status: "running" } });
    const live = applyEvent(EMPTY_LIVE, bare);
    expect(seatStatus(gather, live).kind).toBe("running");
    const once = applyEvent(EMPTY_LIVE, step("s1", "gather", "running", 5));
    expect(applyEvent(once, step("s1", "gather", "running", 5))).toBe(once);
  });

  it("a read taken from the server (a reconnect) does not overwrite an event that arrived after the read began", () => {
    const floor = 7; // the newest event seq seen when the read began
    let live = applyEvent(EMPTY_LIVE, step("s1", "gather", "succeeded", 8)); // arrived while the read was out
    live = applyRead(live, [{ id: "s1", stepKey: "gather", status: "running" }], floor);
    expect(seatStatus(gather, live).kind).toBe("idle");
    // A read does fill in a step no event has named.
    live = applyRead(live, [{ id: "s2", stepKey: "summarise", status: "running" }], floor);
    expect(seatStatus(other, live).kind).toBe("running");
  });

  it("after a reconnect, a step held as running that the fresh read no longer lists is not shown as running", () => {
    let live = applyEvent(EMPTY_LIVE, step("s1", "gather", "running", 3));
    live = applyEvent(live, step("s2", "summarise", "running", 4));
    const floor = live.seq;
    expect(floor).toBe(4);
    live = applyRead(live, [{ id: "s2", stepKey: "summarise", status: "running" }], floor);
    live = endRunningBefore(live, ["s2"], floor);
    expect(seatStatus(gather, live).kind).toBe("idle");
    expect(seatStatus(other, live).kind).toBe("running");
    // A step that started after the read began is left alone.
    live = applyEvent(live, step("s3", "gather", "running", 9));
    expect(endRunningBefore(live, ["s2"], floor)).toBe(live);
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
    expect(seatSpend(read, "a", NOW)).toEqual({ micro: 66_000_000, currency: "INR" });
    expect(seatSpend(read, "b", NOW)).toEqual({ micro: 0, currency: "INR" });
    expect(seatSpend(read, "c", NOW)).toBeNull();
    expect(seatSpend(null, "a", NOW)).toBeNull();
  });

  it("names this week by its Monday and uses only the seat_week line of this week, never an older one", () => {
    expect(weekStart(NOW)).toBe(THIS_WEEK);
    expect(weekStart(new Date("2026-12-21T00:00:00Z"))).toBe(THIS_WEEK);
    expect(weekStart(new Date("2026-12-27T23:59:00Z"))).toBe(THIS_WEEK);
    const old = budgets([["seat_week", "a", 5_000_000]], "2026-12-14").caps;
    const current = budgets([["seat_week", "a", 66_000_000]]).caps;
    expect(seatSpend({ caps: [...old, ...current], alerts: [] }, "a", NOW)).toEqual({ micro: 66_000_000, currency: "INR" });
    expect(seatSpend({ caps: [...current, ...old], alerts: [] }, "a", NOW)).toEqual({ micro: 66_000_000, currency: "INR" });
    expect(seatSpend({ caps: old, alerts: [] }, "a", NOW)).toBeNull();
    expect(seatSpend(budgets([["seat_week", "a", 1_000_000]], "not a date"), "a", NOW)).toBeNull();
  });

  it("allows a day either side for a week that starts by another clock than UTC", () => {
    const sundayNight = new Date("2026-12-20T23:00:00Z"); // Monday already, a few hours east
    expect(seatSpend(budgets([["seat_week", "a", 1_000_000]]), "a", sundayNight)).toEqual({ micro: 1_000_000, currency: "INR" });
  });

  it("a team adds the seats it has figures for, and has none when no seat does", () => {
    const read = budgets([
      ["seat_week", "a", 66_000_000],
      ["seat_week", "b", 4_000_000],
    ]);
    expect(teamSpend(read, ["a", "b", "c"], NOW)).toEqual({ micro: 70_000_000, currency: "INR" });
    expect(teamSpend(read, ["c"], NOW)).toBeNull();
  });

  it("says a figure in the company currency, shows zero as a figure, and a dash for none", () => {
    expect(moneyWords({ micro: 66_000_000, currency: "INR" })).toMatch(/66/);
    expect(moneyWords({ micro: 0, currency: "INR" })).toMatch(/0/);
    expect(moneyWords({ micro: 0, currency: "INR" })).not.toBe("—");
    expect(moneyWords(null)).toBe("—");
  });
});
