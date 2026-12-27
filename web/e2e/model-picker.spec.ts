// Story 5.4 (EXPERIENCE "Account › Model picker", "Test this model";
// key-seat-sheet.html §3): the seat sheet's Brain section, end to end on the
// test server `agentic-e2e`: no provider is called, the Keychain is in
// memory and no key is real. Written first.
//
// The names these tests pin (the plan and the mockup leave them open):
// - the sheet's region "Brain", its buttons "Model: <label>" and
//   "Fallback: <label or None>", "Remove fallback", "Test this model" and,
//   after a pick of an Account nobody reviewed, "Review where its calls
//   go…"; a pick's toast reads "Changed Model.";
// - the picker is the dialog "Choose a model" with the combobox "Filter
//   models" (focused when it opens), a group per Account, an option per
//   model (its name begins with the model's id) and "Add Account…";
// - a chip's words are followed by ○ (known) or ✓ (tested); the seat's own
//   row reads "✓ current" and is the selected option.
import type { Locator, Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { type Answer, type Answers, expect, test } from "./server";

const MOD = process.platform === "darwin" ? "Meta" : "Control";
const SEAT_FILE = "seats/scout.md";
/** The company default in `model-seats`: loaded, and said to read images. */
const LOADED = "google/gemma-4-e4b";
/** In the same recorded list, not loaded. */
const RESTING = "qwen/qwen3.5-9b";
const HAIKU = "claude-haiku-5-5";
/** Shaped like a key, and nobody's. */
const CANARY = "sk-ant-canary-e2e-5454545454-WXYZ";

const LIST = "GET http://127.0.0.1:1234/api/v1/models";
const CHAT = "POST http://127.0.0.1:1234/v1/chat/completions";

const listed: Answer = {
  status: 200,
  body: readFileSync(join(import.meta.dirname, "../../fixtures/http/lmstudio/models_loaded.json"), "utf8"),
};

// ------------------------------------------------- LM Studio's streamed chat

function stream(...choices: Array<{ delta: object; finish_reason: string | null }>): Answer {
  const events = choices.map((choice) =>
    JSON.stringify({
      id: "chatcmpl-e2e",
      object: "chat.completion.chunk",
      created: 1795000000,
      model: LOADED,
      choices: [{ index: 0, ...choice }],
    }),
  );
  return {
    status: 200,
    type: "text/event-stream",
    body: [...events, "[DONE]"].map((event) => `data: ${event}\n\n`).join(""),
  };
}

const says = (content: string) =>
  stream({ delta: { role: "assistant", content }, finish_reason: null }, { delta: {}, finish_reason: "stop" });

const toolCall = stream(
  {
    delta: {
      role: "assistant",
      content: null,
      tool_calls: [
        {
          index: 0,
          id: "call_e2e_1",
          type: "function",
          function: { name: "report_total", arguments: '{"total":5}' },
        },
      ],
    },
    finish_reason: null,
  },
  { delta: {}, finish_reason: "tool_calls" },
);

/** The probe's three calls, told apart by their bodies: image, tool, schema. */
const chat = (tool: Answer, image: Answer) => [
  { has: "image_url", ...image },
  { has: "report_total", ...tool },
  says('{"colour":"blue","count":3}'),
];

const passing: Answers = { [LIST]: listed, [CHAT]: chat(toolCall, says("LANTERN")) };

test.use({ project: "model-seats", answers: passing });

// ----------------------------------------------------------------- helpers

async function openOrg(page: Page, served: { origin: string; pairingCode: string }) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  // Either page may open first: Scout uses a capability nobody approved
  // yet, so `model-seats` opens held.
  const held = page.getByRole("heading", { level: 1, name: "This project is held" });
  const tree = page.getByRole("tree", { name: "Org chart" });
  await expect(held.or(tree)).toBeVisible();
  if (await held.isVisible()) {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  }
  await expect(tree).toBeVisible();
  return tree;
}

async function openSheet(page: Page, served: { origin: string; pairingCode: string }) {
  const tree = await openOrg(page, served);
  await page.getByTestId("toggle-desk").click();
  await tree.getByRole("treeitem", { name: /^Scout,/ }).focus();
  await page.keyboard.press("Enter");
  const sheet = page.getByRole("dialog", { name: "Scout seat sheet" });
  await expect(sheet).toBeVisible();
  return sheet;
}

const text = (project: string) => readFileSync(join(project, SEAT_FILE), "utf8");
const brain = (sheet: Locator) => sheet.getByRole("region", { name: "Brain" });
const modelButton = (sheet: Locator) => brain(sheet).getByRole("button", { name: /^Model: / });
const fallbackButton = (sheet: Locator) => brain(sheet).getByRole("button", { name: /^Fallback: / });
const picker = (page: Page) => page.getByRole("dialog", { name: "Choose a model" });
const filter = (page: Page) => picker(page).getByRole("combobox", { name: "Filter models" });
const option = (page: Page, model: string) => picker(page).getByRole("option", { name: model });
const chats = (log: string[]) => log.filter((line) => line === `request ${CHAT}`).length;

async function openPicker(page: Page, button: Locator) {
  await expect(button).toBeEnabled();
  await button.click();
  await expect(picker(page)).toBeVisible();
  await expect(filter(page)).toBeFocused();
}

async function runTest(sheet: Locator) {
  const button = brain(sheet).getByRole("button", { name: "Test this model" });
  await expect(button).toBeEnabled();
  await button.click();
}

/** Adds the Anthropic Account `cloud` from the open picker, its key unchecked. */
async function addCloud(page: Page) {
  await picker(page).getByRole("button", { name: "Add Account…" }).click();
  const dialog = page.getByRole("dialog", { name: "Add an Account" });
  await expect(dialog.getByRole("combobox", { name: "Provider" }), "no provider is chosen").toHaveValue("");
  await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "Anthropic" });
  await dialog.getByRole("textbox", { name: "Id" }).fill("cloud");
  await dialog.getByRole("button", { name: "Continue" }).click();
  await dialog.getByRole("checkbox", { name: "Check the key with the provider" }).uncheck();
  await dialog.getByLabel("Key", { exact: true }).fill(CANARY);
  await dialog.getByRole("textbox", { name: "Type cloud to confirm" }).fill("cloud");
  const add = dialog.getByRole("button", { name: "Add", exact: true });
  await expect(add).toBeEnabled();
  await add.click();
  await expect(dialog).toBeHidden();
}

// ------------------------------------------------------------------- tests

test("a seat with no model shows the company default, and the picker its models with their facts", async ({
  page,
  served,
}) => {
  const original = text(served.project);
  const sheet = await openSheet(page, served);
  await expect(modelButton(sheet)).toContainText(LOADED);
  await expect(brain(sheet)).toContainText("company default");

  await openPicker(page, modelButton(sheet));
  const studio = picker(page).getByRole("group", { name: /LM Studio/ });
  await expect(studio).toContainText("On this Mac");
  await expect(picker(page).getByRole("group").first()).toContainText("LM Studio");
  const loaded = option(page, LOADED);
  await expect(loaded).toContainText("✓ current");
  await expect(loaded).toHaveAttribute("aria-selected", "true");
  await expect(loaded).toContainText("Context 32,768 (loaded)");
  await expect(loaded).toContainText("Free (local)");
  await expect(loaded).toContainText(/Reads images\s*○/);
  await expect(option(page, RESTING)).toContainText("Files: text only");
  // Ollama does not answer here: its group stays, with no rows.
  const ollama = picker(page).getByRole("group", { name: /Ollama/ });
  await expect(ollama).toBeVisible();
  await expect(ollama.getByRole("option")).toHaveCount(0);
  expect(text(served.project), "opening writes nothing").toBe(original);
});

test("a model that may struggle with tool calls is picked all the same, and Undo puts the old bytes back", async ({
  page,
  served,
}) => {
  const original = text(served.project);
  const sheet = await openSheet(page, served);
  await openPicker(page, modelButton(sheet));
  await expect(option(page, RESTING)).toContainText("May struggle with tool calls");
  await expect(option(page, RESTING)).not.toHaveAttribute("aria-disabled", "true");
  await option(page, RESTING).click();

  await expect(picker(page)).toBeHidden();
  await expect(modelButton(sheet)).toContainText(RESTING);
  await expect(brain(sheet)).toContainText("May struggle with tool calls");
  expect(text(served.project)).toContain(`model:\n  account: local-lmstudio\n  model: ${RESTING}\n`);
  await expect(page.getByRole("status").filter({ hasText: "Changed Model." })).toBeVisible();
  await page.getByRole("status").getByRole("button", { name: "Undo" }).click();
  await expect.poll(() => text(served.project)).toBe(original);
  await expect(modelButton(sheet)).toContainText(LOADED);
});

test("the keyboard alone opens, filters and picks, and Escape closes the picker, not the sheet", async ({
  page,
  served,
}) => {
  const sheet = await openSheet(page, served);
  await expect(modelButton(sheet)).toBeEnabled();
  await modelButton(sheet).focus();
  await page.keyboard.press("Enter");
  await expect(filter(page)).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(picker(page)).toBeHidden();
  await expect(sheet).toBeVisible();
  await expect(modelButton(sheet)).toBeFocused();

  await page.keyboard.press("Enter");
  await expect(filter(page)).toBeFocused();
  await page.keyboard.type("qwen3.5");
  await expect(picker(page).getByRole("option")).toHaveCount(1);
  await expect(option(page, RESTING)).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(picker(page)).toBeHidden();
  await expect.poll(() => text(served.project)).toContain(RESTING);
  await expect(modelButton(sheet)).toBeFocused();
});

test("the open picker has no axe violation in light and dark", async ({ page, served }) => {
  const sheet = await openSheet(page, served);
  await openPicker(page, modelButton(sheet));
  await expect(option(page, LOADED)).toBeVisible();
  for (const scheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    const axe = await axeFor(page);
    const seen = await axe.withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    expect(
      seen.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`),
      scheme,
    ).toEqual([]);
  }
});

test("a passing test turns the chips to tested, for that model only", async ({ page, served }) => {
  const sheet = await openSheet(page, served);
  await expect(brain(sheet)).toContainText(/Reads images\s*○/);
  await expect(brain(sheet)).toContainText("Free (local)");
  await runTest(sheet);
  await expect(brain(sheet)).toContainText("Tool call passed");
  await expect(brain(sheet)).toContainText("Schema output passed");
  await expect(brain(sheet)).toContainText("Reads images passed");
  for (const chip of [/Tools\s*✓/, /Structured output\s*✓/, /Reads images\s*✓/]) {
    await expect(brain(sheet)).toContainText(chip);
  }
  expect(chats(served.log())).toBe(3);

  await openPicker(page, modelButton(sheet));
  await expect(option(page, LOADED)).toContainText(/Tools\s*✓/);
  await expect(option(page, LOADED)).not.toContainText("May struggle with tool calls");
  await expect(option(page, RESTING)).not.toContainText(/Tools\s*✓/);
});

test.describe("a model that answers in prose", () => {
  test.use({ answers: { [LIST]: listed, [CHAT]: chat(says("The total is five."), says("LANTERN")) } });

  test("fails in words and keeps its chips known", async ({ page, served }) => {
    const sheet = await openSheet(page, served);
    await runTest(sheet);
    await expect(brain(sheet)).toContainText("Tool call failed: the model answered in prose.");
    await expect(brain(sheet)).not.toContainText(/Tools\s*✓/);
    await expect(brain(sheet)).not.toContainText("The total is five.");
    await expect(modelButton(sheet), "it never blocks a pick").toBeEnabled();
  });
});

test.describe("a model that cannot read the image", () => {
  test.use({ answers: { [LIST]: listed, [CHAT]: chat(toolCall, says("A kettle.")) } });

  test("keeps Reads images known", async ({ page, served }) => {
    const sheet = await openSheet(page, served);
    await runTest(sheet);
    await expect(brain(sheet)).toContainText("Reads images failed");
    await expect(brain(sheet)).toContainText(/Reads images\s*○/);
    await expect(brain(sheet)).not.toContainText(/Reads images\s*✓/);
  });
});

test("an added Account is listed at once, and its model is used only after the confirmation", async ({
  page,
  served,
}) => {
  const original = text(served.project);
  const sheet = await openSheet(page, served);
  await openPicker(page, modelButton(sheet));
  await addCloud(page);
  await expect(sheet).toBeVisible();
  if (!(await picker(page).isVisible())) await openPicker(page, modelButton(sheet));
  await expect(option(page, HAIKU)).toContainText("No price known");
  await expect(option(page, HAIKU)).toContainText("models/prices.yaml");

  // Keep current access changes nothing.
  await option(page, HAIKU).click();
  const review = page.getByRole("dialog", { name: "Review 1 change" });
  await expect(review).toContainText("Lets seat scout call the Account cloud.");
  await review.getByRole("button", { name: "Keep current access" }).click();
  await expect(review).toBeHidden();
  expect(text(served.project)).toBe(original);
  await expect(modelButton(sheet)).toContainText(LOADED);

  if (!(await picker(page).isVisible())) await openPicker(page, modelButton(sheet));
  await option(page, HAIKU).click();
  await expect(review).toBeVisible();
  expect(text(served.project), "nothing is written before the yes").toBe(original);
  await review.getByRole("button", { name: "Yes, allow this access" }).click();
  await expect(review).toBeHidden();
  await expect(modelButton(sheet)).toContainText(HAIKU);
  expect(text(served.project)).toContain(`model:\n  account: cloud\n  model: ${HAIKU}\n`);

  // Nobody reviewed where `cloud` sends its calls: Reload's own dialog does.
  await brain(sheet).getByRole("button", { name: "Review where its calls go…" }).click();
  await expect(page.getByRole("dialog", { name: /^Review \d+ changes?$/ })).toBeVisible();
});

test("an instruction edit and a pick one after the other are both saved", async ({ page, served }) => {
  const sheet = await openSheet(page, served);
  await sheet.getByRole("textbox", { name: "Instructions" }).fill("Find the new items.");
  await openPicker(page, modelButton(sheet));
  await option(page, RESTING).click();
  await expect(modelButton(sheet)).toContainText(RESTING);
  await sheet.getByRole("textbox", { name: "Instructions" }).fill("Find the new items and sort them.");
  await sheet.getByRole("heading", { name: "Scout" }).click();
  await expect.poll(() => text(served.project)).toContain("Find the new items and sort them.");
  expect(text(served.project)).toContain(RESTING);
  await expect(sheet.getByRole("alert")).toHaveCount(0);
  await expect(page.getByRole("region", { name: "Config changed on disk" })).toHaveCount(0);
  await page.keyboard.press(`${MOD}+z`);
  await expect.poll(() => text(served.project)).toContain("Find the new items.\n");
});

test("a fallback is picked, and removed again", async ({ page, served }) => {
  const sheet = await openSheet(page, served);
  await openPicker(page, fallbackButton(sheet));
  await option(page, RESTING).click();
  await expect(fallbackButton(sheet)).toContainText(RESTING);
  expect(text(served.project)).toContain(`fallback:\n  - account: local-lmstudio\n    model: ${RESTING}\n`);
  await brain(sheet).getByRole("button", { name: "Remove fallback" }).click();
  await expect.poll(() => text(served.project)).not.toContain(RESTING);
  await expect(fallbackButton(sheet)).toHaveAccessibleName("Fallback: None");
});

test.describe("a server with models of its own names", () => {
  test("a typed model is offered in an OpenAI-compatible Account's group", async ({ page, served }) => {
    const sheet = await openSheet(page, served);
    await openPicker(page, modelButton(sheet));
    await picker(page).getByRole("button", { name: "Add Account…" }).click();
    const dialog = page.getByRole("dialog", { name: "Add an Account" });
    await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "OpenAI-compatible" });
    await dialog.getByRole("textbox", { name: "Id" }).fill("zed");
    await dialog.getByRole("textbox", { name: "Server URL" }).fill("http://127.0.0.1:8080/v1");
    await dialog.getByRole("checkbox", { name: /no key/i }).check();
    await dialog.getByRole("button", { name: "Continue" }).click();
    await dialog.getByRole("textbox", { name: "Type zed to confirm" }).fill("zed");
    await dialog.getByRole("button", { name: "Add", exact: true }).click();
    await expect(dialog).toBeHidden();
    if (!(await picker(page).isVisible())) await openPicker(page, modelButton(sheet));
    await filter(page).fill("my-own-model");
    const group = picker(page).getByRole("group", { name: /zed/ });
    await expect(group.getByRole("option", { name: 'Use "my-own-model"' })).toBeVisible();
    await expect(picker(page).getByRole("option")).toHaveCount(1);
  });
});

test.describe("a human seat", () => {
  test.use({ project: "thirty-seats" });

  test("has no Brain section", async ({ page, served }) => {
    const boss = (await openOrg(page, served)).getByRole("treeitem", { name: /^Boss,/ });
    await expect(boss).toBeVisible();
    await boss.focus();
    const read = page.waitForResponse((r) => r.url().endsWith("/api/v1/seats/boss/models"));
    await page.keyboard.press("Enter");
    const sheet = page.getByRole("dialog", { name: "Boss seat sheet" });
    await expect(sheet).toBeVisible();
    expect(await (await read).json()).toMatchObject({ human: true, groups: [] });
    await expect(sheet.getByRole("textbox", { name: "Instructions" })).toBeVisible();
    await expect(sheet.getByRole("region", { name: "Brain" })).toHaveCount(0);
  });
});
