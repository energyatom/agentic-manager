// Story 5.21 (EXPERIENCE "Account card", Replace key…; AD-15 *Key
// replacement*, *New-key check*, AD-17): a stored key replaced from its card,
// end to end on the test server `agentic-e2e` (./server.ts): its Keychain is
// in memory and its answers come from a file, so no provider is called and no
// key is real. The new key is checked, refused, not proven or skipped; the old
// and the new one are in no answer, storage, address, file or log. Written
// first.
//
// Tested on the desk only (crates/am-e2e/tests/trust/rule_12_account_key_replace.rs
// and widening_account_key_replace.rs): a key a real run found revoked (here
// the list answer is rewritten to that state) and a replacement cut short.
import type { Locator, Page, Response } from "@playwright/test";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { type Answers, expect, test } from "./server";

/** Shaped like keys, and nobody's. Their last four are all that may be shown. */
const OLD = "sk-ant-canary-e2e-5a5a5a5a5a5a-QRST";
const NEW = "sk-ant-canary-new-6b6b6b6b6b6b-WXYZ";
const OLD_MASKED = "••••••••QRST";
const NEW_MASKED = "••••••••WXYZ";

const ANTHROPIC = "GET https://api.anthropic.com/v1/models";
const REPLACE_PATH = "/api/v1/accounts/replace-key";
const accepted: Answers = { [ANTHROPIC]: { status: 200, body: '{"data":[{"id":"example-large"}]}' } };

test.use({ project: "sheet-seats", answers: accepted });

async function openAccounts(page: Page, origin: string, code: string) {
  await page.goto(origin + "/");
  await page.getByLabel("Pairing code").fill(code);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Models & Costs" }).click();
  await expect(page).toHaveURL(`${origin}/models`);
  await expect(page.getByRole("heading", { name: "Accounts" })).toBeVisible();
}

const card = (page: Page, name: string) =>
  page.getByRole("list", { name: "Accounts" }).getByRole("listitem").filter({ hasText: name });
const replaceButton = (page: Page, name: string) => card(page, name).getByRole("button", { name: "Replace key…" });
const replaceDialog = (page: Page) => page.getByRole("dialog", { name: "Replace the key of cloud" });
const keyField = (dialog: Locator) => dialog.getByLabel("New key", { exact: true });
const check = (dialog: Locator) => dialog.getByRole("checkbox", { name: "Check the key with the provider" });
const idField = (dialog: Locator) => dialog.getByRole("textbox", { name: "Type cloud to confirm" });
const yesField = (dialog: Locator) => dialog.getByRole("textbox", { name: "Type yes to replace it" });
const send = (dialog: Locator) => dialog.getByRole("button", { name: "Replace key", exact: true });
const status = (page: Page, text: string) => page.getByRole("status").filter({ hasText: text });
const writes = (log: string[]) => log.filter((line) => /^keychain (set|delete) /.test(line));
const requests = (log: string[]) => log.filter((line) => line === `request ${ANTHROPIC}`);

/** The Account `cloud` with the old key, added with no check, so the log holds no request yet. */
async function addCloud(page: Page) {
  await page.getByRole("button", { name: "Add Account" }).click();
  const dialog = page.getByRole("dialog", { name: "Add an Account" });
  await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "Anthropic" });
  await dialog.getByRole("textbox", { name: "Id" }).fill("cloud");
  await dialog.getByRole("button", { name: "Continue" }).click();
  await check(dialog).uncheck();
  await dialog.getByLabel("Key", { exact: true }).fill(OLD);
  await idField(dialog).fill("cloud");
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(card(page, "cloud")).toContainText(OLD_MASKED);
}

/** The dialog of `cloud`, once it shows what would be done. */
async function openReplace(page: Page) {
  await replaceButton(page, "cloud").click();
  const dialog = replaceDialog(page);
  await expect(dialog).toContainText("Calls will go to api.anthropic.com");
  return dialog;
}

async function fillAndSend(dialog: Locator, key: string) {
  await keyField(dialog).fill(key);
  await idField(dialog).fill("cloud");
  await yesField(dialog).fill("yes");
  await send(dialog).click();
}

async function axeClean(page: Page, what: string, scope: string) {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    const seen = await (await axeFor(page))
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .include(scope)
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

test("a Ready card's key is replaced, and neither key is anywhere but the Keychain", async ({ page, served }) => {
  const answers: Response[] = [];
  page.on("response", (response) => {
    if (response.url().includes("/api/")) answers.push(response);
  });
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  await expect(card(page, "cloud")).toContainText("Ready");
  const before = writes(served.log()).length;

  const dialog = await openReplace(page);
  await expect(dialog).toContainText("cloud");
  await expect(dialog).toContainText("revoke");
  await expect(keyField(dialog)).toHaveAttribute("type", "password");
  await expect(keyField(dialog)).toHaveAttribute("autocomplete", "off");
  await expect(check(dialog)).toBeChecked();

  // The id typed exactly and a yes, both.
  await keyField(dialog).fill(NEW);
  await expect(send(dialog)).toBeDisabled();
  await idField(dialog).fill("clout");
  await yesField(dialog).fill("yes");
  await expect(send(dialog)).toBeDisabled();
  await idField(dialog).fill("cloud");
  await yesField(dialog).fill("y");
  await expect(send(dialog)).toBeDisabled();
  await yesField(dialog).fill("yes");
  await expect(send(dialog)).toBeEnabled();
  expect(writes(served.log()), "nothing is touched before it is confirmed").toHaveLength(before);
  expect(requests(served.log())).toHaveLength(0);
  await send(dialog).click();

  await expect(dialog).toBeHidden();
  await expect(card(page, "cloud")).toContainText(NEW_MASKED);
  await expect(card(page, "cloud")).not.toContainText(OLD_MASKED);
  await expect(card(page, "cloud")).toContainText("Ready");
  await expect(status(page, "revoke")).toBeVisible();
  await expect(page.locator("body")).not.toContainText("agentic accounts change");
  expect(requests(served.log())).toHaveLength(1);
  expect(writes(served.log()).slice(before)).toEqual(["keychain delete cloud", "keychain set cloud"]);
  expect(answers.some((response) => response.url().endsWith(REPLACE_PATH))).toBe(true);

  const inPage = await page.evaluate(() =>
    JSON.stringify([
      { ...localStorage },
      { ...sessionStorage },
      document.cookie,
      window.location.href,
      history.state,
      document.documentElement.outerHTML,
      [...document.querySelectorAll("input")].map((input) => input.value),
    ]),
  );
  const texts = await Promise.all(answers.map((response) => response.text().catch(() => "")));
  for (const key of [OLD, NEW]) {
    expect(inPage).not.toContain(key);
    for (const text of texts) expect(text).not.toContain(key);
    for (const response of answers) expect(response.url()).not.toContain(key);
    expect(holding(served.home, key)).toEqual([]);
    expect(holding(served.project, key)).toEqual([]);
    expect(served.log().join("\n")).not.toContain(key);
  }
});

test("a card whose key the provider refused is Ready once it is replaced", async ({ page, served }) => {
  let revoked = true;
  // Only the state is made up; a real one needs a run on a cloud Account.
  await page.route("**/api/v1/accounts", async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    for (const one of body.cards ?? []) {
      if (!revoked || one.id !== "cloud") continue;
      one.state = "key-refused";
      one.words = "Anthropic refused this key. Seats using it are on their fallback. Replace key…";
      one.action = "Replace key…";
    }
    await route.fulfill({ response, json: body });
  });
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  await expect(card(page, "cloud")).toContainText("Key refused");
  const dialog = await openReplace(page);
  revoked = false;
  await fillAndSend(dialog, NEW);
  await expect(dialog).toBeHidden();
  await expect(card(page, "cloud")).toContainText("Ready");
  await expect(card(page, "cloud")).toContainText(NEW_MASKED);
  await expect(card(page, "cloud")).not.toContainText("Key refused");
});

test.describe("a refused new key", () => {
  test.use({ answers: { [ANTHROPIC]: { status: 401, body: `{"error":{"message":"canary body ${NEW}"}}` } } });

  test("says so, keeps the old key and empties the field; the check cannot be skipped now", async ({
    page,
    served,
  }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addCloud(page);
    const before = writes(served.log());
    const dialog = await openReplace(page);
    await fillAndSend(dialog, NEW);
    await expect(dialog.getByRole("alert")).toContainText("That key was refused by Anthropic. Check it and try again.");
    await expect(keyField(dialog)).toHaveValue("");
    await expect(check(dialog)).toBeChecked();
    await expect(check(dialog)).toBeDisabled();
    await expect(page.locator("body")).not.toContainText("canary body");
    await expect(page.locator("body")).not.toContainText(NEW);
    expect(writes(served.log())).toEqual(before);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(card(page, "cloud")).toContainText(OLD_MASKED);
  });

  test("is never asked about when the check was skipped before it ran", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addCloud(page);
    const dialog = await openReplace(page);
    await check(dialog).uncheck();
    await fillAndSend(dialog, NEW);
    await expect(dialog).toBeHidden();
    await expect(card(page, "cloud")).toContainText(NEW_MASKED);
    expect(requests(served.log())).toHaveLength(0);
  });

  test("a key typed and not sent is gone when the dialog is closed", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addCloud(page);
    const before = writes(served.log());
    const dialog = await openReplace(page);
    await keyField(dialog).fill(NEW);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await openReplace(page);
    await expect(keyField(dialog)).toHaveValue("");
    expect(writes(served.log())).toEqual(before);
  });
});

test.describe("a check that proves nothing", () => {
  test.use({ answers: { [ANTHROPIC]: { status: 503, body: `{"error":{"message":"canary body ${NEW}"}}` } } });

  test("saves the key and says it couldn't check it, by the status alone", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addCloud(page);
    const dialog = await openReplace(page);
    await fillAndSend(dialog, NEW);
    await expect(dialog).toBeHidden();
    await expect(card(page, "cloud")).toContainText(NEW_MASKED);
    await expect(status(page, "couldn't check this key")).toContainText("503");
    await expect(page.locator("body")).not.toContainText("canary body");
    expect(requests(served.log())).toHaveLength(1);
  });
});

test("a keyless Account and a local server have no Replace key button", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  await page.getByRole("button", { name: "Add Account" }).click();
  const dialog = page.getByRole("dialog", { name: "Add an Account" });
  await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "OpenAI-compatible" });
  await dialog.getByRole("textbox", { name: "Id" }).fill("bench");
  await dialog.getByRole("textbox", { name: "Server URL" }).fill("http://127.0.0.1:8080/v1");
  await dialog.getByRole("checkbox", { name: "This server needs no key" }).check();
  await dialog.getByRole("button", { name: "Continue" }).click();
  await dialog.getByRole("textbox", { name: "Type bench to confirm" }).fill("bench");
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(card(page, "bench")).toBeVisible();

  await expect(replaceButton(page, "cloud")).toHaveCount(1);
  for (const name of ["bench", "LM Studio", "Ollama"]) {
    await expect(card(page, name)).toHaveCount(1);
    await expect(replaceButton(page, name)).toHaveCount(0);
  }
});

test("replacing needs no mouse, and focus returns to the button", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  /** Tab until `target` has focus: it is in the order, and nothing traps it. */
  const tabTo = async (target: Locator) => {
    for (let i = 0; i < 40; i += 1) {
      if (await target.evaluate((element) => element === document.activeElement)) return;
      await page.keyboard.press("Tab");
    }
    await expect(target).toBeFocused();
  };
  const open = replaceButton(page, "cloud");
  await expect(open).toBeVisible();
  await tabTo(open);
  await page.keyboard.press("Enter");
  const dialog = replaceDialog(page);
  await expect(keyField(dialog)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(open).toBeFocused();

  await page.keyboard.press("Enter");
  // What is typed before the sentence is there is cleared when it comes.
  await expect(dialog).toContainText("Calls will go to api.anthropic.com");
  await tabTo(keyField(dialog));
  await page.keyboard.type(NEW);
  await tabTo(idField(dialog));
  await page.keyboard.type("cloud");
  await tabTo(yesField(dialog));
  await page.keyboard.type("yes");
  await tabTo(send(dialog));
  await page.keyboard.press("Enter");
  await expect(dialog).toBeHidden();
  await expect(card(page, "cloud")).toContainText(NEW_MASKED);
  await expect(open).toBeFocused();
});

test("the Replace key dialog is axe clean in light and dark", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  await openReplace(page);
  await axeClean(page, "replace", "dialog");
});
