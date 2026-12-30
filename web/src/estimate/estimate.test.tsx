// @vitest-environment happy-dom
// Epic org-seats-ui story 7 (R12; EXPERIENCE "Estimate line"; mockups/
// key-workflow-run.html §1, §3): an estimate in words, always a range with its
// basis, and the actual against it. Written first.
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { CapWarningDto } from "../api/generated/CapWarningDto";
import type { EstimateDto } from "../api/generated/EstimateDto";
import type { LastRunDto } from "../api/generated/LastRunDto";
import { EstimateLine } from "./EstimateLine";
import { EstimateVsActual } from "./EstimateVsActual";
import { capWords, estimateWords, rangeWords, verdictWords } from "./estimate";

afterEach(cleanup);

const M = 1_000_000;
const est = (low: number, high: number, over: Partial<EstimateDto> = {}): EstimateDto => ({
  lowMicro: Math.round(low * M),
  highMicro: Math.round(high * M),
  currency: "INR",
  basedOnRuns: 0,
  modelCallsOnly: false,
  ...over,
});
const LOCALE = "en-IN";

describe("the range", () => {
  it("rounds outwards: whole units from 10 up, two decimals under", () => {
    expect(rangeWords(est(1300.4, 4999.2), LOCALE)).toBe("₹1,300–5,000");
    expect(rangeWords(est(0.031, 0.114), LOCALE)).toBe("₹0.03–0.12");
    expect(rangeWords(est(0.004, 0.005), LOCALE)).toBe("₹0–0.01");
    expect(rangeWords(est(9.5, 10), LOCALE)).toBe("₹9–10");
  });
  it("keeps the sign where the language puts it", () => {
    expect(rangeWords(est(1300, 5000, { currency: "EUR" }), "de-DE").replace(/\s/g, " ")).toBe("1.300–5.000 €");
  });
  it("says what it rests on", () => {
    expect(estimateWords(est(80, 120), LOCALE)).toEqual({ range: "About ₹80–120", basis: "rough, no history" });
    expect(estimateWords(est(80, 120, { basedOnRuns: 3 }), LOCALE).basis).toBe("based on your last 3 runs");
    expect(estimateWords(est(0, 0, { basedOnRuns: 3 }), LOCALE)).toEqual({ range: "About ₹0", basis: "no model spend" });
  });
  it("says it leaves a paid tool's cost out (story 12.25)", () => {
    const only = { modelCallsOnly: true };
    expect(estimateWords(est(80, 120, only), LOCALE).basis).toBe("rough, no history; model calls only");
    expect(estimateWords(est(0, 0, only), LOCALE).basis).toBe("no model spend; paid tools are not counted");
  });
});

describe("the cap it may stop at", () => {
  const cap = (over: Partial<CapWarningDto>): CapWarningDto => ({
    scope: "run",
    key: "",
    capMicro: 150 * M,
    leftMicro: 150 * M,
    ...over,
  });
  const names = new Map([["s1", "Scout"]]);
  it("names a cap of one run, and what a week's or month's leaves", () => {
    const words = (over: Partial<CapWarningDto>) => capWords(cap(over), "INR", names, LOCALE);
    expect(words({})).toBe("May stop at the ₹150 run cap.");
    expect(words({ scope: "seat_run", key: "s1" })).toBe("May stop at Scout's ₹150 run cap.");
    expect(words({ scope: "seat_week", key: "s1", leftMicro: 12.349 * M })).toBe(
      "May stop at Scout's ₹150 weekly cap (₹12.34 left).",
    );
    expect(words({ scope: "workflow_month", key: "w", leftMicro: 0 })).toBe(
      "May stop at this workflow's ₹150 monthly cap (₹0 left).",
    );
    expect(words({ scope: "company_week", leftMicro: 20 * M })).toBe(
      "May stop at the company's ₹150 weekly cap (₹20 left).",
    );
  });
  it("is part of the line, in text", () => {
    render(<EstimateLine id="e" estimate={est(100, 200)} warning={cap({})} seats={names} locale={LOCALE} />);
    expect(screen.getByTestId("estimate-line").textContent).toBe(
      "About ₹100–200 · rough, no history May stop at the ₹150 run cap.",
    );
  });
  it("without an estimate the line says so", () => {
    render(<EstimateLine id="e" estimate={null} warning={null} seats={names} locale={LOCALE} />);
    expect(screen.getByTestId("estimate-line").textContent).toBe("No estimate for this run.");
  });
});

describe("the actual against the estimate", () => {
  const run = (over: Partial<LastRunDto>): LastRunDto => ({
    id: "r1",
    status: "succeeded",
    finishedAt: "2026-12-28T10:00:00.000Z",
    estimate: est(80, 120),
    actualMicro: 96 * M,
    currency: "INR",
    ...over,
  });
  const words = (over: Partial<LastRunDto>) => {
    cleanup();
    const { container } = render(<EstimateVsActual run={run(over)} locale={LOCALE} />);
    return container.textContent;
  };
  it("says inside, above or below the range as it was shown", () => {
    expect(verdictWords(est(80, 120), 96 * M, LOCALE)).toBe("Inside the range.");
    expect(verdictWords(est(80, 120), 134 * M, LOCALE)).toBe("₹14 above the range.");
    expect(verdictWords(est(80, 120), 75.5 * M, LOCALE)).toBe("₹4.50 below the range.");
    // Its shown top is ₹0.12.
    expect(verdictWords(est(0.03, 0.114), 0.118 * M, LOCALE)).toBe("Inside the range.");
    expect(verdictWords(est(0.03, 0.12), 0.123 * M, LOCALE)).toBe("Less than ₹0.01 above the range.");
  });
  it("shows estimate, actual and verdict", () => {
    expect(words({})).toBe("Estimate ₹80–120 · Actual ₹96Inside the range.");
    expect(words({ estimate: est(0, 0), actualMicro: 0 })).toBe("Estimate ₹0 · Actual ₹0Inside the range.");
    expect(words({ actualMicro: 0.004 * M, estimate: null })).toBe("Actual less than ₹0.01");
  });
  it("gives no verdict where there is none to give", () => {
    expect(words({ estimate: null })).toBe("Actual ₹96");
    expect(words({ actualMicro: null })).toBe("Estimate ₹80–120 · Actual not known");
    expect(words({ currency: "EUR" })).toBe("Estimate ₹80–120 · Actual €96");
    expect(words({ status: "failed" })).toBe("Failed · Estimate ₹80–120 · Actual ₹96");
    expect(words({ status: "cancelled", estimate: null, actualMicro: 0 })).toBe("Cancelled · Actual ₹0");
  });
});
