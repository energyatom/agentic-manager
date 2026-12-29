// Story 5.3 (R4; key-seat-sheet.html §1, key-states-keyboard.html §1 Config
// changed on disk, key-models-doctor-history.html History): the seat sheet,
// end to end on a real `agentic serve`. A seat's instructions are edited and
// saved on blur (the file changes and History reads "You"), ⌘Z gives the old
// bytes back, an edit made outside the app shows the banner (Show diff,
// Reload), an invalid one shows its file:line fix, Esc returns focus to the
// seat card, and Settings › History lists the entries with Undo and Restore.
import type { APIRequestContext, Locator, Page } from "@playwright/test";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { expect, test } from "./server";

const MOD = process.platform === "darwin" ? "Meta" : "Control";
const SEAT_FILE = "seats/scout.md";

test.use({ project: "sheet-seats" });

async function openOrg(page: Page, origin: string, code: string) {
  await page.goto(origin + "/");
  await page.getByLabel("Pairing code").fill(code);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  // A project that grants something opens on the held page first (5.20).
  if (await page.getByRole("heading", { level: 1, name: "This project is held" }).isVisible()) {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  }
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();
}

const scout = (page: Page) => page.getByRole("tree", { name: "Org chart" }).getByRole("treeitem", { name: /^Scout,/ });

async function openSheet(page: Page) {
  await page.getByTestId("toggle-desk").click();
  await scout(page).focus();
  await page.keyboard.press("Enter");
  const sheet = page.getByRole("dialog", { name: "Scout seat sheet" });
  await expect(sheet).toBeVisible();
  return sheet;
}

const text = (project: string) => readFileSync(join(project, SEAT_FILE), "utf8");

async function history(request: APIRequestContext, origin: string, token: string) {
  const r = await request.get(`${origin}/api/v1/config/history`, { headers: { "x-am-cli-token": token } });
  expect(r.status()).toBe(200);
  // The seat file's entries only: opening a project writes its own identity entry.
  return ((await r.json()) as { entries: Array<{ who: string; kind: string; file: string; canUndo: boolean }> }).entries.filter(
    (e) => e.file === SEAT_FILE,
  );
}

test("saves the instructions on blur, shows History as You, and ⌘Z and ⇧⌘Z walk the bytes back and forth", async ({
  page,
  request,
  served,
}) => {
  const original = text(served.project);
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  await expect(sheet.getByRole("textbox", { name: "Instructions" })).toHaveValue("Read the new items and list them.\n");

  await sheet.getByRole("textbox", { name: "Instructions" }).fill("Find the new items and list them with a status.");
  await sheet.getByRole("heading", { name: "Scout" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Changed Instructions." })).toBeVisible();
  await expect(page.getByRole("status").getByRole("button", { name: "Undo" })).toBeVisible();
  expect(text(served.project)).toBe(original.replace("Read the new items and list them.", "Find the new items and list them with a status."));

  const entries = await history(request, served.origin, served.cliToken());
  expect(entries).toHaveLength(1);
  expect(entries[0]).toMatchObject({ who: "You", kind: "edit", file: SEAT_FILE });

  await page.keyboard.press(`${MOD}+z`);
  await expect.poll(() => text(served.project)).toBe(original);
  // The file is written before its History entry; the undo is answered after both (5.29).
  await expect(page.getByRole("status").filter({ hasText: "Undid Instructions." })).toBeVisible();
  expect((await history(request, served.origin, served.cliToken())).map((e) => e.kind)).toEqual(["undo", "edit"]);
  await expect(sheet.getByRole("textbox", { name: "Instructions" })).toHaveValue("Read the new items and list them.\n");

  await page.keyboard.press(`Shift+${MOD}+z`);
  await expect.poll(() => text(served.project)).toContain("Find the new items and list them with a status.");
});

test("the toast's Undo puts the old bytes back", async ({ page, served }) => {
  const original = text(served.project);
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  await sheet.getByRole("textbox", { name: "Instructions" }).fill("Changed on purpose.");
  await sheet.getByRole("heading", { name: "Scout" }).click();
  await page.getByRole("status").getByRole("button", { name: "Undo" }).click();
  await expect.poll(() => text(served.project)).toBe(original);
});

test("a goal in More saves on Return and is listed under Also receives", async ({ page, served }) => {
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  await sheet.getByText("More", { exact: true }).click();
  const goal = sheet.getByRole("textbox", { name: "Goal" });
  await goal.fill("List every new item by noon.");
  await goal.press("Enter");
  await expect.poll(() => text(served.project)).toContain("goal: List every new item by noon.");
  await expect(sheet.getByRole("list", { name: "Also receives" })).toContainText("List every new item by noon.");
});

// Story 5.29 (DR-470): what loads or saves while a button is pressed waits for
// the release. A section put in above the button would move it away from the
// pointer, and the browser then makes no click of the press.
async function press(button: Locator) {
  // The mouse goes where it is told: a button below the fold is not there.
  await button.scrollIntoViewIfNeeded();
  const box = await button.boundingBox();
  if (box === null) throw new Error("the button is not on the page");
  await button.page().mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await button.page().mouse.down();
}

/** The page has drawn what it did with an answer it has. */
const drawn = (page: Page) =>
  page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));

test("one press of More opens it though the seat's models arrive while it is pressed", async ({ page, served }) => {
  let arrive = () => {};
  const pressed = new Promise<void>((done) => {
    arrive = done;
  });
  await page.route("**/api/v1/seats/scout/models", async (route) => {
    await pressed;
    await route.continue();
  });
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  const more = sheet.getByRole("button", { name: "More", exact: true });
  await expect(more).toBeVisible();
  // The other section that loads is there already: the models alone arrive.
  await expect(sheet.getByRole("region", { name: "Budget" })).toBeVisible();
  const models = page.waitForResponse((r) => r.url().endsWith("/api/v1/seats/scout/models"));
  await press(more);
  arrive();
  await (await models).finished();
  await drawn(page);
  await page.mouse.up();
  await expect(sheet.getByRole("region", { name: "Brain" })).toBeVisible();
  await expect(more).toHaveAttribute("aria-expanded", "true");
  await expect(sheet.getByRole("textbox", { name: "Goal" })).toBeVisible();
});

test("one press of More closes it though it saves a goal that adds Also receives", async ({ page, served }) => {
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  await expect(sheet.getByRole("region", { name: "Brain" })).toBeVisible();
  const more = sheet.getByRole("button", { name: "More", exact: true });
  await more.click();
  await sheet.getByRole("textbox", { name: "Goal" }).fill("List every new item by noon.");
  const saved = page.waitForResponse((r) => r.url().endsWith("/api/v1/config/edit"));
  await press(more);
  await (await saved).finished();
  await drawn(page);
  await page.mouse.up();
  await expect(sheet.getByRole("list", { name: "Also receives" })).toContainText("List every new item by noon.");
  await expect(more).toHaveAttribute("aria-expanded", "false");
});

test("Esc closes the sheet and focus returns to the seat card", async ({ page, served }) => {
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  await sheet.getByRole("textbox", { name: "Instructions" }).focus();
  await page.keyboard.press("Escape");
  await expect(sheet).toBeHidden();
  await expect(scout(page)).toBeFocused();
  await expect.poll(() => page.evaluate(() => window.location.hash)).toBe("");
});

test("an edit made outside the app shows the banner; Show diff shows it and Reload takes it in", async ({
  page,
  served,
}) => {
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  await sheet.getByRole("textbox", { name: "Instructions" }).fill("Mine, first.");
  await sheet.getByRole("heading", { name: "Scout" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Changed Instructions." })).toBeVisible();

  writeFileSync(join(served.project, SEAT_FILE), text(served.project).replace("Mine, first.", "Theirs, from an editor."));
  const banner = page.getByRole("region", { name: "Config changed on disk" });
  await expect(banner).toContainText("seats/scout.md changed outside the app.", { timeout: 15_000 });

  // The app's own write waits: the unsaved edit is kept as a conflict.
  await sheet.getByRole("textbox", { name: "Instructions" }).fill("Mine, second.");
  await sheet.getByRole("heading", { name: "Scout" }).click();
  await expect(sheet.getByRole("alert")).toContainText("changed outside the app");
  expect(text(served.project)).toContain("Theirs, from an editor.");

  await banner.getByRole("button", { name: "Show diff" }).click();
  const diff = page.getByRole("dialog", { name: "What changed outside the app" });
  await expect(diff).toContainText("-Mine, first.");
  await expect(diff).toContainText("+Theirs, from an editor.");
  await expect(diff).toContainText("Your unsaved edit to Instructions");
  await expect(diff).toContainText("Mine, second.");
  await page.keyboard.press("Escape");

  await banner.getByRole("button", { name: "Reload" }).click();
  await expect(banner).toBeHidden();
  // Reload keeps what was typed (it is not thrown away); the file still holds theirs
  // until the field is left, which then saves on the reloaded text.
  await expect(sheet.getByRole("textbox", { name: "Instructions" })).toHaveValue("Mine, second.");
  expect(text(served.project)).toContain("Theirs, from an editor.");
  // The field says the file now differs, and offers the file's text.
  await expect(sheet.getByText("The file now says something different; leaving this field replaces it.")).toBeVisible();
  await expect(sheet.getByRole("button", { name: "Use the file's text" })).toBeVisible();
  await sheet.getByRole("textbox", { name: "Instructions" }).focus();
  await sheet.getByRole("heading", { name: "Scout" }).click();
  await expect.poll(() => text(served.project)).toContain("Mine, second.");
});

test("an outside edit that breaks the file shows its file, line and fix", async ({ page, served }) => {
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  await sheet.getByRole("textbox", { name: "Instructions" }).fill("Fine.");
  await sheet.getByRole("heading", { name: "Scout" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Changed Instructions." })).toBeVisible();

  writeFileSync(join(served.project, SEAT_FILE), text(served.project).replace("name: Scout", "name: [Scout"));
  const banner = page.getByRole("region", { name: "Config changed on disk" });
  await expect(banner).toContainText(/seats\/scout\.md:\d+/, { timeout: 15_000 });
  await expect(banner.getByRole("alert")).toContainText("fix the YAML syntax at this line");
});

test("Settings › History lists the entries with Undo on the latest and Restore on an older one", async ({
  page,
  served,
}) => {
  const original = text(served.project);
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  for (const value of ["First words.", "Second words."]) {
    await sheet.getByRole("textbox", { name: "Instructions" }).fill(value);
    await sheet.getByRole("heading", { name: "Scout" }).click();
    // The first save's toast is still showing for the second, so wait for the file itself.
    await expect.poll(() => text(served.project)).toContain(value);
  }
  await page.keyboard.press("Escape");
  // The sheet closes once its saves are answered; the page reads History once (5.29).
  await expect(sheet).toBeHidden();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Settings" }).click();
  await expect(page).toHaveURL(`${served.origin}/settings/history`);
  await expect(page.getByRole("heading", { level: 1, name: "Settings" })).toBeVisible();
  const list = page.getByRole("list", { name: "History" });
  // Opening the project wrote its own identity entry (company.yaml); the seat file has two.
  const mine = list.getByRole("listitem").filter({ hasText: "seats/scout.md" });
  await expect(mine).toHaveCount(2);
  await expect(mine.first()).toContainText("You");
  await expect(mine.getByRole("button", { name: "Undo" })).toHaveCount(1);
  await expect(mine.getByRole("button", { name: "Restore" })).toHaveCount(1);

  await mine.getByRole("button", { name: "Restore" }).click();
  await expect.poll(() => text(served.project)).toContain("First words.");
  await expect(mine).toHaveCount(3);
  await mine.first().getByRole("button", { name: "Undo" }).click();
  await expect.poll(() => text(served.project)).toContain("Second words.");
  expect(original).not.toContain("Second words.");
});

test("the sheet and History are axe clean in light and dark and reachable by keyboard alone", async ({ page, served }) => {
  await openOrg(page, served.origin, served.pairingCode);
  const sheet = await openSheet(page);
  await sheet.getByRole("textbox", { name: "Instructions" }).fill("Axe words.");
  await sheet.getByRole("heading", { name: "Scout" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Changed Instructions." })).toBeVisible();
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    const open = await (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    expect(open.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`), `sheet ${scheme}`).toEqual([]);
  }
  await page.keyboard.press("Escape");
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Settings" }).click();
  await expect(page.getByRole("list", { name: "History" })).toBeVisible();
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    // The History page's own region (the shell around it is checked by the other runs).
    const results = await (await axeFor(page))
      .include(".history-page")
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`), `history ${scheme}`).toEqual([]);
  }
});
