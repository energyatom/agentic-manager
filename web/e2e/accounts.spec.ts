// Story 5.5a (EXPERIENCE "Account card", "Local server: no model loaded";
// key-models-doctor-history.html §1): Models & Costs › Accounts, end to end on
// the test server `agentic-e2e` (./server.ts, AGENTIC_E2E_BIN): its Keychain is
// in memory and its answers come from a file, so no provider is called and no
// key is real. An Account is added with its key checked, refused, not proven
// or skipped, an OpenAI-compatible one shows where its calls go, an Account is
// removed with its id and a yes, a removal is refused while seats name it, and
// a local server with no model loaded is amber. Written first.
//
// Tested on the desk only (crates/am-app/tests/accounts_card.rs), because this
// helper does not set them up: a key refused in a run (KEY_REVOKED, a run's
// journal), a removal cut short (REMOVE_UNFINISHED, a crash) and a project
// whose folder or disk is away (REMOVE_UNREACHABLE and REMOVE_UNMOUNTED, a
// second known project).
import type { Locator, Page, Response } from "@playwright/test";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { type Answers, expect, test } from "./server";

/** Shaped like a key, and nobody's. Its last four are all that may be shown. */
const CANARY = "sk-ant-canary-e2e-5a5a5a5a5a5a-QRST";
const MASKED = "••••••••QRST";

const ANTHROPIC = "GET https://api.anthropic.com/v1/models";
const LM_STUDIO = "GET http://127.0.0.1:1234/api/v1/models";
const LOCAL = "GET http://127.0.0.1:8080/v1/models";

const fixture = (name: string) => readFileSync(join(import.meta.dirname, "../../fixtures/http/lmstudio", name), "utf8");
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
const addButton = (page: Page) => page.getByRole("button", { name: "Add Account" });
const addDialog = (page: Page) => page.getByRole("dialog", { name: "Add an Account" });
const removeDialog = (page: Page, id: string) => page.getByRole("dialog", { name: `Remove ${id}` });
const keychain = (log: string[], kind: string) => log.filter((line) => line.startsWith(`keychain ${kind} `));
const requests = (log: string[], url: string) => log.filter((line) => line === `request ${url}`);

/** The first step: what and where. Its answer is the sentence and the host. */
async function describe(page: Page, id: string, provider: string, url?: string) {
  await addButton(page).click();
  const dialog = addDialog(page);
  await expect(dialog.getByRole("combobox", { name: "Provider" }), "no provider is chosen").toHaveValue("");
  await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: provider });
  await dialog.getByRole("textbox", { name: "Id" }).fill(id);
  if (url !== undefined) await dialog.getByRole("textbox", { name: "Server URL" }).fill(url);
  return dialog;
}

const keyField = (dialog: Locator) => dialog.getByLabel("Key", { exact: true });
const typeId = (dialog: Locator, id: string) => dialog.getByRole("textbox", { name: `Type ${id} to confirm` }).fill(id);

async function addCloud(page: Page) {
  const dialog = await describe(page, "cloud", "Anthropic");
  await dialog.getByRole("button", { name: "Continue" }).click();
  await keyField(dialog).fill(CANARY);
  await typeId(dialog, "cloud");
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await expect(dialog).toBeHidden();
}

/** `scope` is the part of the page that is read; all of it without one. */
async function axeClean(page: Page, what: string, scope?: string) {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    const axe = (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]);
    const seen = await (scope === undefined ? axe : axe.include(scope)).analyze();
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

test("a cloud Account is added with its key checked once, and the key is nowhere but the Keychain", async ({
  page,
  served,
}) => {
  const answers: Response[] = [];
  page.on("response", (response) => {
    if (response.url().includes("/api/")) answers.push(response);
  });
  await openAccounts(page, served.origin, served.pairingCode);
  const dialog = await describe(page, "cloud", "Anthropic");
  await dialog.getByRole("button", { name: "Continue" }).click();
  await expect(dialog).toContainText("Calls will go to api.anthropic.com");
  await expect(keyField(dialog)).toHaveAttribute("type", "password");
  await expect(keyField(dialog)).toHaveAttribute("autocomplete", "off");
  await expect(dialog.getByRole("checkbox", { name: "Check the key with the provider" })).toBeChecked();
  expect(keychain(served.log(), "set"), "nothing is stored before Add").toEqual([]);

  await keyField(dialog).fill(CANARY);
  await expect(dialog.getByRole("button", { name: "Add", exact: true })).toBeDisabled();
  await typeId(dialog, "cloud");
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await expect(dialog).toBeHidden();

  await expect(card(page, "cloud")).toContainText(MASKED);
  await expect(card(page, "cloud")).toContainText("api.anthropic.com");
  await expect(card(page, "cloud")).not.toContainText("On this Mac");
  expect(requests(served.log(), ANTHROPIC)).toHaveLength(1);
  expect(keychain(served.log(), "set")).toEqual(["keychain set cloud"]);

  // The key left the page, and no answer, storage, address or file holds it.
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
  expect(inPage).not.toContain(CANARY);
  for (const response of answers) {
    expect(await response.text().catch(() => ""), response.url()).not.toContain(CANARY);
    expect(response.url()).not.toContain(CANARY);
    if (response.url().includes("/api/v1/accounts")) expect(response.headers()["cache-control"]).toBe("no-store");
  }
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Settings" }).click();
  await expect(page.getByRole("list", { name: "History" })).toBeVisible();
  await expect(page.locator("body")).not.toContainText(CANARY);
  expect(holding(served.home, CANARY)).toEqual([]);
  expect(holding(served.project, CANARY)).toEqual([]);
  expect(served.log().join("\n")).not.toContain(CANARY);
});

test.describe("a refused key", () => {
  test.use({ answers: { [ANTHROPIC]: { status: 401, body: `{"error":{"message":"invalid x-api-key ${CANARY}"}}` } } });

  test("says so, stores nothing and empties the field; the check cannot be skipped now", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    const dialog = await describe(page, "cloud", "Anthropic");
    await dialog.getByRole("button", { name: "Continue" }).click();
    await keyField(dialog).fill(CANARY);
    await typeId(dialog, "cloud");
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    await expect(dialog.getByRole("alert")).toContainText(
      "That key was refused by Anthropic. Check it and try again.",
    );
    await expect(keyField(dialog)).toHaveValue("");
    await expect(page.locator("body")).not.toContainText(CANARY);
    expect(keychain(served.log(), "set")).toEqual([]);

    // Skipping is chosen before the check runs, never after a refusal.
    const check = dialog.getByRole("checkbox", { name: "Check the key with the provider" });
    await expect(check).toBeChecked();
    await expect(check).toBeDisabled();
  });

  test("is never asked about when the check was skipped before it ran", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    const dialog = await describe(page, "cloud", "Anthropic");
    await dialog.getByRole("button", { name: "Continue" }).click();
    await dialog.getByRole("checkbox", { name: "Check the key with the provider" }).uncheck();
    await keyField(dialog).fill(CANARY);
    await typeId(dialog, "cloud");
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(card(page, "cloud")).toContainText(MASKED);
    expect(requests(served.log(), ANTHROPIC)).toHaveLength(0);
  });

  test("a key typed and not sent is gone when the dialog is closed", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    const dialog = await describe(page, "cloud", "Anthropic");
    await dialog.getByRole("button", { name: "Continue" }).click();
    await keyField(dialog).fill(CANARY);
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(addButton(page)).toBeFocused();
    await addButton(page).click();
    const values = await page.evaluate(() => [...document.querySelectorAll("input")].map((input) => input.value));
    expect(values).not.toContain(CANARY);
    expect(served.log()).not.toContain("keychain set cloud");
  });
});

test.describe("a check that proves nothing", () => {
  test.use({ answers: { [ANTHROPIC]: { status: 503, body: `{"error":{"message":"canary body ${CANARY}"}}` } } });

  test("adds the Account and says it couldn't check this key, by the status alone", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addCloud(page);
    await expect(card(page, "cloud")).toContainText(MASKED);
    const said = page.getByRole("status").filter({ hasText: "couldn't check this key" });
    await expect(said).toContainText("503");
    await expect(page.locator("body")).not.toContainText("canary body");
    await expect(page.locator("body")).not.toContainText(CANARY);
    expect(requests(served.log(), ANTHROPIC)).toHaveLength(1);
    expect(keychain(served.log(), "set")).toEqual(["keychain set cloud"]);
  });
});

test.describe("an OpenAI-compatible server", () => {
  test.use({ answers: { [LOCAL]: { status: 200, body: '{"data":[{"id":"model-a"},{"id":"model-b"}]}' } } });

  test("says before Add where its calls go, and lists its models after", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    const remote = await describe(page, "router", "OpenAI-compatible", "https://openrouter.ai/api/v1");
    await remote.getByRole("button", { name: "Continue" }).click();
    await expect(remote).toContainText("Calls will go to openrouter.ai");
    await page.keyboard.press("Escape");
    await expect(remote).toBeHidden();

    const local = await describe(page, "bench", "OpenAI-compatible", "http://127.0.0.1:8080/v1");
    await local.getByRole("checkbox", { name: "This server needs no key" }).check();
    await local.getByRole("button", { name: "Continue" }).click();
    await expect(local).toContainText("On this Mac · 127.0.0.1:8080");
    await expect(keyField(local)).toHaveCount(0);
    await typeId(local, "bench");
    await local.getByRole("button", { name: "Add", exact: true }).click();
    await expect(local).toBeHidden();
    await expect(card(page, "bench")).toContainText("On this Mac");
    await expect(page.locator("body")).toContainText("model-a");
    await expect(page.locator("body")).toContainText("model-b");
    expect(keychain(served.log(), "set")).toEqual([]);
  });

  test("an address on the local network, or the app's own port, is refused in words", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    for (const url of ["http://192.168.1.20:8080/v1", `${served.origin}/v1`]) {
      const dialog = await describe(page, "llama", "OpenAI-compatible", url);
      await dialog.getByRole("button", { name: "Continue" }).click();
      await expect(dialog.getByRole("alert")).toContainText(
        "Agentic Manager only calls servers on this Mac or on the internet, not on your local network.",
      );
      await page.keyboard.press("Escape");
      await expect(dialog).toBeHidden();
    }
    expect(served.log().filter((line) => line.includes("192.168.1.20"))).toEqual([]);
  });
});

test("an Account is removed with its id and a yes, and the key goes with it unless it is kept", async ({
  page,
  served,
}) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  // Its card reads the key once, to show its last four characters.
  await expect(card(page, "cloud")).toContainText(MASKED);
  const before = keychain(served.log(), "get").length;
  await card(page, "cloud").getByRole("button", { name: "Remove" }).click();
  const dialog = removeDialog(page, "cloud");
  await expect(dialog).toContainText("The key will be deleted from this Mac's Keychain");
  const keep = dialog.getByRole("switch", { name: "Keep the key in the Keychain" });
  await expect(keep).not.toBeChecked();
  await keep.click();
  await expect(dialog).toContainText("stays in this Mac's Keychain");
  await keep.click();
  await expect(dialog).toContainText("The key will be deleted from this Mac's Keychain");

  const remove = dialog.getByRole("button", { name: "Remove", exact: true });
  await expect(remove).toBeDisabled();
  await dialog.getByRole("textbox", { name: "Type cloud to confirm" }).fill("clout");
  await dialog.getByRole("textbox", { name: "Type yes to remove it" }).fill("yes");
  await expect(remove).toBeDisabled();
  await dialog.getByRole("textbox", { name: "Type cloud to confirm" }).fill("cloud");
  await expect(remove).toBeEnabled();
  expect(keychain(served.log(), "delete"), "nothing is deleted before it is confirmed").toEqual([]);
  await remove.click();

  await expect(dialog).toBeHidden();
  await expect(card(page, "cloud")).toHaveCount(0);
  expect(keychain(served.log(), "delete")).toEqual(["keychain delete cloud"]);
  expect(keychain(served.log(), "get").length, "a removal never reads the key").toBe(before);
});

// Story 5.27 (DR-443). The server's own answers, but the first one says its
// token is nearly over, so Remove asks for another, which is held back.
test("closing Remove while its confirmation is renewed removes nothing", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  await expect(card(page, "cloud")).toContainText(MASKED);

  const sent: string[] = [];
  let release = () => {};
  const held = new Promise<void>((resolve) => (release = resolve));
  await page.route("**/api/v1/accounts/remove", async (route) => {
    sent.push(route.request().postData() ?? "");
    const nth = sent.length;
    // Held before the server sees it: its token too comes after the close.
    if (nth === 2) await held;
    const response = await route.fetch();
    if (nth !== 1) return route.fulfill({ response });
    const issued = (await response.json()) as object;
    return route.fulfill({ response, json: { ...issued, expiresAt: new Date(Date.now() + 1000).toISOString() } });
  });

  await card(page, "cloud").getByRole("button", { name: "Remove" }).click();
  const dialog = removeDialog(page, "cloud");
  await expect(dialog).toContainText("The key will be deleted from this Mac's Keychain");
  await typeId(dialog, "cloud");
  await dialog.getByRole("textbox", { name: "Type yes to remove it" }).fill("yes");
  await dialog.getByRole("button", { name: "Remove", exact: true }).click();
  await expect.poll(() => sent.length, "the renewal is on its way").toBe(2);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toBeHidden();

  const answered = page.waitForResponse("**/api/v1/accounts/remove");
  release();
  await (await answered).finished();
  // Long enough for a confirmed call to be sent and to remove the Account.
  await page.waitForTimeout(1000);
  expect(sent).toHaveLength(2);
  expect(sent.join()).not.toContain("confirmToken");
  expect(keychain(served.log(), "delete")).toEqual([]);
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Settings" }).click();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Models & Costs" }).click();
  await expect(card(page, "cloud")).toContainText(MASKED);
});

test("an Account a hand edit took out says to Reload first; after the banner's Reload it can be removed", async ({
  page,
  served,
}) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  const file = holding(served.home, "id: cloud").find((path) => path.endsWith("/accounts.yaml"))!;
  const text = readFileSync(file, "utf8");
  const without = `${text.slice(0, text.indexOf("accounts:"))}accounts: []\n`;
  const banner = page.getByRole("region", { name: "Config changed on disk" });
  const left = card(page, "cloud");
  // The open page asks every few seconds; the cards follow the banner.
  const edited = async () => {
    writeFileSync(file, without);
    await expect(banner).toContainText("accounts.yaml changed outside the app.", { timeout: 15_000 });
    await expect(left).toContainText("Not in the Accounts file");
    await expect(left).toContainText("choose Reload");
    await expect(left).not.toContainText("Remove it");
  };
  await expect(left).toContainText("Ready");
  await edited();
  writeFileSync(file, text);
  await expect(banner).toBeHidden({ timeout: 15_000 });
  await expect(left).toContainText("Ready");
  await expect(left).not.toContainText("Reload");

  await edited();
  await banner.getByRole("button", { name: "Reload" }).click();
  await expect(banner).toBeHidden();
  await expect(left).toContainText("Remove it to end its record");

  await left.getByRole("button", { name: "Remove" }).click();
  const dialog = removeDialog(page, "cloud");
  await expect(dialog).toContainText("The key will be deleted from this Mac's Keychain");
  await typeId(dialog, "cloud");
  await dialog.getByRole("textbox", { name: "Type yes to remove it" }).fill("yes");
  await dialog.getByRole("button", { name: "Remove", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(left).toHaveCount(0);
  expect(keychain(served.log(), "delete")).toEqual(["keychain delete cloud"]);
});

test.describe("an Account that seats name", () => {
  test.use({ project: "account-seats" });

  test("is not removed: each seat is listed with its fix", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addCloud(page);
    await card(page, "cloud").getByRole("button", { name: "Remove" }).click();
    const dialog = removeDialog(page, "cloud");
    await expect(dialog).toContainText("Change Lead's model, then remove");
    await expect(dialog).toContainText("Change Scout's model, then remove");
    await expect(dialog).not.toContainText(/fall(s|ing)? back/i);
    await expect(dialog.getByRole("button", { name: "Remove", exact: true })).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(card(page, "cloud")).toBeVisible();
    expect(keychain(served.log(), "delete")).toEqual([]);
  });
});

test.describe("a local server with no model loaded", () => {
  test.use({ answers: { [LM_STUDIO]: { status: 200, body: fixture("models_none_loaded.json") } } });

  test("is amber in the settled words, and Check again picks a model up", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    const studio = card(page, "LM Studio");
    await expect(studio).toContainText("On this Mac");
    await expect(studio).toContainText(
      "LM Studio is running, but no model is loaded. Load one in LM Studio, then Check again.",
    );
    await expect(studio.getByRole("alert")).toHaveCount(0);
    const asked = requests(served.log(), LM_STUDIO).length;
    await page.waitForTimeout(1500);
    expect(requests(served.log(), LM_STUDIO).length, "asked only when the page opens").toBe(asked);

    served.answer({ [LM_STUDIO]: { status: 200, body: fixture("models_loaded.json") } });
    await studio.getByRole("button", { name: "Check again" }).click();
    await expect(studio).toContainText("gemma-4-e4b");
    await expect(studio).not.toContainText("no model is loaded");
  });
});

// Story 5.24 (DR-433): a keyless Account's card says Ready only once its
// server answered with a model. An address with no answer in the file is a
// refused connection.
test.describe("a keyless Account's server", () => {
  test.use({ answers: {} });

  const HEALTH = "**/api/v1/accounts/bench/health";
  const serving: Answers = { [LOCAL]: { status: 200, body: '{"data":[{"id":"model-a"}]}' } };
  const nav = (page: Page, name: string) =>
    page.getByRole("navigation", { name: "Main" }).getByRole("link", { name }).click();
  const checkAgain = (page: Page) => card(page, "bench").getByRole("button", { name: "Check again" });

  /** `bench`, keyless on this Mac, added whether or not its server runs. */
  async function addBench(page: Page) {
    const dialog = await describe(page, "bench", "OpenAI-compatible", "http://127.0.0.1:8080/v1");
    await dialog.getByRole("checkbox", { name: "This server needs no key" }).check();
    await dialog.getByRole("button", { name: "Continue" }).click();
    await typeId(dialog, "bench");
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(card(page, "bench")).toBeVisible();
  }

  /** Every text `bench`'s card has had since this was called. */
  async function watchBench(page: Page) {
    await page.evaluate(() => {
      const seen: string[] = [];
      Object.assign(window, { benchTexts: seen });
      new MutationObserver(() => {
        for (const item of document.querySelectorAll(".account-card")) {
          const text = item.textContent ?? "";
          if (text.includes("bench")) seen.push(text);
        }
      }).observe(document.body, { subtree: true, childList: true, characterData: true });
    });
    return () => page.evaluate(() => (window as unknown as { benchTexts: string[] }).benchTexts);
  }

  test("is asked once when the page opens, and never on a timer", async ({ page, served }) => {
    served.answer(serving);
    await openAccounts(page, served.origin, served.pairingCode);
    await addBench(page);
    await expect(card(page, "bench")).toContainText("Ready");
    await nav(page, "Settings");
    await expect(page.getByRole("list", { name: "History" })).toBeVisible();
    const before = requests(served.log(), LOCAL).length;

    await nav(page, "Models & Costs");
    await expect(card(page, "bench")).toContainText("Ready");
    expect(requests(served.log(), LOCAL)).toHaveLength(before + 1);
    await page.waitForTimeout(1500);
    expect(requests(served.log(), LOCAL), "nobody pressed anything").toHaveLength(before + 1);
  });

  test("that is stopped is never Ready, and Check again by keyboard alone picks it up", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addBench(page);
    await nav(page, "Settings");
    await expect(page.getByRole("list", { name: "History" })).toBeVisible();
    const texts = await watchBench(page);
    await nav(page, "Models & Costs");
    const bench = card(page, "bench");
    await expect(bench).toContainText("Not running");
    await expect(bench).toContainText(
      "The server at 127.0.0.1:8080 is not answering on this Mac. Start it, then Check again.",
    );
    const had = await texts();
    expect(had.length).toBeGreaterThan(0);
    expect(had.filter((text) => text.includes("Ready"))).toEqual([]);
    await expect(bench.getByRole("button", { name: "Remove" })).toBeVisible();

    // The answer is held, to see the card meanwhile.
    let asks = 0;
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    await page.route(HEALTH, async (route) => {
      asks += 1;
      await held;
      await route.continue();
    });
    served.answer(serving);
    const studio = requests(served.log(), LM_STUDIO).length;
    await tabTo(page, checkAgain(page));
    await page.keyboard.press("Enter");
    await expect(bench).toContainText("Checking…");
    await expect(bench).not.toContainText("Not running");
    await expect(checkAgain(page)).toBeFocused();
    await page.keyboard.press("Enter");
    release();
    await expect(bench).toContainText("Ready");
    await expect(bench).not.toContainText("is not answering");
    await expect(checkAgain(page)).toBeFocused();
    expect(asks, "a press while it is asked sends nothing").toBe(1);
    expect(requests(served.log(), LM_STUDIO), "that server only").toHaveLength(studio);
  });

  test("with no model says so, and what to do", async ({ page, served }) => {
    served.answer({ [LOCAL]: { status: 200, body: '{"data":[]}' } });
    await openAccounts(page, served.origin, served.pairingCode);
    await addBench(page);
    await expect(card(page, "bench")).toContainText("No model");
    await expect(card(page, "bench")).toContainText(
      "The server at 127.0.0.1:8080 is running, but it lists no model. Load one there, then Check again.",
    );
    await expect(card(page, "bench")).not.toContainText("Ready");
  });

  test("need not run for its Account to be removed", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addBench(page);
    await expect(card(page, "bench")).toContainText("Not running");
    await card(page, "bench").getByRole("button", { name: "Remove" }).click();
    const dialog = removeDialog(page, "bench");
    // A yes typed before the sentence is there is emptied when it comes.
    await expect(dialog).toContainText("Removing the Account 'bench'");
    await typeId(dialog, "bench");
    await dialog.getByRole("textbox", { name: "Type yes to remove it" }).fill("yes");
    await dialog.getByRole("button", { name: "Remove", exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(card(page, "bench")).toHaveCount(0);
  });

  test("that is slow to answer holds up no other card, and can be removed meanwhile", async ({ page, served }) => {
    served.answer({ ...accepted, ...serving });
    await openAccounts(page, served.origin, served.pairingCode);
    await addCloud(page);
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    await page.route(HEALTH, async (route) => {
      await held;
      await route.continue();
    });
    await addBench(page);
    await expect(card(page, "bench")).toContainText("Checking…");
    await expect(card(page, "cloud")).toContainText("Ready");
    await expect(card(page, "LM Studio")).toContainText("Not running");
    await expect(card(page, "bench")).toContainText("Checking…");
    await expect(card(page, "bench").getByRole("button", { name: "Remove" })).toBeEnabled();
    release();
    await expect(card(page, "bench")).toContainText("Ready");
  });

  test("its Not running card is axe clean in light and dark", async ({ page, served }) => {
    await openAccounts(page, served.origin, served.pairingCode);
    await addBench(page);
    await expect(card(page, "bench")).toContainText("Not running");
    await axeClean(page, "not running");
  });
});

/** Tab until `target` has focus: it is in the order, and nothing traps it. */
async function tabTo(page: Page, target: Locator) {
  for (let i = 0; i < 40; i += 1) {
    if (await target.evaluate((element) => element === document.activeElement)) return;
    await page.keyboard.press("Tab");
  }
  await expect(target).toBeFocused();
}

test("adding and removing need no mouse, and focus returns to where each was opened from", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);

  await tabTo(page, addButton(page));
  await page.keyboard.press("Enter");
  const add = addDialog(page);
  await expect(add).toBeVisible();
  await tabTo(page, add.getByRole("combobox", { name: "Provider" }));
  await page.keyboard.type("Anthropic");
  await tabTo(page, add.getByRole("textbox", { name: "Id" }));
  await page.keyboard.type("cloud");
  await tabTo(page, add.getByRole("button", { name: "Continue" }));
  await page.keyboard.press("Enter");
  await expect(keyField(add)).toBeVisible();
  await tabTo(page, keyField(add));
  await page.keyboard.type(CANARY);
  await tabTo(page, add.getByRole("textbox", { name: "Type cloud to confirm" }));
  await page.keyboard.type("cloud");
  await tabTo(page, add.getByRole("button", { name: "Add", exact: true }));
  await page.keyboard.press("Enter");
  await expect(add).toBeHidden();
  await expect(addButton(page)).toBeFocused();

  const open = card(page, "cloud").getByRole("button", { name: "Remove" });
  await tabTo(page, open);
  await page.keyboard.press("Enter");
  const remove = removeDialog(page, "cloud");
  await expect(remove).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(remove).toBeHidden();
  await expect(open).toBeFocused();

  // The removal's sentence comes late (DR-442), whatever the machine's speed.
  await page.route(
    "**/api/v1/accounts/remove",
    async (route) => {
      await new Promise((later) => setTimeout(later, 1000));
      await route.continue();
    },
    { times: 1 },
  );
  await page.keyboard.press("Enter");
  // A yes typed before the sentence is there is emptied when it comes.
  await expect(remove).toContainText("The key will be deleted from this Mac's Keychain");
  await tabTo(page, remove.getByRole("textbox", { name: "Type cloud to confirm" }));
  await page.keyboard.type("cloud");
  await tabTo(page, remove.getByRole("textbox", { name: "Type yes to remove it" }));
  await page.keyboard.type("yes");
  await tabTo(page, remove.getByRole("button", { name: "Remove", exact: true }));
  await page.keyboard.press("Enter");
  await expect(remove).toBeHidden();
  await expect(card(page, "cloud")).toHaveCount(0);
  // The card it was opened from is gone: focus is on the page, not lost.
  await expect(addButton(page)).toBeFocused();
});

// One part of the page for each test, on a page of its own: axe over the page
// and both dialogs in one page crashed Firefox in CI.
test("the page is axe clean in light and dark", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  await axeClean(page, "accounts");
});

test("the Add dialog is axe clean in light and dark", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  const dialog = await describe(page, "other", "Anthropic");
  await dialog.getByRole("button", { name: "Continue" }).click();
  await expect(keyField(dialog)).toBeVisible();
  await axeClean(page, "add", "dialog");
});

test("the Remove dialog is axe clean in light and dark", async ({ page, served }) => {
  await openAccounts(page, served.origin, served.pairingCode);
  await addCloud(page);
  await card(page, "cloud").getByRole("button", { name: "Remove" }).click();
  await expect(removeDialog(page, "cloud")).toContainText("The key will be deleted from this Mac's Keychain");
  await axeClean(page, "remove", "dialog");
});
