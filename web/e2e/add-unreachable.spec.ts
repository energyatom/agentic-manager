// Story 5.30 (register DR-468; EXPERIENCE "Account card"): the Add Account
// dialog when the app stops answering says so in plain words, with no command,
// terminal or tool named; the error is announced and axe is clean in light and
// dark. The app is made to stop answering by aborting the page's own calls to
// `/api/v1/accounts/add` (the browser then sees what it sees when the server is
// gone: `fetch` fails). The server itself keeps running on the test server
// `agentic-e2e` (./server.ts), so nothing here is real and no key is.
import type { Locator, Page } from "@playwright/test";
import { axeFor } from "./axe";
import { expect, test } from "./server";

test.use({ project: "sheet-seats", answers: {} });

const ADD_PATH = "**/api/v1/accounts/add";
const CANARY = "sk-ant-canary-e2e-5a30-5a5a5a5a-WXYZ";

async function openAccounts(page: Page, origin: string, code: string) {
  await page.goto(origin + "/");
  await page.getByLabel("Pairing code").fill(code);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Models & Costs" }).click();
  await expect(page.getByRole("heading", { name: "Accounts" })).toBeVisible();
}

const dialogOf = (page: Page) => page.getByRole("dialog", { name: "Add an Account" });

async function describe(page: Page): Promise<Locator> {
  await page.getByRole("button", { name: "Add Account" }).click();
  const dialog = dialogOf(page);
  await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "Anthropic" });
  await dialog.getByRole("textbox", { name: "Id" }).fill("cloud");
  return dialog;
}

/** Calls to the add route fail, as when the app has stopped. */
const stopAnswering = (page: Page) => page.route(ADD_PATH, (route) => route.abort("connectionrefused"));

async function saysItPlainly(page: Page, dialog: Locator) {
  // Every failed call ends back at the first step, and the dialog stops changing.
  await expect(dialog.getByRole("textbox", { name: "Id" })).toBeVisible();
  const alert = dialog.getByRole("alert");
  await expect(alert).toHaveText(/not answering.*open the app again.*reload this page/i);
  const text = ((await dialog.textContent()) ?? "").toLowerCase();
  for (const word of ["agentic ", "terminal", "command"]) expect(text).not.toContain(word);
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    const seen = await (await axeFor(page))
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .include("dialog")
      .analyze();
    expect(
      seen.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`),
      `the dialog's error, ${scheme}`,
    ).toEqual([]);
  }
}

test("the dialog says the app is not answering at its first call", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  const dialog = await describe(page);
  await stopAnswering(page);
  await dialog.getByRole("button", { name: "Continue" }).click();
  await saysItPlainly(page, dialog);
});

test("the dialog says it at the new-key check", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  const dialog = await describe(page);
  await dialog.getByRole("button", { name: "Continue" }).click();
  await expect(dialog).toContainText("Calls will go to api.anthropic.com");
  await stopAnswering(page);
  await dialog.getByRole("checkbox", { name: "Check the key with the provider" }).click();
  await saysItPlainly(page, dialog);
});

test("the dialog says it at the confirmed call, and keeps what was typed but the key", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  const dialog = await describe(page);
  await dialog.getByRole("button", { name: "Continue" }).click();
  await dialog.getByLabel("Key", { exact: true }).fill(CANARY);
  const typed = dialog.getByRole("textbox", { name: "Type cloud to confirm" });
  await typed.fill("cloud");
  await stopAnswering(page);
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await saysItPlainly(page, dialog);
  // The renewal after a failed confirm fails too, so the dialog is back at its first step: what was typed there stays.
  await expect(dialog.getByRole("textbox", { name: "Id" })).toHaveValue("cloud");
  await expect(dialog).not.toContainText(CANARY);
});
