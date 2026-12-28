// Story 5.6 (R11; EXPERIENCE "Cost meter", State Patterns "No internet";
// mockups/key-org.html §3-4, key-models-doctor-history.html §1): the toolbar's
// meter and the Costs view, end to end on the test server (./server.ts), whose
// model answers come from a file. Written first.
import type { Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { join, resolve } from "node:path";
import { axeFor } from "./axe";
import { answers, goTo, openMeterCo, startRun, succeeds } from "./meter";
import { expect, type Served, test } from "./server";

test.use({ project: "meter-seats", answers: answers(), locale: "en-IN" });

const meter = (page: Page) => page.getByTestId("cost-meter");

/** `agentic status` on the project, as the terminal prints it. */
function status(served: Served): string {
  const root = resolve(import.meta.dirname, "../..");
  const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
  return execFileSync(process.env.AGENTIC_BIN || join(target, "debug", "agentic"), ["status", "--project", served.project], {
    encoding: "utf8",
    env: { ...process.env, HOME: served.home, XDG_DATA_HOME: join(served.home, "data"), XDG_CONFIG_HOME: join(served.home, "config") },
  });
}

/** Records every change of the meter's text, and everything it announces. */
async function watch(page: Page) {
  await page.evaluate(() => {
    const seen = { changes: [] as Array<{ at: number; text: string }>, said: [] as string[] };
    Object.assign(window, { seen });
    const follow = (id: string, took: (text: string) => void) => {
      const el = document.querySelector(`[data-testid='${id}']`)!;
      let last = el.textContent ?? "";
      new MutationObserver(() => {
        const text = el.textContent ?? "";
        if (text === last) return;
        last = text;
        took(text);
      }).observe(el, { childList: true, characterData: true, subtree: true });
    };
    follow("cost-meter", (text) => seen.changes.push({ at: performance.now(), text }));
    follow("cost-meter-said", (text) => text !== "" && seen.said.push(text));
  });
  return () =>
    page.evaluate(() => (window as unknown as { seen: { changes: Array<{ at: number; text: string }>; said: string[] } }).seen);
}

test("the meter ticks at most once a second, turns amber at 80%, stops at the budget and says only those two", async ({
  page,
  served,
  request,
}) => {
  await openMeterCo(page, served);
  await expect(meter(page)).toHaveText("₹0 of ₹1,50,000 this week");
  const seen = await watch(page);

  // Six calls of ₹10,000: the figure follows the run.
  const ticks = await startRun(request, served, "ticks");
  await expect(meter(page)).toContainText("· running");
  await succeeds(request, served, ticks);
  await expect(meter(page)).toHaveText("₹60,000 of ₹1,50,000 this week");
  const { changes, said } = await seen();
  expect(changes.length).toBeGreaterThanOrEqual(3);
  for (let i = 1; i < changes.length; i += 1) {
    expect(changes[i]!.at - changes[i - 1]!.at, JSON.stringify(changes)).toBeGreaterThanOrEqual(980);
  }
  expect(said).toEqual([]);

  // ₹1,20,000 is 80%.
  await startRun(request, served, "big");
  await expect(meter(page)).toHaveText("₹1,20,000 of ₹1,50,000 · 80%");
  await expect(meter(page)).toHaveAttribute("data-kind", "amber");

  // The next call would pass the cap: it is not made, and the run waits.
  await startRun(request, served, "big");
  await expect(meter(page)).toHaveText("Stopped at budget · ₹1,20,000 of ₹1,50,000");
  expect((await seen()).said).toEqual([
    "80% of this week's budget is used: ₹1,20,000 of ₹1,50,000.",
    "Stopped at budget: ₹1,20,000 of ₹1,50,000 this week.",
  ]);

  // The meter then opens the ask.
  await meter(page).click();
  await expect(page).toHaveURL(`${served.origin}/models`);
  await expect(page.getByRole("region", { name: "Stopped at budget" })).toBeVisible();
});

test("the Costs view equals `agentic status`, groups rupees by the locale and switches to USD", async ({
  page,
  served,
  request,
}) => {
  await openMeterCo(page, served);
  for (const workflow of ["big", "big", "slow"]) {
    await succeeds(request, served, await startRun(request, served, workflow));
  }
  await expect(meter(page)).toContainText("₹1,20,000");

  // At rest the meter opens the view at This week.
  await meter(page).click();
  await expect(page.getByRole("heading", { name: "Costs", exact: true })).toBeFocused();
  await expect(page.getByRole("button", { name: "This week" })).toHaveAttribute("aria-pressed", "true");
  const seats = page.getByRole("table", { name: "By seat, this week" });
  const scout = seats.getByRole("row", { name: /^Scout/ });
  const clerk = seats.getByRole("row", { name: /^Clerk/ });
  await expect(scout).toContainText("₹1,20,000");
  await expect(clerk).toContainText("₹0");
  await expect(clerk).toContainText("15 tokens");

  // The same numbers as the terminal's.
  const lines = status(served).split("\n");
  expect(lines.find((l) => l.startsWith("  seat scout "))).toContain("INR 120000 · USD 1200 · 20/1,200 tokens");
  expect(lines.find((l) => l.startsWith("  seat clerk "))).toContain("INR 0 · USD 0 · 12/3 tokens");
  await expect(scout).toContainText("1,220 tokens");

  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    const found = await (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    expect(found.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`)).toEqual([]);
  }

  await page.getByRole("button", { name: "$ USD" }).click();
  await expect(scout).toContainText("$1,200");
  await expect(scout).not.toContainText("₹1,20,000");
  await page.getByRole("button", { name: "Runs" }).click();
  await expect(page.getByRole("table", { name: "By run" }).getByRole("row", { name: /^big/ }).first()).toContainText("$600");
});

test("offline: a pill beside the meter, cloud seats wait for the network, a local seat goes on", async ({
  page,
  served,
  request,
}) => {
  await openMeterCo(page, served);
  await page.getByTestId("toggle-desk").click();
  const tree = page.getByRole("tree", { name: "Org chart" });
  const seat = (name: string) => tree.getByRole("treeitem", { name: new RegExp(`^${name},`) });
  await expect(page.getByText("Offline", { exact: true })).toHaveCount(0);

  // The browser's own word; cutting its network would cut 127.0.0.1 too.
  const online = (value: boolean) =>
    page.evaluate((now) => {
      Object.defineProperty(navigator, "onLine", { configurable: true, get: () => now });
      window.dispatchEvent(new Event(now ? "online" : "offline"));
    }, value);
  await online(false);
  await expect(page.locator("[data-slot='toolbar']").getByText("Offline", { exact: true })).toBeVisible();
  await expect(seat("Scout")).toHaveAccessibleName(/Waiting for network/);
  await expect(seat("Clerk")).toHaveAccessibleName(/Idle/);

  served.answer(answers(3000));
  const slow = await startRun(request, served, "slow");
  await expect(seat("Clerk")).toHaveAccessibleName(/Working…/);
  await expect(seat("Scout")).toHaveAccessibleName(/Waiting for network/);
  await succeeds(request, served, slow);

  await online(true);
  await expect(page.getByText("Offline", { exact: true })).toHaveCount(0);
  await expect(seat("Scout")).toHaveAccessibleName(/Idle/);
  await goTo(page, "Models & Costs");
});
