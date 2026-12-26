// Story 5.5b (EXPERIENCE "Account card", Migrate…, Confirm… and Put the old
// file back…; AD-15 *Migrate while the project is open*, AD-16): the open
// project still holds its own Accounts file. It is moved from Models & Costs,
// the moved Account is confirmed with a new key, and the file is put back, end
// to end on the test server `agentic-e2e` (./server.ts), whose Keychain is in
// memory. By keyboard alone. Written first.
import type { Locator, Page } from "@playwright/test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { type Answers, expect, OLD_ACCOUNTS, test } from "./server";

/** Shaped like a key, and nobody's. Its last four are all that may be shown. */
const KEY = "sk-ant-canary-e2e-7c7c7c7c7c7c-MNOP";
const MASKED = "••••••••MNOP";
const ANTHROPIC = "GET https://api.anthropic.com/v1/models";
const accepted: Answers = { [ANTHROPIC]: { status: 200, body: '{"data":[{"id":"example-large"}]}' } };

test.use({ project: "old-accounts-seats", answers: accepted });

async function openAccounts(page: Page, origin: string, code: string) {
  await page.goto(origin + "/");
  await page.getByLabel("Pairing code").fill(code);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Models & Costs" }).click();
  await expect(page.getByRole("heading", { name: "Accounts" })).toBeVisible();
}

const card = (page: Page, name: string) =>
  page.getByRole("list", { name: "Accounts" }).getByRole("listitem").filter({ hasText: name });
const migrateButton = (page: Page) => page.getByRole("button", { name: "Migrate…" });
const backButton = (page: Page) => page.getByRole("button", { name: "Put the old file back…" });
const dialogOf = (page: Page) => page.getByRole("dialog");
const typed = (dialog: Locator, what: string) =>
  dialog.getByRole("textbox", { name: `Type ${what} to confirm` });
const yes = (dialog: Locator) => dialog.getByRole("textbox", { name: /^Type yes/ });
const keychain = (log: string[]) => log.filter((line) => /^keychain (get|set|delete) /.test(line));

async function tabTo(page: Page, target: Locator) {
  await expect(target).toBeVisible();
  for (let i = 0; i < 60; i += 1) {
    if (await target.evaluate((element) => element === document.activeElement)) return;
    await page.keyboard.press("Tab");
  }
  await expect(target).toBeFocused();
}

async function typeIn(page: Page, target: Locator, text: string) {
  await tabTo(page, target);
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type(text);
}

async function press(page: Page, target: Locator) {
  await tabTo(page, target);
  await page.keyboard.press("Enter");
}

async function axeClean(page: Page, what: string) {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    const seen = await (await axeFor(page))
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .include("dialog")
      .analyze();
    expect(
      seen.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`),
      `${what} ${scheme}`,
    ).toEqual([]);
  }
}

/** Migrate, typed and sent. */
async function migrate(page: Page) {
  await press(page, migrateButton(page));
  const dialog = dialogOf(page);
  await typeIn(page, typed(dialog, "cloud"), "cloud");
  await typeIn(page, yes(dialog), "yes");
  await press(page, dialog.getByRole("button", { name: "Migrate", exact: true }));
  await expect(dialog).toBeHidden();
}

test("the old file is moved, its Account confirmed, and the file put back", async ({ page, served }) => {
  const file = join(served.project, "models", "accounts.yaml");
  await openAccounts(page, served.origin, served.pairingCode);
  await expect(page.locator("main")).toContainText("models/accounts.yaml");

  // Shown first; closed, nothing is moved.
  await press(page, migrateButton(page));
  const dialog = dialogOf(page);
  await expect(dialog).toContainText("cloud");
  await expect(dialog).toContainText("api.anthropic.com");
  await axeClean(page, "migrate");
  const move = dialog.getByRole("button", { name: "Migrate", exact: true });
  await typeIn(page, yes(dialog), "yes");
  await expect(move, "every id is typed").toBeDisabled();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(migrateButton(page)).toBeFocused();
  expect(existsSync(file)).toBe(true);

  await migrate(page);
  expect(existsSync(file)).toBe(false);
  await expect(migrateButton(page)).toHaveCount(0);
  await expect(card(page, "cloud")).toContainText("Not confirmed");
  expect(keychain(served.log()), "no key is read, stored or deleted").toEqual([]);

  // Confirmed at the destination it came with, with a new key.
  await press(page, card(page, "cloud").getByRole("button", { name: "Confirm…" }));
  await expect(dialog).toContainText("api.anthropic.com");
  await axeClean(page, "confirm");
  await typeIn(page, dialog.getByLabel("New key", { exact: true }), KEY);
  await typeIn(page, typed(dialog, "cloud"), "cloud");
  await typeIn(page, yes(dialog), "yes");
  await press(page, dialog.getByRole("button", { name: "Confirm", exact: true }));
  await expect(dialog).toBeHidden();
  await expect(card(page, "cloud")).toContainText("Ready");
  await expect(card(page, "cloud")).toContainText(MASKED);
  expect(served.log().filter((line) => line === `request ${ANTHROPIC}`)).toHaveLength(1);

  // And back, byte for byte.
  await press(page, backButton(page));
  await axeClean(page, "put back");
  await typeIn(page, typed(dialog, "rollback"), "rollback");
  await typeIn(page, yes(dialog), "yes");
  await press(page, dialog.getByRole("button", { name: "Put it back", exact: true }));
  await expect(dialog).toBeHidden();
  expect(readFileSync(file, "utf8")).toBe(OLD_ACCOUNTS);
  await expect(migrateButton(page)).toBeVisible();
  await expect(page.locator("body")).not.toContainText("agentic accounts");
});

test("an id this Mac has elsewhere shows both destinations and takes a new id", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await page.getByRole("button", { name: "Add Account" }).click();
  const add = page.getByRole("dialog", { name: "Add an Account" });
  await add.getByRole("combobox", { name: "Provider" }).selectOption({ label: "OpenAI-compatible" });
  await add.getByRole("textbox", { name: "Id" }).fill("cloud");
  await add.getByRole("textbox", { name: "Server URL" }).fill("http://127.0.0.1:8080/v1");
  await add.getByRole("checkbox", { name: "This server needs no key" }).check();
  await add.getByRole("button", { name: "Continue" }).click();
  await typed(add, "cloud").fill("cloud");
  await add.getByRole("button", { name: "Add", exact: true }).click();
  await expect(add).toBeHidden();

  await press(page, migrateButton(page));
  const dialog = dialogOf(page);
  await expect(dialog).toContainText("127.0.0.1:8080");
  await expect(dialog).toContainText("api.anthropic.com");
  await axeClean(page, "a clash");
  await typeIn(page, dialog.getByRole("textbox", { name: "New id for cloud" }), "cloud-old");
  await press(page, dialog.getByRole("button", { name: "Continue" }));
  await typeIn(page, typed(dialog, "cloud-old"), "cloud-old");
  await typeIn(page, yes(dialog), "yes");
  await press(page, dialog.getByRole("button", { name: "Migrate", exact: true }));

  await expect(dialog).toBeHidden();
  await expect(card(page, "cloud-old")).toContainText("Not confirmed");
  expect(readFileSync(join(served.project, "seats", "lead.md"), "utf8")).toContain("account: cloud-old");
});

test("a page loaded again after a migrate offers only the way back", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await migrate(page);
  // Left and opened again, which reads it afresh from the server. A reload of
  // the tab signs out (story 3.2), and the only pairing code is used up.
  const nav = page.getByRole("navigation", { name: "Main" });
  await nav.getByRole("link", { name: "Org" }).click();
  await expect(page.getByRole("heading", { name: "Accounts" })).toHaveCount(0);
  const read = page.waitForResponse((r) => new URL(r.url()).pathname === "/api/v1/accounts");
  await nav.getByRole("link", { name: "Models & Costs" }).click();
  await read;
  await expect(backButton(page)).toBeVisible();
  await expect(migrateButton(page)).toHaveCount(0);
});
