// Story 5.16 (EXPERIENCE "Wizard step" and the wizard's states;
// key-first-run.html): the first-run wizard's steps 1 and 2, end to end on the
// test server `agentic-e2e` (./server.ts) over an empty folder: its Keychain
// is in memory, its answers come from a file, and what it takes for this
// Mac's locale and timezone is the test's. The company is named with what
// this Mac says filled in; a local model is enough to go on, and with none
// the page leads to one, with never a word about a terminal. Written first.
import type { BrowserContext, Locator, Page } from "@playwright/test";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { type Answers, expect, type Served, test } from "./server";

/** Shaped like a key, and nobody's. */
const CANARY = "sk-ant-canary-e2e-7b7b7b7b7b7b-WXYZ";

const ANTHROPIC = "GET https://api.anthropic.com/v1/models";
const LM_STUDIO = "GET http://127.0.0.1:1234/api/v1/models";
const OLLAMA_TAGS = "GET http://127.0.0.1:11434/api/tags";
const OLLAMA_PS = "GET http://127.0.0.1:11434/api/ps";
const LOCAL = "GET http://127.0.0.1:8080/v1/models";

const NO_SERVER = "No model server found on this Mac.";
const ONE_CHOICE = "Get a free local model app, or add a key.";
const NO_MODEL = "LM Studio is running, but no model is loaded. Load one in LM Studio, then Check again.";

const recorded = (path: string) => ({
  status: 200,
  body: readFileSync(join(import.meta.dirname, "../../fixtures/http", path), "utf8"),
});
const loaded: Answers = { [LM_STUDIO]: recorded("lmstudio/models_loaded.json") };
const noneLoaded: Answers = { [LM_STUDIO]: recorded("lmstudio/models_none_loaded.json") };
const ollama: Answers = {
  [OLLAMA_TAGS]: recorded("ollama/tags.json"),
  [OLLAMA_PS]: recorded("ollama/ps_loaded.json"),
};
const ollamaEmpty: Answers = {
  [OLLAMA_TAGS]: recorded("ollama/tags_empty.json"),
  [OLLAMA_PS]: recorded("ollama/ps_empty.json"),
};

test.use({ project: "empty", answers: loaded, macLocale: "de_DE", macTimezone: "Europe/Berlin" });

const step = (page: Page, n: number) => page.getByText(`Step ${n} of 4`);
const next = (page: Page) => page.getByRole("button", { name: "Continue" });
/** Step 2, once the company is made: the whole project on disk, slow on a busy Mac. */
const created = (page: Page) => expect(step(page, 2)).toBeVisible({ timeout: 20_000 });
const orgView = (page: Page) => page.locator("[data-slot='company-name']");
const addDialog = (page: Page) => page.getByRole("dialog", { name: "Add an Account" });
const keyField = (dialog: Locator) => dialog.getByLabel("Key", { exact: true });
const field = (page: Page, label: string) => page.getByLabel(label, { exact: true });

/** Signs in with the pairing code; the session's CSRF value, for `reload`. */
async function signIn(page: Page, served: Served): Promise<string> {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  const paired = page.waitForResponse("**/api/v1/pair");
  await page.getByRole("button", { name: "Sign in" }).click();
  return ((await (await paired).json()) as { csrf: string }).csrf;
}

/**
 * Loads the page again and signs in again. The session cookie stays; only the
 * exchange of a fresh sign-in link, which goes to the owner's own browser, is
 * answered here.
 */
async function reload(page: Page, served: Served, csrf: string) {
  await page.route("**/api/v1/session", (route) => route.fulfill({ json: { csrf } }));
  await page.goto("about:blank");
  await page.goto(`${served.origin}/#code=${"0".repeat(64)}`);
}

/** Chooses `value` in a list, or types it. */
async function set(control: Locator, value: string) {
  if ((await control.evaluate((el) => el.tagName)) === "SELECT") await control.selectOption(value);
  else await control.fill(value);
}

/** Step 1 done with what this Mac filled in; step 2 is on screen. */
async function toModels(page: Page, served: Served): Promise<string> {
  const csrf = await signIn(page, served);
  await expect(step(page, 1)).toBeVisible();
  await field(page, "Company name").fill("Example Co");
  await next(page).click();
  await created(page);
  return csrf;
}

/** Not shown or promised before it is built (epic 12; owner, 2026-12-26, PR 294). */
const NOT_BUILT = [
  "web search",
  "local search",
  "searxng",
  "browse",
  "crawl",
  "folder access",
  "built in",
  "everything else",
];

/** Nothing on the page names a terminal, a command, the program or {@link NOT_BUILT}. */
async function plainWords(page: Page) {
  const text = (await page.locator("body").innerText()).toLowerCase();
  for (const word of ["terminal", "command", "agentic ", ...NOT_BUILT]) {
    expect(text, `the page says "${word}"`).not.toContain(word);
  }
}

/**
 * Has a model loaded, then presses the button called `name`. The page also
 * looks by itself, when step 2 opens and every few seconds after, and a look
 * that finds the model first takes the button away. Each of those looks starts
 * only after the one before is answered, so once one is held here none is
 * under way; it is let go after the press.
 */
async function pressOnceLoaded(page: Page, served: Served, name: string) {
  const button = page.getByRole("button", { name });
  await expect(button).toBeVisible();
  let letGo = () => {};
  const pressed = new Promise<void>((done) => {
    letGo = done;
  });
  let looked = () => {};
  const held = new Promise<void>((done) => {
    looked = done;
  });
  await page.route("**/api/v1/accounts", async (route) => {
    looked();
    await pressed;
    await route.continue();
  });
  await held;
  served.answer(loaded);
  await button.click();
  letGo();
}

async function axeClean(page: Page, what: string) {
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme, reducedMotion: "reduce" });
    const axe = (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]);
    const seen = await axe.analyze();
    expect(
      seen.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`),
      `${what} ${scheme}`,
    ).toEqual([]);
  }
}

/** Presses Tab until `target` has the focus. */
async function tabTo(page: Page, target: Locator) {
  for (let i = 0; i < 40; i += 1) {
    if (await target.evaluate((el) => el === document.activeElement)) return;
    await page.keyboard.press("Tab");
  }
  throw new Error(`Tab never reached ${target}`);
}

const company = (served: Served) => join(served.project, "company.yaml");
const keychainSets = (served: Served) => served.log().filter((line) => line.startsWith("keychain set "));

// --------------------------------------------------------------- both steps

test("the company and a local model, with the mouse: the empty Org view opens signed in", async ({ page, served }) => {
  await signIn(page, served);
  await expect(step(page, 1)).toBeVisible();
  await expect(page.getByRole("heading", { name: "Name your company" })).toBeVisible();
  await expect(page.locator("body")).toContainText("company.yaml");
  expect(existsSync(company(served)), "nothing is written before Continue").toBe(false);
  await field(page, "Company name").fill("Example Co");
  await next(page).click();

  await created(page);
  expect(readdirSync(served.project).sort()).toEqual([".agentic-open", "company.yaml"]);
  const written = readFileSync(company(served), "utf8");
  for (const said of ["Example Co", "Europe/Berlin", "EUR"]) expect(written).toContain(said);
  await expect(next(page)).toBeEnabled();
  await next(page).click();
  await expect(orgView(page)).toHaveText("Example Co");
  await expect(step(page, 2)).toHaveCount(0);
  expect(keychainSets(served), "no key was needed").toEqual([]);
});

test("the same with the keyboard alone", async ({ page, served }) => {
  await page.goto(served.origin + "/");
  await tabTo(page, page.getByLabel("Pairing code"));
  await page.keyboard.type(served.pairingCode);
  await page.keyboard.press("Enter");
  await expect(step(page, 1)).toBeVisible();
  await tabTo(page, field(page, "Company name"));
  await page.keyboard.type("Example Co");
  // Return advances; Escape does nothing.
  await page.keyboard.press("Escape");
  await expect(field(page, "Company name")).toHaveValue("Example Co");
  await page.keyboard.press("Enter");
  await created(page);
  await expect(next(page)).toBeEnabled();
  await tabTo(page, next(page));
  await page.keyboard.press("Enter");
  await expect(orgView(page)).toHaveText("Example Co");
});

test("a reload at either step shows the same step, and after both the Org view", async ({ page, served }) => {
  const csrf = await signIn(page, served);
  await expect(step(page, 1)).toBeVisible();
  await reload(page, served, csrf);
  await expect(step(page, 1)).toBeVisible();
  await field(page, "Company name").fill("Example Co");
  await next(page).click();
  await created(page);
  await reload(page, served, csrf);
  await expect(step(page, 2)).toBeVisible();
  await next(page).click();
  await expect(orgView(page)).toHaveText("Example Co");
  await reload(page, served, csrf);
  await expect(orgView(page)).toHaveText("Example Co");
  await expect(page.getByText(/Step \d of 4/)).toHaveCount(0);
});

test("both steps have nothing for axe to say, in light and dark", async ({ page, served }) => {
  await signIn(page, served);
  await expect(step(page, 1)).toBeVisible();
  await axeClean(page, "step 1");
  await field(page, "Company name").fill("Example Co");
  await next(page).click();
  await created(page);
  await expect(next(page)).toBeEnabled();
  await axeClean(page, "step 2, a model found");
  await page.getByRole("button", { name: /Add a key later/ }).click();
  await axeClean(page, "step 2, the key row open");
});

// --------------------------------------------------------------- step 1

test("a Mac set to Germany fills in Europe/Berlin and EUR", async ({ page, served }) => {
  await signIn(page, served);
  await expect(field(page, "Timezone")).toHaveValue("Europe/Berlin");
  await expect(field(page, "Currency")).toHaveValue("EUR");
});

test.describe("a Mac set to the United States", () => {
  test.use({ macLocale: "en_US", macTimezone: "America/New_York" });

  test("fills in America/New_York and USD, and both can be changed", async ({ page, served }) => {
    await signIn(page, served);
    await expect(field(page, "Timezone")).toHaveValue("America/New_York");
    await expect(field(page, "Currency")).toHaveValue("USD");
    await field(page, "Company name").fill("Example Co");
    await set(field(page, "Timezone"), "Asia/Kolkata");
    await set(field(page, "Currency"), "INR");
    await next(page).click();
    await created(page);
    const written = readFileSync(company(served), "utf8");
    expect(written).toContain("Asia/Kolkata");
    expect(written).toContain("INR");
  });
});

test.describe("a Mac whose region is unknown", () => {
  test.use({ macLocale: "en_ZZ", macTimezone: "Europe/Berlin" });

  test("leaves the currency for the owner to choose, and makes nothing without it", async ({ page, served }) => {
    await signIn(page, served);
    await expect(field(page, "Timezone")).toHaveValue("Europe/Berlin");
    await expect(field(page, "Currency")).toHaveValue("");
    await field(page, "Company name").fill("Example Co");
    await field(page, "Company name").press("Enter");
    await expect(step(page, 1)).toBeVisible();
    expect(existsSync(company(served))).toBe(false);
    await set(field(page, "Currency"), "EUR");
    await next(page).click();
    await created(page);
  });
});

test("a refused create says why in the wizard, and what was typed stays", async ({ page, served }) => {
  await signIn(page, served);
  const words = "This folder has a company.yaml already. Nothing was changed.";
  await page.route("**/api/v1/wizard/company", (route) =>
    route.fulfill({ status: 409, json: { code: "company-exists", message: words } }),
  );
  await field(page, "Company name").fill("Example Co");
  await next(page).click();
  await expect(page.getByRole("alert")).toContainText(words);
  await expect(step(page, 1)).toBeVisible();
  await expect(field(page, "Company name")).toHaveValue("Example Co");
  await axeClean(page, "step 1, refused");
});

test.describe("a folder with seats and no company", () => {
  test.use({ project: "seats-only" });

  test("shows the refusal in words, with no step and nothing to press", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page.locator("body")).toContainText("company.yaml");
    await expect(page.getByText(/Step \d of 4/)).toHaveCount(0);
    await expect(next(page)).toHaveCount(0);
    await expect(orgView(page)).toHaveCount(0);
    await plainWords(page);
    await axeClean(page, "the refusal page");
    expect(readdirSync(served.project)).not.toContain("company.yaml");
  });
});

// --------------------------------------------------------------- step 2

test("LM Studio with a model is enough: its card, no list of what is not built and no key field", async ({ page, served }) => {
  await toModels(page, served);
  await expect(page.locator("body")).toContainText("LM Studio");
  await expect(page.locator("body")).toContainText("On this Mac");
  await expect(page.locator("body")).toContainText("gemma-4-e4b");
  await expect(next(page)).toBeEnabled();

  const later = page.getByRole("button", { name: /Add a key later/ });
  await expect(later).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator("input[type='password']")).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Add API key" })).toHaveCount(0);
  await plainWords(page);
  await later.click();
  await expect(later).toHaveAttribute("aria-expanded", "true");
  await expect(page.getByRole("button", { name: "Add API key" })).toBeVisible();
  await expect(page.getByRole("button", { name: "+ OpenAI-compatible URL" })).toBeVisible();
  await expect(page.locator("input[type='password']")).toHaveCount(0);
  await plainWords(page);
});

test.describe("Ollama with a model", () => {
  test.use({ answers: ollama });

  test("is enough as well", async ({ page, served }) => {
    await toModels(page, served);
    await expect(page.locator("body")).toContainText("qwen3.5:4b");
    await expect(next(page)).toBeEnabled();
    await plainWords(page);
  });
});

/** The page a button opens for the owner, answered here, never fetched. */
async function opened(context: BrowserContext, press: () => Promise<void>): Promise<string> {
  await context.route(/^https:\/\//, (route) => route.fulfill({ body: "<title>stand-in</title>", contentType: "text/html" }));
  const [popup] = await Promise.all([context.waitForEvent("page"), press()]);
  await popup.waitForURL(/^https:/);
  const at = popup.url();
  await popup.close();
  return new URL(at).hostname;
}

test.describe("no model server and no Account", () => {
  test.use({ answers: {} });

  const get = (page: Page, name: string) =>
    page.getByRole("link", { name }).or(page.getByRole("button", { name })).first();

  test("says the one choice and leads to a free app; Continue waits", async ({ page, context, served }) => {
    await toModels(page, served);
    await expect(page.locator("body")).toContainText(NO_SERVER);
    await expect(page.locator("body")).toContainText(ONE_CHOICE);
    await expect(next(page)).toBeDisabled();
    await expect(page.locator("body")).toContainText("lmstudio.ai");
    await expect(page.locator("body")).toContainText("ollama.com");
    await expect(page.getByRole("button", { name: "Detect again" })).toBeVisible();
    await expect(page.getByRole("button", { name: /Add a key later/ })).toBeVisible();
    await expect(page.locator("input[type='password']")).toHaveCount(0);
    await plainWords(page);
    await axeClean(page, "step 2, no server");

    expect(await opened(context, () => get(page, "Get LM Studio").click())).toMatch(/(^|\.)lmstudio\.ai$/);
    expect(await opened(context, () => get(page, "Get Ollama").click())).toMatch(/(^|\.)ollama\.com$/);
    // They open in the owner's browser; the server asks neither.
    expect(served.log().filter((line) => /lmstudio\.ai|ollama\.com/.test(line))).toEqual([]);
  });

  test("Detect again moves on by itself when a model is there", async ({ page, served }) => {
    await toModels(page, served);
    await expect(next(page)).toBeDisabled();
    await pressOnceLoaded(page, served, "Detect again");
    await expect(orgView(page)).toHaveText("Example Co");
  });

  test("Detect again moves on by itself when a model is loaded later", async ({ page, served }) => {
    await toModels(page, served);
    await page.getByRole("button", { name: "Detect again" }).click();
    await expect(page.locator("body")).toContainText(NO_SERVER);
    served.answer(noneLoaded);
    await expect(page.locator("body")).toContainText(NO_MODEL, { timeout: 20_000 });
    await expect(step(page, 2)).toBeVisible();
    served.answer(loaded);
    await expect(orgView(page)).toHaveText("Example Co", { timeout: 20_000 });
  });
});

test.describe("a server with no model", () => {
  test.use({ answers: noneLoaded });

  test("is said in the settled words, and Check again picks a model up", async ({ page, served }) => {
    await toModels(page, served);
    await expect(page.locator("body")).toContainText(NO_MODEL);
    await expect(page.locator("body")).not.toContainText(NO_SERVER);
    await expect(next(page)).toBeDisabled();
    await plainWords(page);
    await axeClean(page, "step 2, no model");
    await pressOnceLoaded(page, served, "Check again");
    // Whether it goes on by itself here is Detect again's alone to promise.
    await expect(next(page).and(page.locator(":enabled")).or(orgView(page))).toBeVisible();
    await expect(page.locator("body")).not.toContainText(NO_MODEL);
  });
});

test.describe("Ollama with no model", () => {
  test.use({ answers: ollamaEmpty });

  test("is said without a command to type", async ({ page, served }) => {
    await toModels(page, served);
    await expect(page.locator("body")).toContainText("Ollama is running, but no model");
    await expect(page.locator("body")).not.toContainText("ollama pull");
    await expect(page.getByRole("button", { name: "Check again" })).toBeVisible();
    await expect(next(page)).toBeDisabled();
    await plainWords(page);
  });
});

// --------------------------------------------------------------- a key, later

const COMPATIBLE_ROW = "+ OpenAI-compatible URL";

async function openAdd(page: Page, row: string): Promise<Locator> {
  await page.getByRole("button", { name: /Add a key later/ }).click();
  await page.getByRole("button", { name: row }).click();
  const dialog = addDialog(page);
  // Story 5.31: only the row that names a provider has it chosen (RULE-20).
  await expect(dialog.getByRole("combobox", { name: "Provider" }), `${row}: the provider`).toHaveValue(
    row === COMPATIBLE_ROW ? "openai-compatible" : "",
  );
  return dialog;
}

const typeId = (dialog: Locator, id: string) => dialog.getByRole("textbox", { name: `Type ${id} to confirm` }).fill(id);

test.describe("a refused key", () => {
  test.use({ answers: { [ANTHROPIC]: { status: 401, body: '{"error":{"message":"invalid x-api-key"}}' } } });

  test("says who refused it and stores nothing; Continue still waits", async ({ page, served }) => {
    await toModels(page, served);
    const dialog = await openAdd(page, "Add API key");
    await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "Anthropic" });
    await dialog.getByRole("textbox", { name: "Id" }).fill("cloud");
    await dialog.getByRole("button", { name: "Continue" }).click();
    await keyField(dialog).fill(CANARY);
    await typeId(dialog, "cloud");
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    await expect(dialog.getByRole("alert")).toContainText("That key was refused by Anthropic. Check it and try again.");
    await expect(keyField(dialog)).toHaveValue("");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    await expect(next(page)).toBeDisabled();
    expect(keychainSets(served)).toEqual([]);
    expect(served.log().join("\n")).not.toContain(CANARY);
  });
});

test.describe("an accepted key", () => {
  test.use({ answers: { [ANTHROPIC]: { status: 200, body: '{"data":[{"id":"example-large"}]}' } } });

  test("is a working Account: Continue opens the Org view with no local server", async ({ page, served }) => {
    await toModels(page, served);
    await expect(next(page)).toBeDisabled();
    const dialog = await openAdd(page, "Add API key");
    await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "Anthropic" });
    await dialog.getByRole("textbox", { name: "Id" }).fill("cloud");
    await dialog.getByRole("button", { name: "Continue" }).click();
    await keyField(dialog).fill(CANARY);
    await typeId(dialog, "cloud");
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(next(page)).toBeEnabled();
    await expect(page.getByText("You have a working model.")).toBeVisible();
    await plainWords(page);
    await expect(page.locator("body")).not.toContainText(CANARY);
    expect(keychainSets(served)).toEqual(["keychain set cloud"]);
    await next(page).click();
    await expect(orgView(page)).toHaveText("Example Co");
  });
});

test.describe("an OpenAI-compatible URL", () => {
  test.use({ answers: { [LOCAL]: { status: 200, body: '{"data":[{"id":"model-a"},{"id":"model-b"}]}' } } });

  test("shows its host before Add and its models after", async ({ page, served }) => {
    await toModels(page, served);
    const dialog = await openAdd(page, "+ OpenAI-compatible URL");
    const describe = async (id: string, url: string) => {
      await dialog.getByRole("textbox", { name: "Id" }).fill(id);
      await dialog.getByRole("textbox", { name: "Server URL" }).fill(url);
    };
    await describe("router", "https://openrouter.ai/api/v1");
    await dialog.getByRole("button", { name: "Continue" }).click();
    await expect(dialog).toContainText("Calls will go to openrouter.ai");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();

    await page.getByRole("button", { name: "+ OpenAI-compatible URL" }).click();
    await describe("bench", "http://127.0.0.1:8080/v1");
    await dialog.getByRole("checkbox", { name: "This server needs no key" }).check();
    await dialog.getByRole("button", { name: "Continue" }).click();
    await expect(dialog).toContainText("On this Mac · 127.0.0.1:8080");
    await typeId(dialog, "bench");
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    await expect(dialog).toBeHidden();
    await expect(page.locator("body")).toContainText("model-a");
    await expect(page.locator("body")).toContainText("model-b");
    await expect(next(page)).toBeEnabled();
    expect(keychainSets(served)).toEqual([]);
  });

  // Story 5.24: ready is what the server answers, not that it was added.
  test("whose server is stopped is not ready; Continue waits until it answers", async ({ page, served }) => {
    served.answer({});
    await toModels(page, served);
    const dialog = await openAdd(page, "+ OpenAI-compatible URL");
    await dialog.getByRole("textbox", { name: "Id" }).fill("bench");
    await dialog.getByRole("textbox", { name: "Server URL" }).fill("http://127.0.0.1:8080/v1");
    await dialog.getByRole("checkbox", { name: "This server needs no key" }).check();
    await dialog.getByRole("button", { name: "Continue" }).click();
    await typeId(dialog, "bench");
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    await expect(dialog).toBeHidden();
    const bench = page.getByRole("list", { name: "Your models" }).getByRole("listitem").filter({ hasText: "bench" });
    await expect(bench).toContainText("It is not answering. Start it, then Check again.");
    await expect(bench).not.toContainText("Ready");
    await expect(next(page)).toBeDisabled();
    await plainWords(page);
    served.answer({ [LOCAL]: { status: 200, body: '{"data":[{"id":"model-a"}]}' } });
    await expect(bench).toContainText("Ready", { timeout: 20_000 });
    await expect(next(page)).toBeEnabled();
  });
});

// Story 5.31 (DR-464, DR-471): the row opens the dialog with its provider
// chosen. A local model works here, so the step itself asks for nothing more.
test.describe("the OpenAI-compatible row", () => {
  const models = '{"data":[{"id":"model-a"},{"id":"model-b"}]}';
  test.use({ answers: { ...loaded, [LOCAL]: { status: 200, body: models } } });

  const address = (dialog: Locator) => dialog.getByRole("textbox", { name: "Server URL" });

  test("opens at the address and sends nothing; another provider can be chosen", async ({ page, served }) => {
    await toModels(page, served);
    await expect(next(page)).toBeEnabled();
    const sent: string[] = [];
    page.on("request", (request) => sent.push(`${request.method()} ${request.url()}`));
    const logged = served.log();
    const dialog = await openAdd(page, COMPATIBLE_ROW);
    await expect(address(dialog)).toBeFocused();
    await axeClean(page, "the dialog with OpenAI-compatible chosen");
    expect(sent, "opening the dialog sends nothing").toEqual([]);
    expect(served.log()).toEqual(logged);

    await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "Anthropic" });
    await expect(address(dialog)).toHaveCount(0);
    await dialog.getByRole("textbox", { name: "Id" }).fill("cloud");
    await dialog.getByRole("button", { name: "Continue" }).click();
    await expect(dialog).toContainText("Calls will go to api.anthropic.com");
  });

  test("a typed key is gone once the dialog closes, and when it opens again", async ({ page, served }) => {
    await toModels(page, served);
    const dialog = await openAdd(page, COMPATIBLE_ROW);
    const toKey = async () => {
      await address(dialog).fill("https://openrouter.ai/api/v1");
      await dialog.getByRole("textbox", { name: "Id" }).fill("router");
      await dialog.getByRole("button", { name: "Continue" }).click();
      await expect(dialog).toContainText("Calls will go to openrouter.ai");
    };
    await toKey();
    await keyField(dialog).fill(CANARY);
    // The field itself, still held here after it left the page.
    const field = await keyField(dialog).elementHandle();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    expect(await field?.evaluate((el) => (el as HTMLInputElement).value)).toBe("");

    await page.getByRole("button", { name: COMPATIBLE_ROW }).click();
    await expect(address(dialog)).toBeFocused();
    await expect(page.locator("input[type='password']")).toHaveCount(0);
    await toKey();
    await expect(keyField(dialog)).toHaveValue("");
    const values = await page.evaluate(() => [...document.querySelectorAll("input")].map((input) => input.value));
    expect(values.join()).not.toContain(CANARY);
    expect(served.log().join("\n")).not.toContain(CANARY);
    expect(keychainSets(served)).toEqual([]);
  });

  test("adds a server with the keyboard alone", async ({ page, served }) => {
    await toModels(page, served);
    await expect(next(page)).toBeEnabled();
    await tabTo(page, page.getByRole("button", { name: /Add a key later/ }));
    await page.keyboard.press("Enter");
    const row = page.getByRole("button", { name: COMPATIBLE_ROW });
    await tabTo(page, row);
    await page.keyboard.press("Enter");
    const dialog = addDialog(page);
    await expect(address(dialog)).toBeFocused();
    await page.keyboard.type("http://127.0.0.1:8080/v1");
    // Back over the optional name to the id.
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.press("Shift+Tab");
    await expect(dialog.getByRole("textbox", { name: "Id" })).toBeFocused();
    await page.keyboard.type("bench");
    await tabTo(page, dialog.getByRole("checkbox", { name: "This server needs no key" }));
    await page.keyboard.press("Space");
    await tabTo(page, dialog.getByRole("button", { name: "Continue" }));
    await page.keyboard.press("Enter");
    await expect(dialog).toContainText("On this Mac · 127.0.0.1:8080");
    await expect(dialog.getByRole("textbox", { name: "Type bench to confirm" })).toBeFocused();
    await axeClean(page, "the dialog's second step");
    await page.keyboard.type("bench");
    await expect(dialog.getByRole("button", { name: "Add", exact: true })).toBeEnabled();
    await page.keyboard.press("Enter");
    await expect(dialog).toBeHidden();
    await expect(row).toBeFocused();
    await expect(page.locator("body")).toContainText("model-b");
  });
});
