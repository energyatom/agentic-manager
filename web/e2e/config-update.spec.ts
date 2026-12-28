// Story 5.33 (DR-052; AD-7, AD-15, AD-16; mockups/key-config-update.html): a
// project whose config files are from an earlier version opens held on the
// Config update page, and a person updates all of them or none. End to end on
// the test server `agentic-e2e` (./server.ts). Keyboard only. Written first.
import type { APIRequestContext, Locator, Page } from "@playwright/test";
import { chmodSync, readdirSync, readFileSync, renameSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { expect, type Served, test } from "./server";

test.use({ project: "old-files", answers: {} });

const HEADING = "This project's files need an update";
const FILES = ["company.yaml", "seats/lead.md", "seats/scout.md", "workflows/hello.yaml"];
const CANARY = "sk-ant-api03-canaryCANARYcanaryCANARYcanaryCANARYcanary";

const cli = (served: Served) => ({ "x-am-cli-token": served.cliToken() });
const read = (served: Served, name: string) => readFileSync(join(served.project, name), "utf8");
const write = (served: Served, name: string, text: string) => writeFileSync(join(served.project, name), text);

function edit(served: Served, name: string, from: string, to: string) {
  const text = read(served, name);
  if (!text.includes(from)) throw new Error(`${name} does not hold ${from}`);
  write(served, name, text.replace(from, to));
}

/** Every file of the project, by name. */
function bytes(served: Served): Record<string, string> {
  const out: Record<string, string> = {};
  for (const entry of readdirSync(served.project, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const path = join(entry.parentPath, entry.name);
    out[path] = readFileSync(path, "utf8");
  }
  return out;
}

async function held(request: APIRequestContext, served: Served): Promise<boolean> {
  const r = await request.get(`${served.origin}/api/v1/config/hold`, { headers: cli(served) });
  expect(r.status()).toBe(200);
  return ((await r.json()) as { held: boolean }).held;
}

async function runs(request: APIRequestContext, served: Served): Promise<number> {
  const r = await request.get(`${served.origin}/api/v1/runs`, { headers: cli(served) });
  const body = (await r.json()) as unknown;
  return (Array.isArray(body) ? body : ((body as { runs?: unknown[] }).runs ?? [])).length;
}

const startRun = (request: APIRequestContext, served: Served, key: string) =>
  request.post(`${served.origin}/api/v1/runs`, {
    headers: cli(served),
    data: { workflow: "hello", idempotencyKey: key },
  });

async function open(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").focus();
  await page.keyboard.type(served.pairingCode);
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(`${served.origin}/hold`);
}

async function press(page: Page, target: Locator) {
  await expect(target).toBeEnabled();
  for (let i = 0; i < 60; i += 1) {
    if (await target.evaluate((el) => el === document.activeElement)) return page.keyboard.press("Enter");
    await page.keyboard.press("Tab");
  }
  throw new Error("Tab never reached the target");
}

async function axeClean(page: Page) {
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    const result = await (await axeFor(page)).analyze();
    expect(result.violations, `${colorScheme}: ${JSON.stringify(result.violations, null, 1)}`).toEqual([]);
  }
  await page.emulateMedia({ colorScheme: "light" });
}

/** The app's own words name nothing to type; text taken from files is marked and left out. */
async function ownWords(page: Page) {
  const words = await page.evaluate(() =>
    [...document.querySelectorAll("main, dialog[open], [data-slot='toast']")]
      .map((el) => {
        const copy = el.cloneNode(true) as Element;
        for (const quoted of copy.querySelectorAll("[data-file-text]")) quoted.remove();
        return copy.textContent ?? "";
      })
      .join(" "),
  );
  expect(words).not.toMatch(/terminal|command|agentic |ask for the offers/i);
}

const update = (page: Page, n: number) =>
  page.getByRole("button", { name: `Update ${n} ${n === 1 ? "file" : "files"}…`, exact: true });
const dialogOf = (page: Page) => page.getByRole("dialog", { name: /^Update \d+ files?\?$/ });
const card = (page: Page, file: string) => page.getByRole("listitem", { name: file, exact: true });

test("lists every file, keeps them on Return and Escape, updates them together, and a run starts", async ({
  page,
  served,
  request,
}) => {
  const before = bytes(served);
  await open(page, served);
  const heading = page.getByRole("heading", { level: 1, name: HEADING });
  await expect(heading).toBeFocused();
  for (const file of FILES) {
    await expect(card(page, file)).toContainText("Version 1 now · 2 after");
    await expect(card(page, file)).toContainText("+schema_version: 2");
  }
  await expect(card(page, "seats/scout.md")).toContainText("-# who reads the items");
  await expect(page.getByRole("button", { name: /^Update/ })).toHaveCount(1);
  await expect(update(page, 4)).toHaveClass(/button-secondary/);
  await axeClean(page);
  await ownWords(page);
  expect(await held(request, served)).toBe(true);
  expect((await startRun(request, served, "held")).status()).toBeGreaterThanOrEqual(400);

  // Return on the heading does nothing.
  await page.keyboard.press("Enter");
  await expect(dialogOf(page)).toHaveCount(0);

  for (const key of ["Enter", "Escape"]) {
    await press(page, update(page, 4));
    await expect(dialogOf(page)).toBeVisible();
    await expect(dialogOf(page).getByRole("listitem")).toHaveText(FILES);
    await expect(dialogOf(page).getByRole("button", { name: "Keep files as they are" })).toBeFocused();
    if (key === "Enter") await axeClean(page);
    await ownWords(page);
    await page.keyboard.press(key);
    await expect(dialogOf(page)).toBeHidden();
    await expect(page.getByRole("status")).toContainText("Nothing changed. The project stays held.");
    await expect(update(page, 4)).toBeFocused();
  }
  expect(bytes(served)).toEqual(before);
  expect(await runs(request, served)).toBe(0);

  await press(page, update(page, 4));
  await press(page, dialogOf(page).getByRole("button", { name: "Update 4 files", exact: true }));
  await expect(page).toHaveURL(`${served.origin}/`);
  // The chart under it has a status line of its own.
  await expect(page.getByRole("status").filter({ hasText: "updated" })).toHaveText(
    "4 files updated. The project is no longer held.",
  );
  await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
  await expect(page.getByRole("region", { name: "Config changed on disk" })).toHaveCount(0);
  await expect(page.getByRole("main")).toContainText("2 seats");
  await ownWords(page);
  for (const file of FILES) expect(read(served, file)).toContain("schema_version: 2");
  expect(await held(request, served)).toBe(false);
  const started = await startRun(request, served, "after");
  expect(started.ok(), await started.text()).toBe(true);
});

test("the banner on another page leads back to the update", async ({ page, served }) => {
  await open(page, served);
  await press(page, page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }));
  const banner = page.getByRole("region", { name: "Project hold" });
  await expect(banner).toContainText(
    "This project is held. Its files are from an earlier version of the app. Nothing runs until they are updated.",
  );
  await expect(page.getByRole("main")).not.toContainText("cannot be shown");
  await axeClean(page);
  await press(page, banner.getByRole("link", { name: "See the update…" }));
  await expect(page.getByRole("heading", { level: 1, name: HEADING })).toBeFocused();
});

test.describe("with hosts a seat is given", () => {
  test.use({ project: "old-hosts" });

  test("notes say so, and after the update the two-step confirmation still waits", async ({ page, served, request }) => {
    await open(page, served);
    await expect(card(page, "seats/lead.md")).toContainText(
      "Note. Copies site-b.example from tools.yaml egress_hosts into allowed_hosts, because this seat can fetch.",
    );
    await expect(card(page, "tools.yaml")).toContainText(
      "Note. The egress_hosts entry 'http://site-c.example/feed' was dropped: a host is a name only, with no scheme or path.",
    );
    await press(page, update(page, 5));
    await press(page, dialogOf(page).getByRole("button", { name: "Update 5 files", exact: true }));
    await expect(page.getByRole("heading", { level: 1, name: "This project is held" })).toBeVisible();
    await expect(page.getByRole("status")).toContainText("5 files updated. The project is still held.");
    await expect(page.getByRole("list", { name: "What it grants" })).toContainText("site-b.example");
    expect(read(served, "seats/lead.md")).toContain("- site-b.example");
    expect(await held(request, served)).toBe(true);
    expect((await startRun(request, served, "held")).status()).toBeGreaterThanOrEqual(400);

    await press(page, page.getByRole("button", { name: /^Review \d+ changes?…$/ }));
    await press(page, page.getByRole("dialog").getByRole("button", { name: /^Yes, / }));
    await expect(page).toHaveURL(`${served.origin}/`);
    expect(await held(request, served)).toBe(false);
  });
});

test("a file saved after the page showed it is refused by name and shown as it is now", async ({ page, served }) => {
  await open(page, served);
  await press(page, update(page, 4));
  await expect(dialogOf(page)).toBeVisible();
  edit(served, "seats/lead.md", "Lead the desk.", "Lead the desk well.");
  const now = bytes(served);
  await press(page, dialogOf(page).getByRole("button", { name: "Update 4 files", exact: true }));
  const alert = page.getByRole("alert");
  await expect(alert).toHaveText(
    "seats/lead.md changed after this page showed it. Nothing was written. The files below are shown as they are now; read them again before you update.",
  );
  await expect(alert).toBeFocused();
  await expect(card(page, "seats/lead.md")).toContainText("Changed since shown");
  await axeClean(page);
  await ownWords(page);
  expect(bytes(served)).toEqual(now);

  await press(page, update(page, 4));
  await press(page, dialogOf(page).getByRole("button", { name: "Update 4 files", exact: true }));
  await expect(page).toHaveURL(`${served.origin}/`);
  expect(read(served, "seats/lead.md")).toContain("Lead the desk well.");
});

test("a write that fails puts every file back and says why", async ({ page, served }) => {
  const before = bytes(served);
  await open(page, served);
  const folder = join(served.project, "workflows");
  chmodSync(folder, 0o555);
  try {
    await press(page, update(page, 4));
    await press(page, dialogOf(page).getByRole("button", { name: "Update 4 files", exact: true }));
    const alert = page.getByRole("alert");
    await expect(alert).toContainText("The update did not go through. Every file is as it was. workflows/hello.yaml");
    await expect(alert).toBeFocused();
    await axeClean(page);
    await ownWords(page);
  } finally {
    chmodSync(folder, 0o755);
  }
  expect(bytes(served)).toEqual(before);
  await expect(update(page, 4)).toBeEnabled();
});

test("blocked files are named with their fix; Check again only reads", async ({ page, served, request }) => {
  edit(served, "seats/scout.md", "Read the new items.", `Use ${CANARY}.`);
  edit(served, "seats/lead.md", "team: desk\n", "team: desk\nallowed_hosts: site-b.example\n");
  write(
    served,
    "tools.yaml",
    "schema_version: 1\negress_hosts:\n  - site-b.example\nsearch:\n  provider: builtin\n",
  );
  edit(served, "seats/lead.md", "capabilities:\n", "capabilities:\n  web_search:\n    on: true\n");
  const kept = join(served.project, "..", "company-elsewhere.yaml");
  renameSync(join(served.project, "company.yaml"), kept);
  symlinkSync(kept, join(served.project, "company.yaml"));
  const answers: string[] = [];
  page.on("response", (r) => {
    if (r.url().includes("/api/v1/")) void r.text().then((t) => answers.push(t), () => {});
  });

  await open(page, served);
  await expect(page.getByRole("heading", { level: 1, name: "3 files need you before the update" })).toBeFocused();
  await expect(card(page, "seats/scout.md")).toContainText("This file holds what looks like a key or a password");
  await expect(card(page, "company.yaml")).toContainText("Put the file itself here in place of the link.");
  await expect(card(page, "seats/lead.md")).toContainText("its allowed_hosts holds text, not a list");
  await expect(page.getByRole("heading", { name: "Waiting with them · 2 files" })).toBeVisible();
  await expect(page.getByRole("button", { name: /^Update/ })).toHaveCount(0);
  await axeClean(page);
  await ownWords(page);

  const before = bytes(served);
  const check = page.getByRole("button", { name: "Check again" });
  await press(page, check);
  await expect(page.getByRole("status")).toContainText("Checked just now. Nothing has changed.");
  expect(bytes(served)).toEqual(before);
  expect(await page.content()).not.toContain(CANARY.slice(0, 20));
  expect(answers.join("\n")).not.toContain(CANARY.slice(0, 20));
  expect(served.log().join("\n")).not.toContain(CANARY.slice(0, 20));
  expect(await held(request, served)).toBe(true);

  edit(served, "seats/scout.md", `Use ${CANARY}.`, "Read the new items.");
  edit(served, "seats/lead.md", "allowed_hosts: site-b.example\n", "");
  renameSync(kept, join(served.project, "company.yaml"));
  await press(page, check);
  await expect(page.getByRole("heading", { level: 1, name: HEADING })).toBeVisible();
  await expect(update(page, 5)).toBeVisible();
});

test("a file too old for any update is named, left alone, and stays after the others", async ({ page, served, request }) => {
  // Below 0: a test server built for tests has a step from 0 (story 1.10).
  write(served, "workflows/older.yaml", "schema_version: -1\nname: Older\nteam: desk\nsteps: []\n");
  const old = read(served, "workflows/older.yaml");
  await open(page, served);
  await expect(card(page, "workflows/older.yaml")).toContainText("Version -1 · too old");
  await press(page, update(page, 4));
  await expect(dialogOf(page)).toContainText("workflows/older.yaml is not part of this and still needs you.");
  await press(page, dialogOf(page).getByRole("button", { name: "Update 4 files", exact: true }));
  await expect(page.getByRole("heading", { level: 1, name: "1 file cannot be updated by the app" })).toBeVisible();
  await expect(page.getByRole("button", { name: /^Update/ })).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Check again" })).toBeVisible();
  await axeClean(page);
  await ownWords(page);
  expect(read(served, "workflows/older.yaml")).toBe(old);
  expect(read(served, "company.yaml")).toContain("schema_version: 2");
  expect(await held(request, served)).toBe(true);
});
