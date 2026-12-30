// @vitest-environment happy-dom
// Story 5.6 (mockups/key-models-doctor-history.html §1, Costs): the Costs view
// over a fake API. That its numbers are `agentic status`'s is proven on a real
// server (rule_11_costs_route.rs, web/e2e/cost-meter.spec.ts). Written first.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { CostsDto } from "../api/generated/CostsDto";
import type { SpendDto } from "../api/generated/SpendDto";
import { Costs } from "./Costs";

afterEach(cleanup);

const WEEK = "2026-12-28";
const M = 1_000_000;

const spend = (inr: number, over: Partial<SpendDto> = {}): SpendDto => ({
  company: [{ currency: "INR", micro: inr * M }],
  unknown: false,
  usdMicro: (inr * M) / 100,
  inputTokens: 1200,
  outputTokens: 300,
  millis: 61_000,
  calls: 2,
  serviceCalls: 0,
  local: false,
  ...over,
});
const local = spend(0, { local: true, inputTokens: 50_000, outputTokens: 2_000, millis: 660_000 });
const team = (inr: number) => [{ key: "desk", spend: spend(inr) }];

const COSTS: CostsDto = {
  currency: "INR",
  week: WEEK,
  month: "2026-12",
  thisWeek: {
    total: spend(120_000),
    seats: [{ key: "scout", spend: spend(120_000) }, { key: "clerk", spend: local }],
    teams: team(120_000),
    sources: [],
  },
  thisMonth: {
    total: spend(150_000),
    seats: [{ key: "scout", spend: spend(150_000) }],
    teams: team(150_000),
    sources: [],
  },
  weeks: [{ key: "2026-12-21", spend: spend(30_000) }, { key: WEEK, spend: spend(120_000) }],
  runs: [{ id: "r1", workflow: "hello", status: "succeeded", createdAt: "2026-12-28T10:00:00.000Z", spend: spend(120_000) }],
  runsTotal: 1,
  reserved: spend(0, { calls: 0 }),
};

const cap = (scope: string, key: string, capInr: number) => ({
  scope,
  key,
  period: WEEK,
  currency: "INR",
  settledMicro: 120_000 * M,
  reservedMicro: 0,
  capMicro: capInr * M,
  unchecked: 0,
});
const BUDGETS: BudgetsDto = {
  week: WEEK,
  alerts: [],
  caps: [cap("company_week", "", 600_000), cap("seat_week", "scout", 240_000)],
  companyWeek: {
    currency: "INR",
    settledMicro: 120_000 * M,
    reservedMicro: 0,
    settledMicroUsd: 1_200 * M,
    reservedMicroUsd: 0,
    unchecked: 0,
  },
  companyAsk: null,
};
const NAMES = { seats: new Map([["scout", "Scout"], ["clerk", "Clerk"]]), teams: new Map([["desk", "The desk"]]) };

const api = (data: CostsDto | null): Api => ({
  get: async <T,>() =>
    (data === null
      ? { ok: false, error: { code: "x", message: "It cannot be read." } }
      : { ok: true, status: 200, data }) as Answer<T>,
  post: async () => {
    throw new Error("the view only reads");
  },
});

const show = async (data: CostsDto = COSTS, budgets: BudgetsDto | null = BUDGETS) => {
  render(<Costs api={api(data)} budgets={budgets} names={NAMES} locale="en-IN" />);
  await screen.findByRole("table", { name: "By seat, this week" });
};
const row = (name: string) => screen.getByRole("row", { name: new RegExp(`^${name}`) });

describe("the Costs view", () => {
  it("shows this week by seat and team, with each cap and how much of it is used", async () => {
    await show();
    const card = screen.getByTestId("costs-spent").textContent;
    expect(card).toContain("₹1,20,000");
    expect(card).toContain("of ₹6,00,000 company budget");
    expect(within(row("Scout")).getByText("₹1,20,000")).toBeTruthy();
    expect(within(row("Scout")).getByText("₹2,40,000")).toBeTruthy();
    expect(within(row("Scout")).getByText("50%")).toBeTruthy();
    expect(within(screen.getByRole("table", { name: "By team, this week" })).getByText("The desk")).toBeTruthy();
  });

  it("lists what paid services cost by Source, in units, with no tokens (story 12.25)", async () => {
    await show();
    expect(screen.queryByRole("table", { name: "By Source, this week" })).toBeNull();
    cleanup();
    const service = { calls: 2, serviceCalls: 2, inputTokens: 0, outputTokens: 0 };
    const sources = [
      {
        source: "prices",
        service: "crawly",
        unit: "credit",
        units: 1_250,
        spend: spend(50, service),
        excess: [{ currency: "INR", micro: 30 * M }],
        excessMicroUsd: 3 * M,
      },
      { source: "news", service: "crawly", unit: "credit", units: 1, spend: spend(1, service), excess: [], excessMicroUsd: 0 },
    ];
    const seats = [{ key: "scout", spend: spend(50, service) }];
    const mixed = [{ key: "desk", spend: spend(90, { calls: 3, serviceCalls: 1 }) }];
    await show({ ...COSTS, thisWeek: { ...COSTS.thisWeek, seats, teams: mixed, sources } });
    const table = screen.getByRole("table", { name: "By Source, this week" });
    const prices = within(table).getByRole("row", { name: /^prices/ }).textContent ?? "";
    for (const words of ["crawly", "1,250 credit", "₹50", "₹30 above what was reserved"]) expect(prices).toContain(words);
    const news = within(table).getByRole("row", { name: /^news/ }).textContent ?? "";
    expect(news).not.toContain("above");
    expect(table.textContent).not.toContain("tokens");
    // A seat whose every call was a service's has no tokens to show.
    expect(row("Scout").textContent).not.toContain("tokens");
    expect(row("The desk").textContent).toContain("1,500 tokens");
    fireEvent.click(screen.getByRole("button", { name: "$ USD" }));
    expect(table.textContent).toContain("$3 above what was reserved");
    fireEvent.click(screen.getByRole("button", { name: "This month" }));
    expect(screen.queryByRole("table", { name: /^By Source/ })).toBeNull();
  });

  it("shows how much of each workflow's cap is used, and no such table without one", async () => {
    await show();
    expect(screen.queryByRole("table", { name: "Workflow caps, this week" })).toBeNull();
    cleanup();
    await show(COSTS, { ...BUDGETS, caps: [...BUDGETS.caps, cap("workflow_week", "hello", 480_000)] });
    const table = screen.getByRole("table", { name: "Workflow caps, this week" });
    expect(within(table).getByRole("row", { name: /^hello/ }).textContent).toContain("₹4,80,000");
    expect(within(table).getByText("25%")).toBeTruthy();
  });

  it("a local call costs nothing and keeps its tokens and time", async () => {
    await show();
    const clerk = row("Clerk").textContent ?? "";
    for (const words of ["₹0", "52,000 tokens", "11m", "on this Mac"]) expect(clerk).toContain(words);
  });

  it("switches to USD and back; a cap stays in the company currency", async () => {
    await show();
    fireEvent.click(screen.getByRole("button", { name: "$ USD" }));
    expect(screen.getByRole("button", { name: "$ USD" }).getAttribute("aria-pressed")).toBe("true");
    expect(within(row("Scout")).getByText("$1,200")).toBeTruthy();
    expect(within(row("Scout")).getByText("₹2,40,000")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "₹ INR" }));
    expect(within(row("Scout")).getByText("₹1,20,000")).toBeTruthy();
  });

  it("no toggle when the company pays in USD", async () => {
    await show({ ...COSTS, currency: "USD" });
    expect(screen.queryByRole("group", { name: "Currency" })).toBeNull();
  });

  it("shows the month with its weeks, and the runs", async () => {
    await show();
    fireEvent.click(screen.getByRole("button", { name: "This month" }));
    expect(within(row("Scout")).getByText("₹1,50,000")).toBeTruthy();
    expect(within(screen.getByRole("table", { name: "By week" })).getAllByRole("row")).toHaveLength(3);
    fireEvent.click(screen.getByRole("button", { name: "Runs" }));
    expect(within(screen.getByRole("table", { name: "By run" })).getByText("₹1,20,000")).toBeTruthy();
    expect(row("hello")).toBeTruthy();
  });

  it("says when the runs listed are not every run (DR-495), and says nothing when they are", async () => {
    await show();
    fireEvent.click(screen.getByRole("button", { name: "Runs" }));
    expect(screen.queryByText(/The newest/)).toBeNull();
    cleanup();
    await show({ ...COSTS, runsTotal: 1_250 });
    fireEvent.click(screen.getByRole("button", { name: "Runs" }));
    expect(screen.getByText("The newest 1 of 1,250 runs.")).toBeTruthy();
  });

  it("an amount that is not known in the company currency is a dash, not zero", async () => {
    const unknown = spend(0, { company: [], unknown: true, usdMicro: 5 * M });
    await show({ ...COSTS, thisWeek: { ...COSTS.thisWeek, seats: [{ key: "scout", spend: unknown }] } });
    expect(row("Scout").textContent).toContain("—");
    expect(row("Scout").textContent).not.toContain("₹0");
  });

  it("names spend that no run made, so the tables add up to the card", async () => {
    const companyWeek = { ...BUDGETS.companyWeek, settledMicro: 120_500 * M, settledMicroUsd: 1_205 * M };
    await show(COSTS, { ...BUDGETS, companyWeek });
    expect(screen.getByText("₹500 more went on checking models and on the Assistant.")).toBeTruthy();
  });

  it("shows the ask that stops the company, and how to answer it", async () => {
    const companyAsk = { id: "i1", title: "Stopped at the company week", body: "Raise it once or leave it stopped." };
    await show(COSTS, { ...BUDGETS, companyAsk });
    const ask = screen.getByRole("region", { name: "Stopped at budget" });
    expect(ask.textContent).toContain("Raise it once or leave it stopped.");
    // `agentic gate` refuses while a server holds the project.
    expect(ask.textContent).toContain("Stop agentic serve first, then answer it in the terminal: agentic gate i1");
  });

  it("reads again by itself: a free call moves no budget, and a failed read comes back", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      let data: CostsDto | null = null;
      const one: Api = { ...api(null), get: (path: string) => api(data).get(path) };
      render(<Costs api={one} budgets={BUDGETS} names={NAMES} locale="en-IN" />);
      await screen.findByRole("alert");
      data = COSTS;
      await act(async () => void (await vi.advanceTimersByTimeAsync(4100)));
      expect(screen.queryByRole("alert")).toBeNull();
      expect(row("Clerk").textContent).toContain("52,000 tokens");
      const more = { ...local, inputTokens: 60_000 };
      data = { ...COSTS, thisWeek: { ...COSTS.thisWeek, seats: [{ key: "clerk", spend: more }] } };
      await act(async () => void (await vi.advanceTimersByTimeAsync(4100)));
      expect(row("Clerk").textContent).toContain("62,000 tokens");
    } finally {
      vi.useRealTimers();
    }
  });

  it("says why when it cannot be read, with no figure", async () => {
    render(<Costs api={api(null)} budgets={BUDGETS} names={NAMES} locale="en-IN" />);
    expect((await screen.findByRole("alert")).textContent).toContain("It cannot be read.");
    expect(screen.queryByRole("table")).toBeNull();
  });
});
