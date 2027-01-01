// @vitest-environment happy-dom
// Story 5.6, review round 1: the reads behind the meter when one of them
// fails, and what the ring and the poll do.
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import { EventBus } from "../api/events";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { StopStateDto } from "../api/generated/StopStateDto";
import { CostMeter, type Spending, useSpending } from "./CostMeter";

const WEEK = "2026-12-28";
const M = 1_000_000;
const line = { currency: "INR", settledMicro: 128 * M, reservedMicro: 0, unchecked: 0 };
const budgets = (): BudgetsDto => ({
  week: WEEK,
  alerts: [],
  caps: [{ scope: "company_week", key: "", period: WEEK, capMicro: 600 * M, ...line }],
  companyWeek: { ...line, settledMicroUsd: 0, reservedMicroUsd: 0 },
  companyAsk: null,
});
const RUNS: StopStateDto = {
  held: false,
  heldUntilRestart: false,
  queuedCancelOwed: false,
  runningWorkflows: 1,
  branchesInFlight: 0,
  approvedCalls: 0,
  queuedRuns: 0,
  waitingRuns: 0,
  interruptedRuns: 0,
  activeSchedules: 0,
  stoppedSchedules: 0,
};

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function rig() {
  const down = { stop: false, budgets: false };
  let latest: Spending | null = null;
  const no: Answer<unknown> = { ok: false, error: { code: "x", message: "no" } as never };
  const api: Api = {
    get: async <T,>(path: string) => {
      const [failed, data] = path === "/api/v1/stop" ? [down.stop, RUNS] : [down.budgets, budgets()];
      return (failed ? no : { ok: true, status: 200, data }) as Answer<T>;
    },
    post: async () => {
      throw new Error("the meter only reads");
    },
  };
  const bus = new EventBus();
  function Page() {
    latest = useSpending(api, bus, 0);
    return <CostMeter spending={latest} onOpen={() => {}} />;
  }
  render(<Page />);
  return { down, now: () => latest! };
}
const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const meter = () => screen.getByTestId("cost-meter");

describe("the reads behind the meter", () => {
  it("a failed read of what runs keeps the meter running, and says the counts are not known", async () => {
    const { down, now } = rig();
    await wait(10);
    expect(meter().textContent).toContain("running");
    expect(meter().dataset.running).toBe("true");
    expect(now().stopRead).toBe(true);
    down.stop = true;
    await wait(1100);
    expect(meter().textContent).toContain("running");
    expect(now().stopRead).toBe(false);
    // What was read last still says whether a stop holds.
    expect(now().stop).toEqual(RUNS);
    down.stop = false;
    await wait(1100);
    expect(now().stopRead).toBe(true);
  });

  it("figures that did not change are the same object, so Costs does not read again", async () => {
    const { now } = rig();
    await wait(10);
    const first = now().budgets;
    expect(first).not.toBeNull();
    await wait(3000);
    expect(now().budgets).toBe(first);
  });

  it("a figure that could not be read comes back with the next poll", async () => {
    const { down, now } = rig();
    down.budgets = true;
    await wait(1100);
    expect(meter().textContent).toContain("Spend not known");
    down.budgets = false;
    act(() => now().refresh());
    await wait(1100);
    expect(meter().textContent).toContain("₹128");
  });
});
