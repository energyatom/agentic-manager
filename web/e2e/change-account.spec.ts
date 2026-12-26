// Story 5.5b (EXPERIENCE "Account card", Change…; AD-15 *Change*, *New-key
// check*, AD-17): an Account moved to another address or provider from its
// card, end to end on the test server `agentic-e2e` (./server.ts): its
// Keychain is in memory and its answers come from a file, so no provider is
// called and no key is real. An address change keeps the key and calls
// nobody; a provider change takes a new key, checked at the new host. By
// keyboard alone. Written first.
//
// Confirm… is in migrate-accounts.spec.ts, where a moved Account waits for it.
// On the desk only: a change cut short (crates/am-app/tests/accounts_card.rs).
import type { Locator, Page } from "@playwright/test";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { type Answers, expect, test } from "./server";

/** Shaped like keys, and nobody's. Their last four are all that may be shown. */
const OLD = "canary-e2e-old-5a5a5a5a5a5a5a5a-QRST";
const NEW = "sk-ant-canary-new-6b6b6b6b6b6b-WXYZ";
const OLD_MASKED = "••••••••QRST";
const NEW_MASKED = "••••••••WXYZ";

const HERE = "https://models.example/v1";
const THERE = "https://models2.example/v1";
const ANTHROPIC = "GET https://api.anthropic.com/v1/models";
const accepted: Answers = { [ANTHROPIC]: { status: 200, body: '{"data":[{"id":"example-large"}]}' } };

test.use({ project: "sheet-seats", answers: accepted });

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
const changeButton = (page: Page, name: string) => card(page, name).getByRole("button", { name: "Change…" });
const changeDialog = (page: Page) => page.getByRole("dialog", { name: "Change router" });
const provider = (dialog: Locator) => dialog.getByRole("combobox", { name: "Provider" });
const address = (dialog: Locator) => dialog.getByRole("textbox", { name: "Server URL" });
const next = (dialog: Locator) => dialog.getByRole("button", { name: "Continue" });
const keyField = (dialog: Locator) => dialog.getByLabel("New key", { exact: true });
const check = (dialog: Locator) => dialog.getByRole("checkbox", { name: "Check the key with the provider" });
const idField = (dialog: Locator) => dialog.getByRole("textbox", { name: "Type router to confirm" });
const yesField = (dialog: Locator) => dialog.getByRole("textbox", { name: "Type yes to change it" });
const send = (dialog: Locator) => dialog.getByRole("button", { name: "Change", exact: true });
const writes = (log: string[]) => log.filter((line) => /^keychain (set|delete) /.test(line));
const requests = (log: string[]) => log.filter((line) => line.startsWith("request GET https://"));

/** Tab until `target` has focus: it is in the order, and nothing traps it. */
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

/** The Account `router` at HERE with the old key, added with no check. */
async function addRouter(page: Page) {
  await page.getByRole("button", { name: "Add Account" }).click();
  const dialog = page.getByRole("dialog", { name: "Add an Account" });
  await provider(dialog).selectOption({ label: "OpenAI-compatible" });
  await dialog.getByRole("textbox", { name: "Id" }).fill("router");
  await address(dialog).fill(HERE);
  await next(dialog).click();
  await check(dialog).uncheck();
  await dialog.getByLabel("Key", { exact: true }).fill(OLD);
  await idField(dialog).fill("router");
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(card(page, "router")).toContainText(OLD_MASKED);
}

/** To Anthropic, up to the fields that confirm it. */
async function toAnthropic(page: Page) {
  await press(page, changeButton(page, "router"));
  const dialog = changeDialog(page);
  await tabTo(page, provider(dialog));
  await page.keyboard.type("Anthropic");
  await expect(provider(dialog).locator("option:checked")).toHaveText("Anthropic");
  await press(page, next(dialog));
  await expect(dialog).toContainText("api.anthropic.com");
  return dialog;
}

async function confirmWith(page: Page, dialog: Locator, key: string | null) {
  if (key !== null) await typeIn(page, keyField(dialog), key);
  await typeIn(page, idField(dialog), "router");
  await typeIn(page, yesField(dialog), "yes");
  await press(page, send(dialog));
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

/** Every file under `dir` whose bytes hold `text`. */
function holding(dir: string, text: string): string[] {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile())
    .map((entry) => join(entry.parentPath, entry.name))
    .filter((file) => readFileSync(file).includes(text));
}

test("an address change shows both addresses, keeps the key and calls nobody", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addRouter(page);
  const before = writes(served.log()).length;
  const open = changeButton(page, "router");
  await press(page, open);
  const dialog = changeDialog(page);
  await expect(address(dialog)).toHaveValue(HERE);
  await typeIn(page, address(dialog), THERE);
  await press(page, next(dialog));

  await expect(dialog).toContainText("models.example");
  await expect(dialog).toContainText("models2.example");
  await expect(keyField(dialog)).toHaveCount(0);
  await expect(check(dialog)).toHaveCount(0);
  await axeClean(page, "an address change");
  // The id typed exactly and a yes, both.
  await typeIn(page, idField(dialog), "route");
  await typeIn(page, yesField(dialog), "yes");
  await expect(send(dialog)).toBeDisabled();
  // Back to the id: on CI's Firefox, Tab past the last button did not come round.
  await page.keyboard.press("Shift+Tab");
  await expect(idField(dialog)).toBeFocused();
  await confirmWith(page, dialog, null);

  await expect(dialog).toBeHidden();
  await expect(open).toBeFocused();
  await expect(card(page, "router")).toContainText("models2.example");
  await expect(card(page, "router")).toContainText(OLD_MASKED);
  expect(writes(served.log())).toHaveLength(before);
  expect(requests(served.log())).toHaveLength(0);
});

test("a provider change checks the new key at the new host and replaces the old one", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addRouter(page);
  const before = writes(served.log()).length;
  const dialog = await toAnthropic(page);
  await expect(dialog).toContainText("models.example");
  await expect(keyField(dialog)).toHaveAttribute("type", "password");
  await expect(keyField(dialog)).toHaveAttribute("autocomplete", "off");
  await expect(check(dialog)).toBeChecked();
  await axeClean(page, "a provider change");
  await confirmWith(page, dialog, NEW);

  await expect(dialog).toBeHidden();
  await expect(card(page, "router")).toContainText("api.anthropic.com");
  await expect(card(page, "router")).toContainText(NEW_MASKED);
  await expect(card(page, "router")).toContainText("Ready");
  expect(requests(served.log())).toEqual([`request ${ANTHROPIC}`]);
  expect(writes(served.log()).slice(before)).toEqual(["keychain delete router", "keychain set router"]);
  const html = await page.evaluate(() =>
    JSON.stringify([{ ...localStorage }, { ...sessionStorage }, location.href, document.documentElement.outerHTML]),
  );
  for (const key of [OLD, NEW]) {
    expect(html).not.toContain(key);
    expect(holding(served.home, key)).toEqual([]);
    expect(holding(served.project, key)).toEqual([]);
    expect(served.log().join("\n")).not.toContain(key);
  }
});

test.describe("a new key the new provider refuses", () => {
  test.use({ answers: { [ANTHROPIC]: { status: 401, body: `{"error":{"message":"canary body ${NEW}"}}` } } });

  test("changes nothing, and the check cannot be skipped now", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addRouter(page);
    const before = writes(served.log());
    const dialog = await toAnthropic(page);
    await confirmWith(page, dialog, NEW);
    await expect(dialog.getByRole("alert")).toContainText("That key was refused by Anthropic. Check it and try again.");
    await expect(keyField(dialog)).toHaveValue("");
    await expect(check(dialog)).toBeChecked();
    await expect(check(dialog)).toBeDisabled();
    await expect(page.locator("body")).not.toContainText("canary body");
    expect(writes(served.log())).toEqual(before);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(changeButton(page, "router")).toBeFocused();
    await expect(card(page, "router")).toContainText("models.example");
    await expect(card(page, "router")).toContainText(OLD_MASKED);
  });
});

test("a local server's card has no Change button", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addRouter(page);
  await expect(changeButton(page, "router")).toHaveCount(1);
  for (const name of ["LM Studio", "Ollama"]) {
    await expect(card(page, name)).toHaveCount(1);
    await expect(changeButton(page, name)).toHaveCount(0);
  }
});
