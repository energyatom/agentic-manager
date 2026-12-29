// Story 5.6: what the cost-meter and the Stop everything tests share: the
// `meter-seats` project (./server.ts) with its cloud Account added through the
// app, the answers its calls get, and its runs and schedules.
import type { APIRequestContext, Page } from "@playwright/test";
import { existsSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { type Answer, type Answers, expect, type Served } from "./server";

/** Shaped like a key, and nobody's. */
const CANARY = "sk-ant-canary-e2e-565656565656-MNOP";
const HOST = "https://api.anthropic.com";

/** Anthropic's streamed answer that reports `tokens` written. */
function cloudSays(tokens: number, waitMs: number): Answer {
  const events: Array<[string, object]> = [
    ["message_start", { message: { id: "msg_e2e", type: "message", role: "assistant", model: "example-large", content: [], stop_reason: null, usage: { input_tokens: 10, output_tokens: 1 } } }],
    ["content_block_start", { index: 0, content_block: { type: "text", text: "" } }],
    ["content_block_delta", { index: 0, delta: { type: "text_delta", text: "One line." } }],
    ["content_block_stop", { index: 0 }],
    ["message_delta", { delta: { stop_reason: "end_turn", stop_sequence: null }, usage: { output_tokens: tokens } }],
    ["message_stop", {}],
  ];
  return {
    status: 200,
    type: "text/event-stream",
    wait_ms: waitMs,
    body: events.map(([type, data]) => `event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`).join(""),
  };
}

/** The server on this Mac's streamed answer. */
function localSays(waitMs: number): Answer {
  const chunk = (choice: object, usage?: object) =>
    JSON.stringify({ id: "chatcmpl-e2e", object: "chat.completion.chunk", created: 1795000000, model: "example-small", choices: [{ index: 0, ...choice }], usage });
  const events = [
    chunk({ delta: { role: "assistant", content: "One line." }, finish_reason: null }),
    chunk({ delta: {}, finish_reason: "stop" }, { prompt_tokens: 12, completion_tokens: 3, total_tokens: 15 }),
    "[DONE]",
  ];
  return { status: 200, type: "text/event-stream", wait_ms: waitMs, body: events.map((e) => `data: ${e}\n\n`).join("") };
}

/** LM Studio's list: the one model Clerk uses, loaded. */
const MODELS_HERE = JSON.stringify({
  models: [
    {
      type: "llm",
      publisher: "example",
      key: "example-small",
      display_name: "Example Small",
      architecture: "example",
      quantization: { name: "4bit", bits_per_weight: 4 },
      size_bytes: 1_000_000_000,
      params_string: "4B",
      loaded_instances: [{ id: "example-small", config: { context_length: 32768 } }],
      max_context_length: 32768,
      format: "gguf",
      capabilities: { vision: false, trained_for_tool_use: true },
      description: null,
    },
  ],
});

/** Each call's `max_tokens` picks its answer: `ticks` writes 100 tokens (₹10,000), `big` 600 (₹60,000). */
export const answers = (waitMs = 600): Answers => ({
  [`GET ${HOST}/v1/models`]: { status: 200, body: '{"data":[{"id":"example-large"}]}' },
  [`POST ${HOST}/v1/messages/count_tokens`]: { status: 200, body: '{"input_tokens":10}' },
  [`POST ${HOST}/v1/messages`]: [
    { has: '"max_tokens":600', ...cloudSays(600, waitMs) },
    cloudSays(100, waitMs),
  ],
  "GET http://127.0.0.1:1234/api/v1/models": { status: 200, body: MODELS_HERE },
  "POST http://127.0.0.1:1234/v1/chat/completions": localSays(waitMs),
});

const main = (page: Page) => page.getByRole("navigation", { name: "Main" });

export async function goTo(page: Page, label: "Org" | "Workflows" | "Models & Costs" | "Settings") {
  await main(page).getByRole("link", { name: label }).click();
  await expect(page.getByRole("heading", { level: 1, name: label })).toBeVisible();
}

/** Signs in, adds the Account `cloud` and allows what the project asks for; ends on the Org page. */
export async function openMeterCo(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();

  await goTo(page, "Models & Costs");
  await page.getByRole("button", { name: "Add Account" }).click();
  const dialog = page.getByRole("dialog", { name: "Add an Account" });
  await dialog.getByRole("combobox", { name: "Provider" }).selectOption({ label: "Anthropic" });
  await dialog.getByRole("textbox", { name: "Id" }).fill("cloud");
  await dialog.getByRole("button", { name: "Continue" }).click();
  await dialog.getByLabel("Key", { exact: true }).fill(CANARY);
  await dialog.getByRole("textbox", { name: "Type cloud to confirm" }).fill("cloud");
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await expect(dialog).toBeHidden();

  // The Account is new to the project, which may hold it until it is allowed.
  const held = await page.request.get(`${served.origin}/api/v1/config/hold`, { headers: cli(served) });
  if (((await held.json()) as { held: boolean }).held) {
    await page.getByRole("link", { name: /held|Review/i }).first().click();
    await page.getByRole("button", { name: /^Review \d+ changes?…$/ }).click();
    await page.getByRole("dialog", { name: /^Review \d+ changes?$/ }).getByRole("button", { name: /^Yes, / }).click();
    await expect(page).toHaveURL(`${served.origin}/`);
  } else await goTo(page, "Org");
}

export const cli = (served: Served) => ({ "x-am-cli-token": served.cliToken() });

let started = 0;

/** A person's own start of `workflow`; the run's id. */
export async function startRun(request: APIRequestContext, served: Served, workflow: string): Promise<string> {
  started += 1;
  const r = await request.post(`${served.origin}/api/v1/runs`, {
    headers: cli(served),
    data: { workflow, idempotencyKey: `${workflow}-${started}` },
  });
  expect(r.ok(), await r.text()).toBe(true);
  return ((await r.json()) as { runId: string }).runId;
}

export async function runStatus(request: APIRequestContext, served: Served, id: string): Promise<string> {
  const r = await request.get(`${served.origin}/api/v1/runs/${id}`, { headers: cli(served) });
  return ((await r.json()) as { run: { status: string } }).run.status;
}

/** Waits until the run succeeds; one that ends otherwise fails the test with what the Inbox says of it. */
export async function succeeds(request: APIRequestContext, served: Served, id: string) {
  await expect
    .poll(async () => ["queued", "running"].includes(await runStatus(request, served, id)), { timeout: 30_000 })
    .toBe(false);
  const inbox = await request.get(`${served.origin}/api/v1/inbox`, { headers: cli(served) });
  expect(await runStatus(request, served, id), await inbox.text()).toBe("succeeded");
}

/** The app's data folder under the scratch HOME (macOS, else XDG_DATA_HOME). */
function support(served: Served): string {
  const mac = join(served.home, "Library", "Application Support");
  return existsSync(join(mac, "agentic-manager")) ? mac : join(served.home, "data");
}

function withStore<T>(served: Served, use: (db: DatabaseSync) => T): T {
  const dir = support(served);
  const file = readdirSync(dir, { recursive: true, encoding: "utf8" }).find((name) => name.endsWith("state.db"));
  if (file === undefined) throw new Error(`no project store under ${dir}`);
  const db = new DatabaseSync(join(dir, file));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    return use(db);
  } finally {
    db.close();
  }
}

/** Makes both schedules active, as a person's resume leaves them; the app has no page for that yet (story 5.7). */
export function activateSchedules(served: Served) {
  withStore(served, (db) => db.exec("UPDATE triggers SET state = 'active', next_fire = '2099-01-01T08:00:00Z'"));
}

/** Each schedule's state, by its workflow. */
export async function schedules(request: APIRequestContext, served: Served): Promise<Record<string, string>> {
  const r = await request.get(`${served.origin}/api/v1/schedules`, { headers: cli(served) });
  const list = (await r.json()) as Array<{ workflow: string; state: string }>;
  return Object.fromEntries(list.map((s) => [s.workflow, s.state]));
}
