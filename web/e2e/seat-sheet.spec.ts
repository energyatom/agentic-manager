// Story 5.3 (R4; key-seat-sheet.html §1, key-states-keyboard.html §1 Config
// changed on disk, key-models-doctor-history.html History): the seat sheet,
// end to end on a real `agentic serve`. A seat's instructions are edited and
// saved on blur (the file changes and History reads "You"), ⌘Z gives the old
// bytes back, an edit made outside the app shows the banner (Show diff,
// Reload), an invalid one shows its file:line fix, Esc returns focus to the
// seat card, and Settings › History lists the entries with Undo and Restore.
import AxeBuilder from "@axe-core/playwright";
import type { APIRequestContext, Locator, Page } from "@playwright/test";
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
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

// Story 5.23 (register DR-432; the same split as hold.spec.ts, DR-412). One
// test used to run axe on the open sheet, close it, go to History in the same
// page and run axe there; Playwright's Firefox crashed at that last part on
// some CI runs. The rule here: a test runs axe once, as its last step, and
// does nothing more in that page; the keyboard path carries no axe call.
const AXE_TAGS = ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"];

/** axe finds no violation in `scheme`, on the whole page or in `scope`. */
async function axeClean(page: Page, scheme: "light" | "dark", scope?: string) {
  await page.emulateMedia({ colorScheme: scheme });
  const builder = new AxeBuilder({ page }).withTags(AXE_TAGS);
  const { violations } = await (scope ? builder.include(scope) : builder).analyze();
  expect(violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`), `${scope ?? "page"} ${scheme}`).toEqual([]);
}

/** Presses Tab (or Shift+Tab, to go back) until `target` has focus (keyboard only). */
async function tabTo(page: Page, target: Locator, key: "Tab" | "Shift+Tab" = "Tab") {
  for (let i = 0; i < 40; i += 1) {
    if (await target.evaluate((el) => el === document.activeElement)) return;
    await page.keyboard.press(key);
  }
  throw new Error(`${key} never reached the target`);
}

test("the sheet and History are reachable by keyboard alone", async ({ page, served }) => {
  await page.goto(served.origin + "/");
  await tabTo(page, page.getByLabel("Pairing code"));
  await page.keyboard.type(served.pairingCode);
  await page.keyboard.press("Enter");
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();

  // The team opens with Space, the arrows reach the seat, Return opens its sheet.
  const team = page.getByRole("tree", { name: "Org chart" }).getByRole("treeitem", { name: /^The desk/ });
  await tabTo(page, team);
  await page.keyboard.press("Space");
  await expect(team).toHaveAttribute("aria-expanded", "true");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowDown");
  await expect(scout(page)).toBeFocused();
  await page.keyboard.press("Enter");
  const sheet = page.getByRole("dialog", { name: "Scout seat sheet" });
  await expect(sheet).toBeVisible();

  // Tab reaches the field, and leaving it by Tab saves it.
  await tabTo(page, sheet.getByRole("textbox", { name: "Instructions" }));
  await page.keyboard.type("Keyboard words. ");
  await page.keyboard.press("Tab");
  await expect(page.getByRole("status").filter({ hasText: "Changed Instructions." })).toBeVisible();
  expect(text(served.project)).toContain("Keyboard words.");

  await page.keyboard.press("Escape");
  await expect(sheet).toBeHidden();
  // Focus is back on the seat card; the sidebar comes before it on the page.
  await expect(scout(page)).toBeFocused();
  await tabTo(page, page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Settings" }), "Shift+Tab");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(`${served.origin}/settings/history`);
  await expect(page.getByRole("list", { name: "History" }).getByRole("listitem").filter({ hasText: SEAT_FILE })).toHaveCount(1);
});

for (const scheme of ["light", "dark"] as const) {
  test(`axe: the open sheet, with its Undo toast, is clean in ${scheme}`, async ({ page, served }) => {
    await openOrg(page, served.origin, served.pairingCode);
    const sheet = await openSheet(page);
    await sheet.getByRole("textbox", { name: "Instructions" }).fill("Axe words.");
    await sheet.getByRole("heading", { name: "Scout" }).click();
    await expect(page.getByRole("status").filter({ hasText: "Changed Instructions." })).toBeVisible();
    await axeClean(page, scheme);
  });

  // The edit History lists is made over the API in the page's own session (its
  // CSRF value is read from the sign-in's answer), so no sheet, toast or
  // earlier axe run comes before the one axe call.
  test(`axe: History is clean in ${scheme}`, async ({ page, served }) => {
    const paired = page.waitForResponse((r) => r.url().endsWith("/api/v1/pair"));
    await openOrg(page, served.origin, served.pairingCode);
    const { csrf } = (await (await paired).json()) as { csrf: string };
    const beforeSha256 = createHash("sha256").update(readFileSync(join(served.project, SEAT_FILE))).digest("hex");
    const edited = await page.request.post(`${served.origin}/api/v1/config/edit`, {
      headers: { Origin: served.origin, "x-am-csrf": csrf },
      data: { seat: "scout", field: "instructions", value: "Axe words.", beforeSha256 },
    });
    expect(edited.status(), await edited.text()).toBe(200);

    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Settings" }).click();
    const mine = page.getByRole("list", { name: "History" }).getByRole("listitem").filter({ hasText: SEAT_FILE });
    await expect(mine).toContainText("You");
    await expect(mine.getByRole("button", { name: "Undo" })).toBeVisible();
    // The History page's own region (the shell around it is checked by the other runs).
    await axeClean(page, scheme, ".history-page");
  });
}
