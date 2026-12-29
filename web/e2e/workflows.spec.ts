// Story 5.7 (R12; EXPERIENCE "Workflows list", "Estimate line";
// mockups/key-workflow-run.html §1, §3; prd SM-6): the Workflows list with each
// workflow's estimate, Run now by keyboard, its last run against the estimate,
// and the schedules' own Resume, end to end on the test server (./server.ts).
// Written first.
import type { Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { activateSchedules, answers, goTo, openMeterCo, schedules, startRun, succeeds } from "./meter";
import { expect, test } from "./server";

test.use({ project: "meter-seats", answers: answers(100), locale: "en-IN" });

const row = (page: Page, name: string) =>
  page
    .getByRole("main")
    .getByRole("listitem")
    .filter({ has: page.getByRole("heading", { level: 2, name, exact: true }) });
const estimate = (page: Page, name: string) => row(page, name).getByTestId("estimate-line");
const runNow = (page: Page, name: string) => row(page, name).getByRole("button", { name: `Run now, ${name}`, exact: true });

async function axeClean(page: Page, what: string) {
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    const found = await (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    expect(found.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`), what).toEqual([]);
  }
}

test("a rough range first, Run now by Cmd+Return and Return, then a range from three runs, and a model change moves it", async ({
  page,
  served,
  request,
}) => {
  await openMeterCo(page, served);
  await goTo(page, "Workflows");

  // 13 to 50 tokens at ₹100 each; a model on this Mac costs nothing.
  await expect(estimate(page, "tick")).toHaveText("About ₹1,300–5,000 · rough, no history");
  await expect(estimate(page, "slow")).toHaveText("About ₹0 · no model spend");
  await expect(row(page, "tick")).toContainText("Not run yet");
  await expect(row(page, "tick")).toContainText("The desk");
  // The top passes the cap: said, and nothing written.
  const file = () => readFileSync(join(served.project, "workflows", "capped.yaml"), "utf8");
  const before = file();
  await expect(estimate(page, "capped")).toContainText("May stop at the ₹4,000 run cap.");
  await expect(runNow(page, "capped")).toBeEnabled();
  expect(file()).toBe(before);
  await axeClean(page, "the list");

  // Cmd+Return takes the focus to Run now, which says its estimate; Return starts.
  await row(page, "tick").getByRole("heading").click();
  await runNow(page, "tick").focus();
  await runNow(page, "tick").blur();
  await page.keyboard.press("Meta+Enter");
  await expect(runNow(page, "tick")).toBeFocused();
  await expect(runNow(page, "tick")).toHaveAccessibleDescription("About ₹1,300–5,000 · rough, no history");
  await page.keyboard.press("Enter");
  await expect(row(page, "tick")).toContainText("Estimate ₹1,300–5,000 · Actual ₹10,000", { timeout: 15_000 });
  await expect(row(page, "tick")).toContainText("₹5,000 above the range.");

  for (let n = 0; n < 2; n += 1) await succeeds(request, served, await startRun(request, served, "tick"));
  await expect(estimate(page, "tick")).toHaveText("About ₹9,000–11,000 · based on your last 3 runs");
  await succeeds(request, served, await startRun(request, served, "tick"));
  await expect(row(page, "tick")).toContainText("Estimate ₹9,000–11,000 · Actual ₹10,000");
  await expect(row(page, "tick")).toContainText("Inside the range.");
  await axeClean(page, "after runs");

  // The sheet opens over any page; its model change moves the line.
  await page.evaluate(() => {
    window.location.hash = "seat=scout";
  });
  const sheet = page.getByRole("dialog", { name: "Scout seat sheet" });
  await sheet.getByRole("button", { name: /^Model: / }).click();
  await page.getByRole("dialog", { name: "Choose a model" }).getByRole("option", { name: "example-small" }).click();
  await expect(estimate(page, "tick")).toHaveText("About ₹0 · no model spend");
  await page.keyboard.press("Escape");

  // Of the four runs, only the one pressed here is recorded as the app's.
  await goTo(page, "Settings");
  const entries = page.getByRole("list", { name: "History" }).getByRole("listitem");
  await expect(entries.filter({ hasText: "Run started from the app" })).toHaveCount(1);
});

test("a schedule paused by Stop everything says so and resumes on its own; the release opens the list", async ({
  page,
  served,
  request,
}) => {
  await openMeterCo(page, served);
  activateSchedules(served);
  await goTo(page, "Workflows");
  await expect(row(page, "early")).toContainText("Next run");

  await page.keyboard.press("Meta+.");
  await expect(page.getByRole("dialog", { name: "Stop everything?" })).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(row(page, "early")).toContainText("Paused by Stop everything");
  await expect(row(page, "early")).not.toContainText("Next run");
  await expect(page.getByRole("button", { name: "Resume all" })).toHaveCount(0);
  await axeClean(page, "paused");

  await goTo(page, "Org");
  await page.getByRole("button", { name: "Release…" }).click();
  await page
    .getByRole("dialog", { name: "Release Stop everything?" })
    .getByRole("button", { name: "Release", exact: true })
    .click();
  await expect(page.getByText("2 schedules are still paused. Resume them in Workflows.")).toBeVisible();
  await page.getByRole("button", { name: "Open Workflows" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "Workflows" })).toBeVisible();

  await row(page, "early").getByRole("button", { name: /^Resume early/ }).click();
  await expect(row(page, "early")).toContainText("Next run");
  expect(await schedules(request, served)).toEqual({ early: "active", late: "paused:stop" });
});
