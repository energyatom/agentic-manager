// Story 5.28 (DR-440; AD-15, AD-16): a project held only because an Account's
// destination is not recorded for it, or moved, offers Review on the hold
// page, and the two-step dialog lists each destination. End to end on the
// test server `agentic-e2e` (./server.ts): its log shows that the page and
// the dialog read no key and send nothing. Keyboard only. Written first.
//
// Each test seeds the state after the server starts and before the page signs
// in: this Mac's Accounts file, and an approved version in the project's
// store. The version is what an older app left (no record of destinations,
// from before migration 0050) or one that recorded another host.
import type { APIRequestContext, Locator, Page } from "@playwright/test";
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { axeFor } from "./axe";
import { expect, type Served, test } from "./server";

test.use({ project: "destination-seats", answers: {} });

const HOST = "router.example.net";
const OLD_HOST = "old.example.net";
const SECOND_HOST = "second.example.org";
const HOLD_LINE = "Review it in the app (Reload) before anything runs";
const ONE = "Yes, allow this access";

interface Destination {
  id: string;
  host: string;
}

/** The app's data folder under the scratch HOME (macOS, else XDG_DATA_HOME). */
function support(served: Served): string {
  const mac = join(served.home, "Library", "Application Support");
  return existsSync(join(mac, "agentic-manager")) ? mac : join(served.home, "data");
}

/** This Mac's Accounts file, each Account an OpenAI-compatible server with a key. */
function writeAccounts(served: Served, accounts: Destination[]) {
  const entries = accounts.map(
    ({ id, host }) => `  - id: ${id}\n    provider: openai-compatible\n    base_url: https://${host}/v1\n    secret_ref: ${id}\n`,
  );
  writeFileSync(
    join(support(served), "agentic-manager", "accounts.yaml"),
    `schema_version: 2\naccounts:\n${entries.join("")}`,
    { mode: 0o600 },
  );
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

/** The project's config files as they are on disk (`am_config::grant_files`). */
function configFiles(served: Served): Array<[string, Buffer]> {
  const names = ["company.yaml"];
  for (const folder of ["seats", "workflows"]) {
    names.push(...readdirSync(join(served.project, folder)).map((name) => `${folder}/${name}`));
  }
  return names.sort().map((name) => [name, readFileSync(join(served.project, name))]);
}

/** `am_store::hash_files`. */
function hashFiles(files: Array<[string, Buffer]>): string {
  const hash = createHash("sha256");
  for (const [path, bytes] of files) {
    const length = Buffer.alloc(8);
    length.writeBigUInt64BE(BigInt(bytes.length));
    hash.update(path).update("\0").update(length).update(bytes);
  }
  return hash.digest("hex");
}

/** `am_store::hash_destinations`. */
function hashDestinations(list: Destination[]): string {
  const rows = [...list].sort((a, b) => (a.id < b.id ? -1 : 1));
  return createHash("sha256")
    .update(rows.map(({ id, host }) => [id, "openai-compatible", "https", host, "443", "/v1\n"].join("\0")).join(""))
    .digest("hex");
}

/**
 * Approves the files on disk as the next version, with `recorded` as its
 * destinations; null: no record. `spoil` breaks one of its two hashes.
 */
function approve(served: Served, recorded: Destination[] | null, spoil?: "files" | "destinations") {
  const files = configFiles(served);
  const zeros = "0".repeat(64);
  withStore(served, (db) => {
    const version = versions(db) + 1;
    db.prepare(
      "INSERT INTO approved_grant_sets (version, approved_at, actor, reason, hash, destinations_sha256) VALUES (?, ?, ?, ?, ?, ?)",
    ).run(
      version,
      "2026-12-01T09:00:00.000Z",
      JSON.stringify({ kind: "human", person: "owner", hat: "Owner" }),
      "first_load",
      spoil === "files" ? zeros : hashFiles(files),
      spoil === "destinations" ? zeros : recorded === null ? null : hashDestinations(recorded),
    );
    const file = db.prepare("INSERT INTO approved_grant_files (version, path, bytes) VALUES (?, ?, ?)");
    for (const [path, bytes] of files) file.run(version, path, bytes);
    const row = db.prepare(
      "INSERT INTO approved_destinations (version, account_id, provider, scheme, host, port, path) VALUES (?, ?, 'openai-compatible', 'https', ?, 443, '/v1')",
    );
    for (const { id, host } of recorded ?? []) row.run(version, id, host);
  });
}

function versions(db: DatabaseSync): number {
  return Number(db.prepare("SELECT COUNT(*) AS n FROM approved_grant_sets").get()?.n);
}

/** How many versions a person approved, and what the latest one records. */
function record(served: Served) {
  return withStore(served, (db) => ({
    versions: versions(db),
    destinations: db
      .prepare(
        "SELECT account_id AS id, host FROM approved_destinations WHERE version = (SELECT MAX(version) FROM approved_grant_sets) ORDER BY account_id",
      )
      .all()
      .map((row) => ({ id: String(row.id), host: String(row.host) })),
  }));
}

/** Changes a project file by hand. */
function edit(served: Served, name: string, from: string | RegExp, to: string) {
  const file = join(served.project, name);
  const text = readFileSync(file, "utf8");
  const next = text.replace(from, to);
  if (next === text) throw new Error(`${name} does not hold ${from}`);
  writeFileSync(file, next);
}

const cli = (served: Served) => ({ "x-am-cli-token": served.cliToken() });

async function hold(request: APIRequestContext, served: Served) {
  const r = await request.get(`${served.origin}/api/v1/config/hold`, { headers: cli(served) });
  expect(r.status()).toBe(200);
  return (await r.json()) as { held: boolean; widenings: Array<{ text: string }>; words: string };
}

async function runs(request: APIRequestContext, served: Served): Promise<unknown[]> {
  const r = await request.get(`${served.origin}/api/v1/runs`, { headers: cli(served) });
  expect(r.status()).toBe(200);
  const body = (await r.json()) as unknown;
  return Array.isArray(body) ? body : ((body as { runs?: unknown[] }).runs ?? []);
}

/** A person's manual start of the workflow, as the CLI asks for it. */
function startRun(request: APIRequestContext, served: Served, key: string) {
  return request.post(`${served.origin}/api/v1/runs`, {
    headers: cli(served),
    data: { workflow: "hello", idempotencyKey: key },
  });
}

/** What reached a key or the network, by the test server's log. */
const reached = (served: Served) => served.log().filter((line) => /^(keychain|request) /.test(line));

async function signIn(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").focus();
  await page.keyboard.type(served.pairingCode);
  await page.keyboard.press("Enter");
}

async function openHeld(page: Page, served: Served) {
  await signIn(page, served);
  await expect(page).toHaveURL(`${served.origin}/hold`);
  await expect(page.getByRole("heading", { level: 1, name: "This project is held" })).toBeVisible();
}

/** Presses Tab until `target` has focus, then Return. */
async function press(page: Page, target: Locator) {
  await expect(target).toBeEnabled();
  for (let i = 0; i < 40; i += 1) {
    if (await target.evaluate((el) => el === document.activeElement)) return page.keyboard.press("Enter");
    await page.keyboard.press("Tab");
  }
  throw new Error("Tab never reached the target");
}

async function axeClean(page: Page, scope?: string) {
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    const builder = await axeFor(page);
    const result = await (scope ? builder.include(scope) : builder).analyze();
    expect(result.violations, `${colorScheme}: ${JSON.stringify(result.violations, null, 1)}`).toEqual([]);
  }
  await page.emulateMedia({ colorScheme: "light" });
}

const review = (page: Page) => page.getByRole("button", { name: /^Review \d+ changes?…$/ });
const dialogOf = (page: Page) => page.getByRole("dialog", { name: /^Review \d+ changes?$/ });

interface Case {
  name: string;
  /** Brings the project to the hold. */
  seed(served: Served): void;
  /** Each Account the dialog lists, with the host it sends calls to now. */
  lists: Destination[];
  button: string;
}

const CLOUD: Destination = { id: "cloud", host: HOST };
const SECOND: Destination = { id: "second", host: SECOND_HOST };

/** Scout moves to the second Account, before anything is approved. */
function scoutOnSecond(served: Served) {
  edit(served, "seats/scout.md", "account: cloud", "account: second");
  writeAccounts(served, [CLOUD, SECOND]);
}

const CASES: Case[] = [
  {
    name: "one destination that is not recorded",
    seed: (served) => {
      writeAccounts(served, [CLOUD]);
      approve(served, null);
    },
    lists: [CLOUD],
    button: ONE,
  },
  {
    name: "one destination that moved",
    seed: (served) => {
      writeAccounts(served, [CLOUD]);
      approve(served, [{ id: "cloud", host: OLD_HOST }]);
    },
    lists: [CLOUD],
    button: ONE,
  },
  {
    name: "two destinations that are not recorded",
    seed: (served) => {
      scoutOnSecond(served);
      approve(served, null);
    },
    lists: [CLOUD, SECOND],
    button: "Yes, apply all 2",
  },
  {
    name: "two destinations that moved",
    seed: (served) => {
      scoutOnSecond(served);
      approve(served, [
        { id: "cloud", host: OLD_HOST },
        { id: "second", host: OLD_HOST },
      ]);
    },
    lists: [CLOUD, SECOND],
    button: "Yes, apply all 2",
  },
];

for (const { name, seed, lists, button } of CASES) {
  test(`held only by ${name}: Review opens the dialog, Return keeps, the named button records and a run starts`, async ({
    page,
    served,
    request,
  }) => {
    seed(served);
    const seeded = record(served);
    const before = await hold(request, served);
    expect(before.held).toBe(true);
    expect(before.words).toContain(`${HOLD_LINE}: click '${button}'`);

    await openHeld(page, served);
    await expect(review(page)).toHaveCount(1);
    await expect(page.getByRole("button", { name: "Keep current access" })).toHaveClass(/button-primary/);
    await expect(review(page)).toHaveText(lists.length === 1 ? "Review 1 change…" : `Review ${lists.length} changes…`);

    await press(page, review(page));
    const dialog = dialogOf(page);
    await expect(dialog).toBeVisible();
    const items = dialog.getByRole("listitem");
    await expect(items).toHaveCount(lists.length);
    for (const [i, { id, host }] of lists.entries()) {
      await expect(items.nth(i)).toContainText(`Account ${id}`);
      await expect(items.nth(i)).toContainText(host);
    }
    await expect(dialog.getByText("The list changed since this page loaded")).toHaveCount(0);
    await expect(dialog.getByRole("button", { name: button, exact: true })).toBeVisible();

    // Return keeps current access: nothing recorded, still held, no run.
    await expect(dialog.getByRole("button", { name: "Keep current access" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(dialog).toBeHidden();
    await expect(page.getByRole("status")).toContainText("Nothing changed");
    expect(record(served)).toEqual(seeded);
    expect((await hold(request, served)).held).toBe(true);
    const refused = await startRun(request, served, "held");
    expect(refused.status()).toBeGreaterThanOrEqual(400);
    expect(await refused.text()).toContain(`click '${button}'`);
    expect(await runs(request, served)).toEqual([]);

    await press(page, review(page));
    await expect(dialog).toBeVisible();
    expect(reached(served), "the page and the dialog read no key and send nothing").toEqual([]);
    await press(page, dialog.getByRole("button", { name: button, exact: true }));
    await expect(page).toHaveURL(`${served.origin}/`);
    await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
    expect(reached(served), "nor does the confirmation").toEqual([]);
    expect(record(served)).toEqual({ versions: seeded.versions + 1, destinations: lists });
    expect((await hold(request, served)).held).toBe(false);

    const started = await startRun(request, served, "confirmed");
    expect(started.ok(), await started.text()).toBe(true);
    expect(await runs(request, served)).toHaveLength(1);
  });
}

test("a widening and a destination that waits share one Review and one dialog", async ({ page, served, request }) => {
  writeAccounts(served, [CLOUD]);
  approve(served, [{ id: "cloud", host: OLD_HOST }]);
  edit(served, "seats/scout.md", "team: desk\n", "team: desk\nallowed_hosts:\n  - a.example.org\n");
  expect((await hold(request, served)).words).toContain("click 'Yes, apply all 2'");

  await openHeld(page, served);
  await expect(review(page)).toHaveCount(1);
  await expect(review(page)).toHaveText("Review 2 changes…");
  await press(page, review(page));
  const dialog = dialogOf(page);
  await expect(dialog.getByRole("listitem")).toHaveCount(2);
  await expect(dialog.getByRole("listitem").filter({ hasText: "a.example.org" })).toHaveCount(1);
  await expect(dialog.getByRole("listitem").filter({ hasText: HOST })).toHaveCount(1);
  await expect(dialog.getByText("The list changed since this page loaded")).toHaveCount(0);
  await press(page, dialog.getByRole("button", { name: "Yes, apply all 2" }));
  await expect(page).toHaveURL(`${served.origin}/`);
  expect((await hold(request, served)).held).toBe(false);
});

test("a destination that changes again after the dialog opened is not confirmed by the old answer", async ({
  page,
  served,
  request,
}) => {
  writeAccounts(served, [CLOUD]);
  approve(served, [{ id: "cloud", host: OLD_HOST }]);
  const seeded = record(served);
  await openHeld(page, served);
  await press(page, review(page));
  const dialog = dialogOf(page);
  await expect(dialog).toContainText(HOST);

  writeAccounts(served, [{ id: "cloud", host: "elsewhere.example.net" }]);
  await press(page, dialog.getByRole("button", { name: ONE }));
  await expect(page.getByRole("alert")).toContainText("This confirmation is not valid");
  expect(record(served)).toEqual(seeded);
  expect((await hold(request, served)).held).toBe(true);

  await press(page, review(page));
  await expect(dialog).toContainText("elsewhere.example.net");
});

test("a confirm with the CLI token, or with no token, records nothing", async ({ page, served, request }) => {
  writeAccounts(served, [CLOUD]);
  approve(served, null);
  const seeded = record(served);
  const asCli = await request.post(`${served.origin}/api/v1/config/reload`, {
    headers: cli(served),
    data: { confirmToken: "ab".repeat(32) },
  });
  expect(asCli.status()).toBe(403);
  expect(((await asCli.json()) as { code: string }).code).toBe("ui-class-only");
  expect(record(served)).toEqual(seeded);

  // The page's own confirm with its token taken out.
  await openHeld(page, served);
  await page.route("**/api/v1/config/reload", (route) => route.continue({ postData: "{}" }));
  await press(page, review(page));
  await press(page, dialogOf(page).getByRole("button", { name: ONE }));
  await expect(page.getByRole("alert")).toContainText("was not confirmed");
  expect(record(served)).toEqual(seeded);
  expect((await hold(request, served)).held).toBe(true);
});

// A destination waits in each of these too, and no confirmation clears them.
// With a config error at sign-in the shell shows no page at all ("The teams
// cannot be shown"), so the hold page meets both when the file changes while
// it is open: Review is refused, and the page reads the hold again. A waiting
// migration makes it the Config update page (story 5.33).
const WHILE_OPEN: Array<{ name: string; words: string; from: string; to: string }> = [
  { name: "a config error", words: "The project's config has errors", from: "seat: local", to: "seat: nobody" },
  {
    name: "a waiting migration",
    words: "This project's files need an update",
    from: "schema_version: 2",
    to: "schema_version: 1",
  },
];

for (const { name, words, from, to } of WHILE_OPEN) {
  test(`${name} that comes while the page is open shows its words and no Review`, async ({ page, served }) => {
    writeAccounts(served, [CLOUD]);
    approve(served, null);
    const seeded = record(served);
    await openHeld(page, served);
    await expect(review(page)).toBeVisible();
    edit(served, "workflows/hello.yaml", from, to);
    await press(page, review(page));
    await expect(page.getByRole("main")).toContainText(words);
    await expect(review(page)).toHaveCount(0);
    await expect(dialogOf(page)).toHaveCount(0);
    expect(record(served)).toEqual(seeded);
  });
}

const UNREADABLE: Array<{ name: string; words: string; seed(served: Served): void }> = [
  {
    name: "an approved record that cannot be read",
    words: "the record of what a person approved for this project cannot be trusted",
    seed: (served) => approve(served, null, "files"),
  },
  {
    name: "a destination record that cannot be read",
    words: "the record of where this project's Accounts send their calls cannot be trusted",
    seed: (served) => approve(served, [{ id: "cloud", host: OLD_HOST }], "destinations"),
  },
];

for (const { name, words, seed } of UNREADABLE) {
  test(`${name} shows its words and no Review`, async ({ page, served }) => {
    writeAccounts(served, [CLOUD]);
    seed(served);
    await openHeld(page, served);
    const main = page.getByRole("main");
    await expect(main).toContainText(words);
    await expect(main).toContainText("until this is settled");
    await expect(main).not.toContainText("Files:");
    await expect(review(page)).toHaveCount(0);
    await press(page, page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }));
    const banner = page.getByRole("region", { name: "Project hold" });
    await expect(banner).toContainText("Nothing runs until this is settled. See why…");
    await expect(banner).not.toContainText("files changed");
  });
}

test("a first load whose Reload is refused shows why, and no Review", async ({ page, served }) => {
  writeAccounts(served, [CLOUD]);
  await openHeld(page, served);
  await expect(review(page)).toBeVisible();
  edit(served, "company.yaml", /project_id: .*/, "project_id: 019a0000-0000-7000-8000-000000000001");
  await press(page, review(page));
  const main = page.getByRole("main");
  await expect(main).toContainText("Put that right by hand first");
  await expect(main).toContainText("until this is settled");
  await expect(main).not.toContainText("until you review");
  await expect(review(page)).toHaveCount(0);
  await expect(dialogOf(page)).toHaveCount(0);
});

test("with its destination recorded the project shows no hold page and no banner", async ({ page, served, request }) => {
  writeAccounts(served, [CLOUD]);
  approve(served, [CLOUD]);
  expect((await hold(request, served)).held).toBe(false);
  await signIn(page, served);
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  await expect(page).toHaveURL(`${served.origin}/`);
  await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
});

test("the page and the banner do not blame the project's files for an Account that moved", async ({ page, served }) => {
  writeAccounts(served, [CLOUD]);
  approve(served, [{ id: "cloud", host: OLD_HOST }]);
  await openHeld(page, served);
  const main = page.getByRole("main");
  await expect(main).toContainText("goes beyond what you approved on this Mac");
  await expect(main).not.toContainText("config on disk grants more");
  await press(page, page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }));
  const banner = page.getByRole("region", { name: "Project hold" });
  await expect(banner).toContainText("goes beyond what you last approved on this Mac");
  await expect(banner).not.toContainText("files changed");
  await press(page, banner.getByRole("link", { name: "Review 1 change…" }));
  await expect(page).toHaveURL(`${served.origin}/hold`);
});

test("axe: the hold page and the dialog are clean in light and dark", async ({ page, served }) => {
  scoutOnSecond(served);
  approve(served, null);
  await openHeld(page, served);
  await expect(review(page)).toBeVisible();
  await axeClean(page);
  await press(page, review(page));
  await expect(dialogOf(page)).toBeVisible();
  await axeClean(page, "dialog");
});
