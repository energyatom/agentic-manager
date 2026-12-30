// Story 5.10 (EXPERIENCE "Add a seat in under 60 seconds", "Add-seat popover";
// key-seat-sheet.html §5, key-org.html §2; owner, 2026-12-30, DR-545): seats
// and teams are added, moved and removed on the org chart, end to end on the
// test server `agentic-e2e`: no network, the Keychain is in memory. Written
// first.
//
// The names these tests pin (the ticket and the mockup leave them open):
// - the popover is the dialog "Add a seat under Lead" (or "to The desk") with
//   the textbox "Name" (focused), the radios of "Role template", which ↑ and ↓
//   in Name move too (Analyst first), and Create;
// - a card's menu is the menu "Scout" (right-click, or Shift+F10); "Move to…"
//   opens the dialog "Move Scout to…"; Remove opens "Remove Scout?";
// - "+ Add seat" is drawn on an open or empty team and needs no key of its
//   own: N on the team does the same.
import type { Page } from "@playwright/test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { expect, test } from "./server";

type Served = { origin: string; pairingCode: string; project: string };

const MOD = process.platform === "darwin" ? "Meta" : "Control";

test.use({ project: "chart-seats", answers: {} });

async function openChart(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  // Reader's web pages are granted, so the project opens on the held page (5.20).
  await expect(page.getByRole("heading", { level: 1, name: "This project is held" })).toBeVisible();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();
  await page.getByRole("button", { name: "Seats" }).click();
  await expect(card(page, "Scout")).toBeVisible();
}

const card = (page: Page, name: string) =>
  page.getByRole("tree", { name: "Org chart" }).getByRole("treeitem", { name: new RegExp(`^${name},`) });
const text = (served: Served, file: string) => readFileSync(join(served.project, file), "utf8");
const has = (served: Served, file: string) => existsSync(join(served.project, file));
const confirm = (page: Page) => page.getByRole("dialog", { name: "Review 1 change" });

async function menu(page: Page, name: string, item: string) {
  // Near its top: the middle of an open team is one of its seats.
  await card(page, name).click({ button: "right", position: { x: 60, y: 12 } });
  await page.getByRole("menu", { name }).getByRole("menuitem", { name: item }).click();
}

async function undo(page: Page) {
  await page.keyboard.press(`${MOD}+z`);
  await expect(page.getByRole("status").filter({ hasText: /^Undid / })).toBeVisible();
}

test("three keystrokes after N make a Researcher with all the role brings, no confirmation, and ⌘Z takes it back", async ({
  page,
  served,
}) => {
  await openChart(page, served);
  await card(page, "Lead").focus();
  await page.keyboard.press("n");
  const popover = page.getByRole("dialog", { name: "Add a seat under Lead" });
  await expect(popover.getByRole("textbox", { name: "Name" })).toBeFocused();
  await expect(popover).toContainText("google/gemma-4-e4b · company default");
  await expect(popover.getByRole("radio")).toHaveCount(8);
  expect((await (await axeFor(page)).analyze()).violations).toEqual([]);

  await page.keyboard.type("Finder");
  await page.keyboard.press("ArrowDown");
  await expect(popover.getByRole("radio", { name: "Researcher" })).toBeChecked();
  await expect(popover).toContainText(/Researcher brings: .*Web search/);
  await page.keyboard.press("Enter");

  await expect(card(page, "Finder")).toBeFocused();
  await expect(card(page, "Finder")).toHaveAttribute("aria-selected", "true");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const file = text(served, "seats/finder.md");
  for (const part of ["role: Researcher", "team: desk", "reports_to: lead", "web_search:", "goal: ", "backstory: "]) {
    expect(file).toContain(part);
  }
  expect(file).not.toContain("model:");
  await undo(page);
  await expect(card(page, "Finder")).toHaveCount(0);
  expect(has(served, "seats/finder.md")).toBe(false);
});

for (const by of ["mouse", "keyboard"] as const) {
  test(`a Writer is added under a seat, renamed and its card closed within 60 seconds by ${by}`, async ({ page, served }) => {
    await openChart(page, served);
    const started = Date.now();
    if (by === "mouse") {
      await menu(page, "Lead", "Add seat…");
      const popover = page.getByRole("dialog", { name: "Add a seat under Lead" });
      await popover.getByRole("textbox", { name: "Name" }).fill("Wren");
      await popover.getByRole("radio", { name: "Writer" }).click();
      await popover.getByRole("button", { name: "Create" }).click();
      await card(page, "Wren").dblclick();
    } else {
      await card(page, "Lead").focus();
      await page.keyboard.press("n");
      await expect(page.getByRole("textbox", { name: "Name" })).toBeFocused();
      await page.keyboard.type("Wren");
      for (let i = 0; i < 3; i += 1) await page.keyboard.press("ArrowDown");
      await page.keyboard.press("Enter");
      await expect(card(page, "Wren")).toBeFocused();
      await page.keyboard.press("Enter");
    }
    const sheet = page.getByRole("dialog", { name: "Wren seat sheet" });
    // Name is in the Agent card's first section (story 5.17).
    await sheet.getByRole("textbox", { name: "Name" }).fill("Wren B");
    await page.keyboard.press("Tab");
    await expect.poll(() => text(served, "seats/wren.md")).toContain("name: Wren B");
    if (by === "mouse") await page.getByRole("button", { name: "Close" }).click();
    else await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    expect(Date.now() - started).toBeLessThan(60_000);
    expect(text(served, "seats/wren.md")).toContain("role: Writer");
  });
}

test("a drag and ⌥↓ write the same change, and ⌘Z undoes each", async ({ page, served }) => {
  await openChart(page, served);
  const before = text(served, "seats/scout.md");
  await card(page, "Scout").dragTo(card(page, "Reader"));
  await expect.poll(() => text(served, "seats/scout.md")).toContain("reports_to: reader");
  const dragged = text(served, "seats/scout.md");
  // The file changes before the page has its answer: undo once it says so.
  await expect(page.getByRole("status").filter({ hasText: "Moved Scout" })).toBeVisible();
  await undo(page);
  expect(text(served, "seats/scout.md")).toBe(before);

  await card(page, "Scout").focus();
  await page.keyboard.press("Alt+ArrowDown");
  await expect.poll(() => text(served, "seats/scout.md")).toBe(dragged);
  await expect(card(page, "Scout")).toBeFocused();
  await page.keyboard.press("Alt+ArrowUp");
  await expect.poll(() => text(served, "seats/scout.md")).toBe(before);
});

// Story 5.49 (DR-571): the race of the test above, made to happen each time.
// The chart's answer is held back until the key was pressed, so the key falls
// between "Undid …" (or the written file) and the chart that shows it.
test("⌥↓ and ⌥↑ pressed before the chart shows the last change act on the chart that shows it", async ({ page, served }) => {
  await openChart(page, served);
  const before = text(served, "seats/scout.md");
  await card(page, "Scout").dragTo(card(page, "Reader"));
  await expect(page.getByRole("status").filter({ hasText: "Moved Scout" })).toBeVisible();
  const dragged = text(served, "seats/scout.md");
  expect(dragged).toContain("reports_to: reader");

  let letGo = () => {};
  const holdChart = () => {
    const held = new Promise<void>((done) => (letGo = done));
    return page.route("**/api/v1/org", async (route) => {
      await held;
      await route.continue();
    });
  };
  await holdChart();
  await undo(page);
  expect(text(served, "seats/scout.md")).toBe(before);
  await card(page, "Scout").focus();
  await page.keyboard.press("Alt+ArrowDown");
  letGo();
  await expect.poll(() => text(served, "seats/scout.md")).toBe(dragged);

  await page.unroute("**/api/v1/org");
  await expect(page.getByRole("status").filter({ hasText: "Moved Scout" })).toBeVisible();
  // The chart shows the move, then the undo of it: that undo's own read was
  // answered, so what is held next is only the read after ⌥↓.
  const underReader = card(page, "Reader").getByRole("treeitem", { name: /^Scout,/ });
  await expect(underReader).toHaveCount(1);
  await undo(page);
  await expect(underReader).toHaveCount(0);
  expect(text(served, "seats/scout.md")).toBe(before);
  await holdChart();
  await card(page, "Scout").focus();
  await page.keyboard.press("Alt+ArrowDown");
  await expect.poll(() => text(served, "seats/scout.md")).toBe(dragged);
  await page.keyboard.press("Alt+ArrowUp");
  letGo();
  await expect.poll(() => text(served, "seats/scout.md")).toBe(before);
});

test("a moved card is drawn anew with the focus on it, never for a moment on nothing", async ({ page, served }) => {
  await openChart(page, served);
  await card(page, "Scout").focus();
  await page.evaluate(() => {
    const seen: string[] = [];
    (window as unknown as { seen: string[] }).seen = seen;
    // Runs right after React changed the page, before a key can come.
    new MutationObserver(() => seen.push(document.activeElement?.getAttribute("data-node-id") ?? "nothing")).observe(
      document.querySelector("[role='tree']")!,
      { childList: true, subtree: true },
    );
  });
  await page.keyboard.press("Alt+ArrowDown");
  const seen = () => page.evaluate(() => (window as unknown as { seen: string[] }).seen);
  await expect.poll(seen).toContain("seat:scout");
  expect(await seen()).not.toContain("nothing");
});

test("Move to… another team, and Duplicate, wait for the confirmation", async ({ page, served }) => {
  await openChart(page, served);
  const before = text(served, "seats/clerk.md");
  await card(page, "Clerk").click({ button: "right", position: { x: 60, y: 12 } });
  await expect(page.getByRole("menu", { name: "Clerk" })).toBeVisible();
  expect((await (await axeFor(page)).analyze()).violations).toEqual([]);
  await page.getByRole("menu", { name: "Clerk" }).getByRole("menuitem", { name: "Move to…" }).click();
  const move = page.getByRole("dialog", { name: "Move Clerk to…" });
  await expect(move).toBeVisible();
  expect((await (await axeFor(page)).analyze()).violations).toEqual([]);
  await move.getByRole("button", { name: "The side" }).click();
  await expect(confirm(page)).toContainText("The side");
  await page.keyboard.press("Enter");
  await expect(confirm(page)).toBeHidden();
  expect(text(served, "seats/clerk.md"), "Return keeps current access").toBe(before);

  await menu(page, "Clerk", "Move to…");
  await page.getByRole("dialog", { name: "Move Clerk to…" }).getByRole("button", { name: "The side" }).click();
  await confirm(page).getByRole("button", { name: "Move Clerk" }).click();
  await expect.poll(() => text(served, "seats/clerk.md")).toContain("team: side");

  await menu(page, "Scout", "Duplicate…");
  await confirm(page).getByRole("button", { name: "Duplicate Scout" }).click();
  await expect(card(page, "Scout copy")).toBeFocused();
  expect(text(served, "seats/scout-copy.md")).toBe(text(served, "seats/scout.md").replace("name: Scout", "name: Scout copy"));
});

test("removing asks first, names each use of a used seat, and ⌘Z brings a removed one back confirmed", async ({ page, served }) => {
  await openChart(page, served);
  await menu(page, "Scout", "Remove…");
  const used = page.getByRole("dialog", { name: "Remove Scout?" });
  await expect(used).toContainText("Weekly, step gather");
  await expect(used.getByRole("button", { name: "Remove Scout" })).toHaveCount(0);
  await used.getByRole("button", { name: "Keep Scout" }).click();
  expect(has(served, "seats/scout.md")).toBe(true);

  // Reader may read web pages, so putting it back gives that again.
  const before = text(served, "seats/reader.md");
  await menu(page, "Reader", "Remove…");
  const asked = page.getByRole("dialog", { name: "Remove Reader?" });
  await expect(asked.getByRole("button", { name: "Keep Reader" })).toBeFocused();
  expect((await (await axeFor(page)).analyze()).violations).toEqual([]);
  expect(has(served, "seats/reader.md")).toBe(true);
  await asked.getByRole("button", { name: "Remove Reader" }).click();
  await expect(card(page, "Reader")).toHaveCount(0);
  expect(has(served, "seats/reader.md")).toBe(false);

  await page.keyboard.press(`${MOD}+z`);
  const review = page.getByRole("dialog", { name: /^Review \d+ changes?$/ });
  await expect(review).toBeVisible();
  expect(has(served, "seats/reader.md")).toBe(false);
  await review.getByRole("button", { name: "Undo it" }).click();
  await expect(card(page, "Reader")).toBeVisible();
  expect(text(served, "seats/reader.md")).toBe(before);
});

// Story 5.52 (DR-582): ⌘Z asks for a confirmation, and its answer is held back
// until ⌥↓ and then ⌘Z or ⇧⌘Z were pressed, so both wait when it opens.
for (const queued of ["Undo", "Redo"] as const) {
  for (const answer of ["yes", "no"] as const) {
    test(`${queued} that waits behind ⌥↓ when a confirmation opens is dropped, and stays so after ${answer}`, async ({ page, served }) => {
      await openChart(page, served);
      const scout = text(served, "seats/scout.md");
      const reader = text(served, "seats/reader.md");
      // An older edit, for the ⌘Z after a yes.
      await page.getByRole("button", { name: "Add team" }).click();
      await page.getByRole("dialog", { name: "Add a team" }).getByRole("textbox", { name: "Name" }).fill("The annex");
      await page.keyboard.press("Enter");
      await expect(card(page, "The annex")).toBeFocused();
      // Reader may read web pages, so putting it back gives that again.
      await menu(page, "Reader", "Remove…");
      await page.getByRole("dialog", { name: "Remove Reader?" }).getByRole("button", { name: "Remove Reader" }).click();
      await expect(card(page, "Reader")).toHaveCount(0);
      await expect(page.getByRole("status").filter({ hasText: "Removed Reader" })).toBeVisible();

      // What the confirmation asks when nothing waits.
      const review = page.getByRole("dialog", { name: /^Review \d+ changes?$/ });
      await page.keyboard.press(`${MOD}+z`);
      await expect(review).toBeVisible();
      const asked = await review.innerText();
      await review.getByRole("button", { name: "Keep current access" }).click();
      await expect(review).toBeHidden();

      const sent: string[] = [];
      page.on("request", (request) => {
        const path = new URL(request.url()).pathname;
        if (request.method() !== "POST" || !/\/(config\/undo|config\/redo|org\/change)$/.test(path)) return;
        const confirmed = (request.postDataJSON() as { confirmToken?: string }).confirmToken !== undefined;
        sent.push(path.replace("/api/v1/", "") + (confirmed ? " confirmed" : ""));
      });
      let letGo = () => {};
      const held = new Promise<void>((done) => (letGo = done));
      await page.route("**/api/v1/config/undo", async (route) => {
        await held;
        await route.continue();
      });
      await card(page, "Scout").focus();
      await page.keyboard.press(`${MOD}+z`);
      await expect.poll(() => sent).toEqual(["config/undo"]);
      await page.keyboard.press("Alt+ArrowDown");
      await page.keyboard.press(queued === "Undo" ? `${MOD}+z` : `${MOD}+Shift+z`);
      expect(sent).toEqual(["config/undo"]);
      letGo();

      await expect(review).toBeVisible();
      expect(await review.innerText()).toBe(asked);
      // Behind the modal question, so read by its words and not by its role.
      // Soft: what is sent is judged too when nothing is said.
      await expect.soft(page.getByText(`${queued} was not done`)).toBeVisible();
      await expect.soft(page.getByText("Scout was not moved by that key")).toBeVisible();
      expect(sent).toEqual(["config/undo"]);

      const first = answer === "yes" ? ["config/undo", "config/undo confirmed"] : ["config/undo"];
      if (answer === "yes") {
        await review.getByRole("button", { name: "Undo it" }).click();
        await expect(card(page, "Reader")).toBeVisible();
        expect(text(served, "seats/reader.md")).toBe(reader);
      } else {
        await page.keyboard.press("Enter");
        await expect(review).toBeHidden();
        expect(has(served, "seats/reader.md")).toBe(false);
      }
      // One more read of the chart: what the answer set off was sent before it.
      const read = page.waitForResponse("**/api/v1/org");
      await page.evaluate(() => window.dispatchEvent(new Event("focus")));
      await read;
      expect(sent).toEqual(first);
      await expect(review).toHaveCount(0);

      // A new ⌘Z works as usual, and is the next thing the server gets.
      await page.keyboard.press(`${MOD}+z`);
      if (answer === "yes") {
        await expect(card(page, "The annex")).toHaveCount(0);
      } else {
        await review.getByRole("button", { name: "Undo it" }).click();
        await expect(card(page, "Reader")).toBeVisible();
        expect(text(served, "seats/reader.md")).toBe(reader);
      }
      expect(sent).toEqual([...first, "config/undo", ...(answer === "yes" ? [] : ["config/undo confirmed"])]);
      expect(text(served, "seats/scout.md"), "⌥↓ moved nothing").toBe(scout);
    });
  }
}

test("a team is added, takes its first seat by + Add seat, and is refused removal until it is empty", async ({ page, served }) => {
  await openChart(page, served);
  const before = text(served, "company.yaml");
  await page.getByRole("button", { name: "Add team" }).click();
  await page.getByRole("dialog", { name: "Add a team" }).getByRole("textbox", { name: "Name" }).fill("The annex");
  await page.keyboard.press("Enter");
  await expect(card(page, "The annex")).toBeFocused();
  await page.getByTestId("add-seat-the-annex").click();
  await page.getByRole("dialog", { name: "Add a seat to The annex" }).getByRole("textbox", { name: "Name" }).fill("First");
  await page.keyboard.press("Enter");
  await expect(card(page, "First")).toBeFocused();
  expect(text(served, "seats/first.md")).toContain("team: the-annex");

  await menu(page, "The annex", "Remove team");
  await expect(page.getByRole("status").filter({ hasText: "The annex has 1 seat; move or remove it first." })).toBeVisible();
  await menu(page, "First", "Remove…");
  await page.getByRole("button", { name: "Remove First" }).click();
  await expect(card(page, "First")).toHaveCount(0);
  await menu(page, "The annex", "Remove team");
  await expect(card(page, "The annex")).toHaveCount(0);
  expect(text(served, "company.yaml")).toBe(before);
});
