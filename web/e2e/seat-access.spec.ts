// Story 5.9 (EXPERIENCE "Tools library", "Budget field", "What this seat can
// touch", "Privilege-widening confirmation"; key-seat-sheet.html §1): the seat
// sheet's Tools & connectors, Budget and touch panel, end to end on the test
// server `agentic-e2e`: no network, the Keychain is in memory. Written first.
//
// The names these tests pin (the ticket and the mockup leave them open):
// - the sheet's regions "Tools & connectors", "Budget" and "What this seat can
//   touch"; the lists "Built-in", "Connectors" and "Readers"; the button "Add
//   tool", which A also presses;
// - the library is the dialog "Tools library" with the combobox "Filter
//   tools" (focused when it opens) and an option per tool;
// - a pick waits as a chip marked "not on yet" until "Review N changes…"
//   opens the shell's confirmation, whose second button names the effect;
// - what a removal or a lower cap changes is saved at once, with Undo's toast.
import type { Locator, Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { SeatAccessDto } from "../src/api/generated/SeatAccessDto";
import { axeFor } from "./axe";
import { expect, test } from "./server";

const PRICE = "≈ 0.70 INR per search";

type Served = { origin: string; pairingCode: string; project: string; cliToken: () => string };

test.use({ project: "access-seats", answers: {} });

async function openOrg(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  const held = page.getByRole("heading", { level: 1, name: "This project is held" });
  const tree = page.getByRole("tree", { name: "Org chart" });
  await expect(held.or(tree)).toBeVisible();
  if (await held.isVisible()) {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  }
  await expect(tree).toBeVisible();
  return tree;
}

async function openSheet(page: Page, served: Served) {
  const tree = await openOrg(page, served);
  await page.getByTestId("toggle-desk").click();
  await tree.getByRole("treeitem", { name: /^Scout,/ }).focus();
  await page.keyboard.press("Enter");
  const sheet = page.getByRole("dialog", { name: "Scout seat sheet" });
  await expect(tools(sheet)).toBeVisible();
  // It comes with an answer of its own, above the tools, and moves them down:
  // a press aimed at a tool before that lands beside it.
  await expect(sheet.getByRole("button", { name: /^Model: / })).toBeVisible();
  return sheet;
}

const text = (served: Served) => readFileSync(join(served.project, "seats/scout.md"), "utf8");
const tools = (sheet: Locator) => sheet.getByRole("region", { name: "Tools & connectors" });
const budget = (sheet: Locator) => sheet.getByRole("region", { name: "Budget" });
const touch = (sheet: Locator) => sheet.getByRole("region", { name: "What this seat can touch" });
const list = (sheet: Locator, name: string) => tools(sheet).getByRole("list", { name });
const library = (page: Page) => page.getByRole("dialog", { name: "Tools library" });
const option = (page: Page, name: string | RegExp) => library(page).getByRole("option", { name });
const reviewButton = (sheet: Locator, n: number) =>
  sheet.getByRole("button", { name: n === 1 ? "Review 1 change…" : `Review ${n} changes…` });
const dialog = (page: Page) => page.getByRole("dialog", { name: /^Review \d+ changes?$/ });

async function add(page: Page, sheet: Locator, name: string | RegExp) {
  await tools(sheet).getByRole("button", { name: "Add tool" }).click();
  await expect(library(page).getByRole("combobox", { name: "Filter tools" })).toBeFocused();
  await option(page, name).click();
  await expect(library(page)).toBeHidden();
}

async function entries(page: Page, served: Served): Promise<number> {
  const answer = await page.request.get(`${served.origin}/api/v1/config/history`, {
    headers: { "x-am-cli-token": served.cliToken() },
  });
  return ((await answer.json()) as { entries: unknown[] }).entries.length;
}

test("Read website is added after its confirmation, and the panel gains its hosts with a highlight", async ({
  page,
  served,
}) => {
  const original = text(served);
  const sheet = await openSheet(page, served);
  await expect(touch(sheet)).not.toContainText("site-a.example");
  await add(page, sheet, /^Read website/);
  await expect(list(sheet, "Readers")).toContainText("not on yet");
  expect(text(served), "a pick writes nothing").toBe(original);

  // Return keeps current access.
  await reviewButton(sheet, 1).click();
  await expect(dialog(page)).toContainText("site-a.example");
  await expect(dialog(page).getByRole("button", { name: "Keep current access" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeHidden();
  expect(text(served)).toBe(original);
  await expect(touch(sheet)).not.toContainText("site-a.example");

  const before = await entries(page, served);
  await reviewButton(sheet, 1).click();
  await dialog(page).getByRole("button", { name: "Switch on Browse & read pages" }).click();
  await expect(dialog(page)).toBeHidden();
  const chip = list(sheet, "Readers").getByRole("button", { name: /^Read website/ });
  await expect(chip).toContainText("2 allowed hosts");
  await expect(chip).toHaveAttribute("title", /site-a\.example, site-b\.example/);
  const sent = touch(sheet).getByRole("listitem").filter({ hasText: "site-a.example" });
  await expect(sent.first()).toBeVisible();
  await expect(touch(sheet).locator("[data-new='true']").first()).toBeVisible();
  expect(await entries(page, served), "one History entry").toBe(before + 1);
});

test("the tool that acts outside asks, and Return changes nothing", async ({ page, served }) => {
  const original = text(served);
  const sheet = await openSheet(page, served);
  await add(page, sheet, /post_note/);
  await reviewButton(sheet, 1).click();
  await expect(dialog(page)).toContainText("post_note");
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeHidden();
  expect(text(served)).toBe(original);

  await reviewButton(sheet, 1).click();
  await dialog(page).getByRole("button", { name: "Add notes/post_note" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(list(sheet, "Connectors")).toContainText("post_note");
  await expect(touch(sheet)).toContainText("notes.example");
  const never = touch(sheet).getByRole("list", { name: "Never" }).getByRole("listitem");
  await expect(never.first()).toHaveText("sending or posting before you approve the call");
  await expect(never.filter({ hasText: /^(email|posts)$/ })).toHaveCount(0);
  expect(text(served)).toContain("notes/post_note");
});

test("a lower cap is saved on blur, a higher one asks first", async ({ page, served }) => {
  const sheet = await openSheet(page, served);
  const week = budget(sheet).getByRole("textbox", { name: "Per week" });
  await expect(week).toHaveValue("40");
  await week.fill("30");
  await week.blur();
  await expect.poll(() => text(served)).toContain("per_week: 30");
  await expect(page.getByRole("status").filter({ hasText: "Changed" }).first()).toBeVisible();

  await week.fill("52.5");
  await week.blur();
  await expect(budget(sheet)).toContainText("22.50 INR more");
  expect(text(served)).toContain("per_week: 30");
  const before = await entries(page, served);
  await reviewButton(sheet, 1).click();
  await expect(dialog(page)).toContainText("Scout may spend up to 52.50 INR a week, 22.50 INR more than now.");
  await page.keyboard.press("Enter");
  expect(text(served)).toContain("per_week: 30");
  await reviewButton(sheet, 1).click();
  await dialog(page).getByRole("button", { name: "Raise the cap" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect.poll(() => text(served)).toContain("per_week: 52.5");
  expect(await entries(page, served)).toBe(before + 1);
  for (const name of ["Per run (manual)", "Per run (started by a trigger)", "Per month"]) {
    await expect(budget(sheet).getByRole("textbox", { name })).toBeVisible();
  }
  await expect(budget(sheet).getByRole("combobox", { name: "On breach" })).toHaveValue("ask");
});

test("three capabilities are one review, one confirmation and one History entry", async ({ page, served }) => {
  const original = text(served);
  const sheet = await openSheet(page, served);
  await tools(sheet).getByRole("button", { name: "Add tool" }).click();
  const paid = option(page, /by tavily/);
  await expect(paid).toContainText(PRICE);
  await paid.click();
  await add(page, sheet, /^Tables/);
  await add(page, sheet, /^Calculate/);
  expect(text(served)).toBe(original);

  await reviewButton(sheet, 3).click();
  await expect(dialog(page).getByRole("list", { name: "Changes" }).getByRole("listitem")).toHaveCount(3);
  await expect(dialog(page)).toContainText(PRICE);
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeHidden();
  expect(text(served)).toBe(original);

  const before = await entries(page, served);
  await reviewButton(sheet, 3).click();
  await dialog(page).getByRole("button", { name: "Make these 3 changes" }).click();
  await expect(dialog(page)).toBeHidden();
  for (const id of ["web_search:", "tables:", "calculate:", "provider: tavily"]) {
    expect(text(served)).toContain(id);
  }
  expect(await entries(page, served)).toBe(before + 1);
  await expect(reviewButton(sheet, 3)).toHaveCount(0);
});

test("a widening call without the token writes nothing", async ({ page, served }) => {
  const original = text(served);
  await openSheet(page, served);
  const statuses: number[] = [];
  page.on("response", (r) => {
    if (r.request().method() === "POST" && r.url().endsWith("/seats/scout/access")) statuses.push(r.status());
  });
  const sheet = page.getByRole("dialog", { name: "Scout seat sheet" });
  // The page's own first call carries no token; a made-up one is refused.
  await page.route("**/api/v1/seats/scout/access", async (route) => {
    const body = route.request().postDataJSON() as { confirmToken?: string } | null;
    if (body?.confirmToken === undefined) return route.continue();
    return route.continue({ postData: JSON.stringify({ ...body, confirmToken: "0".repeat(64) }) });
  });
  await add(page, sheet, /^Tables/);
  await reviewButton(sheet, 1).click();
  await dialog(page).getByRole("button", { name: "Switch on Tables" }).click();
  await expect(dialog(page).getByRole("alert")).toBeVisible();
  expect(statuses).toEqual([202, 403]);
  expect(text(served)).toBe(original);
});

test("the keyboard alone adds, reviews and removes", async ({ page, served }) => {
  const sheet = await openSheet(page, served);
  await tools(sheet).getByRole("button", { name: "Add tool" }).focus();
  await page.keyboard.press("a");
  await expect(library(page).getByRole("combobox", { name: "Filter tools" })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(library(page)).toBeHidden();
  await expect(sheet).toBeVisible();
  await page.keyboard.press("a");
  await page.keyboard.type("read website");
  await expect(library(page).getByRole("option")).toHaveCount(1);
  await page.keyboard.press("Enter");
  await expect(tools(sheet).getByRole("button", { name: "Add tool" })).toBeFocused();
  await reviewButton(sheet, 1).focus();
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeVisible();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeHidden();
  const chip = list(sheet, "Readers").getByRole("button", { name: /^Read website/ });
  await chip.focus();
  await page.keyboard.press("Backspace");
  await expect(chip).toHaveCount(0);
  await expect.poll(() => text(served)).toMatch(/browse:\n\s+on: false/);
  await expect(touch(sheet)).not.toContainText("site-a.example");
});

test("a tool is dragged from the library, and a host is removed at once", async ({ page, served }) => {
  const sheet = await openSheet(page, served);
  await tools(sheet).getByRole("button", { name: "Add tool" }).click();
  // The drag events that came, and which of them the app took: a browser
  // drops only where it takes the dragover.
  const drag = await page.evaluateHandle(() => {
    const seen: string[] = [];
    for (const type of ["dragstart", "dragenter", "dragover", "drop", "dragend"]) {
      window.addEventListener(type, (event) => {
        const on = event.target instanceof Element ? event.target.tagName : "?";
        const line = `${type} ${on}${event.defaultPrevented ? " taken" : ""}`;
        if (seen.at(-1) !== line) seen.push(line);
      });
    }
    return seen;
  });
  // Where the press landed, for the message if no drag starts.
  const press = await page.evaluateHandle(() => {
    const at: string[] = [];
    window.addEventListener(
      "pointerdown",
      ({ target }) => at.push(target instanceof Element ? `${target.tagName} "${target.textContent}"` : "?"),
      true,
    );
    return at;
  });
  const row = option(page, /^Tables/);
  await expect(row).toHaveAttribute("draggable", "true");
  const target = tools(sheet).getByRole("heading", { name: "Tools & connectors" });
  if (test.info().project.name === "firefox") {
    // A substitute, in Firefox only: Playwright's mouse starts no native drag
    // on the row there, so the test sends the drag's events itself. It does
    // not show that a drag by hand works in Firefox.
    const dataTransfer = await page.evaluateHandle(() => new DataTransfer());
    await row.dispatchEvent("dragstart", { dataTransfer });
    for (const type of ["dragenter", "dragover", "drop"]) await target.dispatchEvent(type, { dataTransfer });
  } else {
    // One move only starts the drag in WebKit: the section is told of it by
    // the moves after that, as by a hand's.
    await row.dragTo(target, { steps: 10 });
  }
  // WebKit sends more dragenters between the last dragover and the drop.
  expect((await drag.jsonValue()).join(", "), `pressed on: ${(await press.jsonValue()).join(", ")}`).toMatch(
    /^dragstart\b.*\bdragover \S+ taken\b.*\bdrop \S+ taken/,
  );
  await expect(reviewButton(sheet, 1)).toBeVisible();
  await tools(sheet).getByRole("button", { name: "Remove site-b.example" }).click();
  await expect.poll(() => text(served)).not.toContain("site-b.example");
  await expect(reviewButton(sheet, 1), "what waits still waits").toBeVisible();
});

test("the sections have no axe violation in light and dark, and stand still under reduced motion", async ({
  page,
  served,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const sheet = await openSheet(page, served);
  await add(page, sheet, /^Tables/);
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme, reducedMotion: "reduce" });
    for (const open of [false, true]) {
      if (open) await tools(sheet).getByRole("button", { name: "Add tool" }).click();
      // From the top: axe counts a button scrolled half under a header that
      // stays (5.17) as a small one.
      await sheet.evaluate((el) => el.scrollTo(0, 0));
      const axe = await axeFor(page);
      const seen = await axe.withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
      expect(
        seen.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`),
        `${scheme} ${open}`,
      ).toEqual([]);
      if (open) await page.keyboard.press("Escape");
    }
  }
  await reviewButton(sheet, 1).click();
  await dialog(page).getByRole("button", { name: "Switch on Tables" }).click();
  const fresh = touch(sheet).locator("[data-new='true']").first();
  await expect(fresh).toBeVisible();
  expect(await fresh.evaluate((el) => getComputedStyle(el).animationName)).toBe("none");
});

test.describe("Company A", () => {
  test.use({ project: "templates/samples/company-a" });

  test("every seat's panel shows what the core computed", async ({ page, served }) => {
    await openOrg(page, served);
    const seats = ["d1-head", "d1-e1", "d1-e2", "d1-e3", "d2-head", "d2-e1", "d2-e2", "d2-e3", "d2-e4"];
    for (const seat of seats) {
      const read = page.waitForResponse((r) => r.url().endsWith(`/api/v1/seats/${seat}/access`));
      await page.evaluate((id) => {
        window.location.hash = `seat=${id}`;
      }, seat);
      const core = (await (await read).json()) as SeatAccessDto;
      const sheet = page.getByRole("dialog", { name: `${core.seatName} seat sheet` });
      const row = (name: string) => touch(sheet).getByRole("list", { name }).getByRole("listitem");
      await expect(row("Reads")).toHaveText(core.touch.reads);
      await expect(row("Writes")).toHaveText(core.touch.writes);
      await expect(row("Sends out")).toHaveText(core.touch.sendsOut.map((s) => `${s.host}: ${s.what}`));
      await expect(row("What leaves this Mac")).toHaveText(
        core.touch.leaves.length === 0
          ? ["Nothing"]
          : core.touch.leaves.map((l) => `${l.files}, to ${l.host}`),
      );
      await expect(row("Never")).toHaveText(core.touch.never);
      if (seat === "d1-e1") {
        await expect(row("What leaves this Mac")).toHaveText(["Files in files/d1-inputs, to api.anthropic.com"]);
      }
      if (seat === "d1-e2") await expect(row("What leaves this Mac")).toHaveText(["Nothing"]);
    }
  });
});
