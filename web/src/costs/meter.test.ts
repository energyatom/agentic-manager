// Story 5.6 (EXPERIENCE "Cost meter"): what the meter says for the budgets
// the server gave, which changes it announces, and that nothing it shows
// changes more than once a second. Written first.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import { Announcer, exactMoney, type Meter, meterOf, meterWords, Ticker } from "./meter";

const WEEK = "2026-12-28";

function budgets(
  spent: number,
  cap: number | null,
  over: { reserved?: number; ask?: boolean; unchecked?: number } = {},
): BudgetsDto {
  const reservedMicro = (over.reserved ?? 0) * 1_000_000;
  const settledMicro = spent * 1_000_000 - reservedMicro;
  const unchecked = over.unchecked ?? 0;
  const line = { currency: "INR", settledMicro, reservedMicro, unchecked };
  return {
    week: WEEK,
    alerts: [],
    caps: cap === null ? [] : [{ scope: "company_week", key: "", period: WEEK, capMicro: cap * 1_000_000, ...line }],
    companyWeek: { ...line, settledMicroUsd: 0, reservedMicroUsd: 0 },
    companyAsk: over.ask === true ? { id: "i1", title: "Stopped", body: "Raise it" } : null,
  };
}

const said = (b: BudgetsDto | null, running = false) => meterWords(meterOf(b, running), "en-IN");

describe("what the meter says", () => {
  it("at rest: settled plus reserved, of the cap", () => {
    expect(said(budgets(128, 600, { reserved: 28 }))).toEqual({ strong: "₹128", rest: " of ₹600 this week" });
  });
  it("while a run is active", () => {
    expect(said(budgets(149, 600), true)).toEqual({ strong: "₹149", rest: " of ₹600 · running" });
  });
  it("amber from 80%, with the real percent, never rounded up", () => {
    expect(meterOf(budgets(479.99, 600), false).kind).toBe("rest");
    expect(meterOf(budgets(480, 600), false).kind).toBe("amber");
    expect(said(budgets(486, 600), true)).toEqual({ strong: "₹486", rest: " of ₹600 · 81%" });
    expect(said(budgets(599.9, 600)).rest).toBe(" of ₹600 · 99%");
  });
  it("stopped at the cap, or when a run was stopped under it", () => {
    expect(said(budgets(600, 600))).toEqual({ strong: "Stopped at budget", rest: " · ₹600 of ₹600" });
    expect(said(budgets(590, 600, { ask: true }))).toEqual({ strong: "Stopped at budget", rest: " · ₹590 of ₹600" });
  });
  it("no company cap: the spend alone, never a percent", () => {
    expect(said(budgets(128, null))).toEqual({ strong: "₹128", rest: " this week" });
    expect(said(budgets(128, null), true)).toEqual({ strong: "₹128", rest: " this week · running" });
  });
  it("a cap of zero is reached at once", () => {
    expect(meterOf(budgets(0, 0), false).kind).toBe("stopped");
  });
  it("nothing read, or an amount not known in the company currency: says so, no figure", () => {
    expect(said(null)).toEqual({ strong: "Spend not known", rest: "" });
    expect(said(budgets(1, 600, { unchecked: 2 }))).toEqual({ strong: "Spend not known", rest: "" });
  });
  it("groups an amount by the page's locale", () => {
    expect(said(budgets(120_000, 600_000)).strong).toBe("₹1,20,000");
  });
});

describe("an exact amount in the Costs view", () => {
  it("keeps what a small amount holds", () => {
    expect(exactMoney(4_554, "EUR", "en-IE")).toBe("€0.004554");
    expect(exactMoney(120_000_000_000, "INR", "en-IN")).toBe("₹1,20,000");
    expect(exactMoney(1_520_000, "USD", "en-US")).toBe("$1.52");
    expect(exactMoney(0, "EUR", "en-IE")).toBe("€0");
  });
});

describe("what is announced", () => {
  const at = (spent: number, cap = 600) => meterOf(budgets(spent, cap), true);
  /** What is said for each of `meters`, one after the other in one week. */
  const heard = (...meters: Meter[]) => {
    const announcer = new Announcer();
    return meters.map((meter) => announcer.hear(meter, WEEK, "en-IN"));
  };
  const AMBER = "80% of this week's budget is used: ₹486 of ₹600.";
  const STOPPED = "Stopped at budget: ₹600 of ₹600 this week.";
  it("only a change to 80% and a change to stopped", () => {
    expect(heard(at(100), at(200), at(486), at(500), at(600), at(600))).toEqual([null, null, AMBER, null, STOPPED, null]);
    expect(heard(at(100), at(600), at(100))).toEqual([null, STOPPED, null]);
  });
  it("80% once for one cap, though a call that settles under its reservation goes back below it", () => {
    expect(heard(at(100), at(486), at(473), at(486))).toEqual([null, AMBER, null, null]);
    // A stop's cancelled ask, with the cap as it was.
    const asked = meterOf(budgets(500, 600, { ask: true }), false);
    expect(heard(asked, at(500))).toEqual([null, null]);
  });
  it("80% though an ask had stopped the company below it", () => {
    const asked = meterOf(budgets(420, 600, { ask: true }), false);
    expect(heard(at(100), asked, at(420), at(486))).toEqual([
      null,
      "Stopped at budget: ₹420 of ₹600 this week.",
      null,
      AMBER,
    ]);
  });
  it("again for a raised cap, and in a new week", () => {
    const raised = "80% of this week's budget is used: ₹600 of ₹700.";
    expect(heard(at(100), at(600), at(600, 700))).toEqual([null, STOPPED, raised]);
    expect(heard(at(100), at(486), at(600, 700))).toEqual([null, AMBER, raised]);
    const announcer = new Announcer();
    announcer.hear(at(486), WEEK, "en-IN");
    announcer.hear(at(0), "2027-01-04", "en-IN");
    expect(announcer.hear(at(486), "2027-01-04", "en-IN")).toBe(AMBER);
  });
  it("never what the page opened with, nor a failed read", () => {
    expect(heard(meterOf(null, false), at(600), meterOf(null, false), at(600))).toEqual([null, null, null, null]);
  });
});

describe("the ticker", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  const rig = (took: number, running: () => boolean) => {
    const shown: number[] = [];
    const ticker = new Ticker(async () => {
      await new Promise((done) => setTimeout(done, took));
      shown.push(Date.now());
      return running();
    });
    return { shown, ticker };
  };

  it("a burst of events shows a new figure at most once a second", async () => {
    const { shown, ticker } = rig(30, () => false);
    for (let i = 0; i < 60; i += 1) {
      ticker.ask();
      await vi.advanceTimersByTimeAsync(50);
    }
    await vi.advanceTimersByTimeAsync(3000);
    expect(shown.length).toBeGreaterThanOrEqual(3);
    for (let i = 1; i < shown.length; i += 1) expect(shown[i]! - shown[i - 1]!).toBeGreaterThanOrEqual(1000);
  });

  it("goes on by itself only while something runs", async () => {
    let running = true;
    const { shown, ticker } = rig(1, () => running);
    ticker.ask();
    await vi.advanceTimersByTimeAsync(5000);
    expect(shown.length).toBeGreaterThanOrEqual(4);
    running = false;
    await vi.advanceTimersByTimeAsync(1100);
    const rest = shown.length;
    await vi.advanceTimersByTimeAsync(10_000);
    expect(shown.length).toBe(rest);
  });

  it("stops with the page", async () => {
    const { shown, ticker } = rig(1, () => true);
    ticker.ask();
    await vi.advanceTimersByTimeAsync(1);
    ticker.stop();
    await vi.advanceTimersByTimeAsync(5000);
    expect(shown).toHaveLength(1);
  });
});
