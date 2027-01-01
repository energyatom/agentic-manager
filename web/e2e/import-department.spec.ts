// Story 5.11 (EXPERIENCE "Template or department import"; AD-13, AD-15, AD-38):
// a department zip is opened on the Org page, read as a diff, and applied only
// by a person's click and the second confirmation, end to end on the test
// server `agentic-e2e`, whose parser is the real sandboxed `agentic-extract`.
// No network, the Keychain is in memory. Written first.
//
// The names these tests pin beyond the plan's own:
// - before a zip is chosen the dialog is "Import a department", with the
//   button "Choose a zip…" and one file input;
// - the review's buttons are "Apply…" and "Dismiss".
import type { Page } from "@playwright/test";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { crc32 } from "node:zlib";
import { axeFor } from "./axe";
import { expect, test } from "./server";

type Served = { origin: string; pairingCode: string; project: string; cliToken(): string };

test.use({ project: "sheet-seats", answers: {} });

/** A zip of stored entries, as `zip -0` makes one. */
function zipOf(files: Record<string, string>): Buffer {
  const locals: Buffer[] = [];
  const central: Buffer[] = [];
  let at = 0;
  for (const [path, text] of Object.entries(files)) {
    const name = Buffer.from(path, "utf8");
    const data = Buffer.from(text, "utf8");
    // What both headers share: version, flags, method 0, time, date (1980-01-01), crc, sizes, name length, no extra.
    const shared = Buffer.alloc(26);
    shared.writeUInt16LE(20, 0);
    shared.writeUInt16LE(0x21, 8);
    shared.writeUInt32LE(crc32(data), 10);
    shared.writeUInt32LE(data.length, 14);
    shared.writeUInt32LE(data.length, 18);
    shared.writeUInt16LE(name.length, 22);
    const local = Buffer.concat([Buffer.from("PK\x03\x04", "latin1"), shared, name, data]);
    const tail = Buffer.alloc(14);
    tail.writeUInt32LE(at, 10);
    central.push(Buffer.concat([Buffer.from("PK\x01\x02\x14\x00", "latin1"), shared, tail, name]));
    locals.push(local);
    at += local.length;
  }
  const directory = Buffer.concat(central);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", 0, "latin1");
  end.writeUInt16LE(central.length, 8);
  end.writeUInt16LE(central.length, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(at, 16);
  return Buffer.concat([...locals, directory, end]);
}

/** The ticket's zip: two tools (web search's and the MCP server's), one MCP server, one schedule, web search on. */
const DEPARTMENT: Record<string, string> = {
  "seats/helper.md":
    "---\nschema_version: 2\nname: Helper\nrole: Analyst\nteam: desk\nreports_to: lead\nmodel:\n  account: local-lmstudio\n  model: example-small\ntools:\n  - notes/list_notes\ncapabilities:\n  folder_access:\n    on: false\n  web_search:\n    on: true\n---\nList the notes <b>of this week</b>.\n",
  "tools.yaml":
    "schema_version: 2\nmcp_servers:\n  - id: notes\n    transport: http\n    url: https://notes.example/mcp\n    version: 1.0.0\n    network: none\n    tools:\n      - name: list_notes\n        class: read\n",
  "workflows/yearly.yaml":
    'schema_version: 2\nname: Yearly\nteam: desk\ntriggers:\n  - schedule:\n      cron: "0 8 1 1 *"\n      catch_up: once\nsteps:\n  - id: list\n    seat: helper\n    instruction: List the notes of this year.\n',
};

const ZIP = { name: "department.zip", mimeType: "application/zip", buffer: zipOf(DEPARTMENT) };
const TITLE = '"department.zip" adds 2 tools, 1 MCP server and 1 schedule.';
const APPLY = /\/api\/v1\/imports\/[^/]+\/apply$/;

const opener = (page: Page) => page.getByRole("button", { name: "Import department…" });
const review = (page: Page) => page.getByRole("dialog", { name: TITLE });
const apply = (page: Page) => review(page).getByRole("button", { name: "Apply…" });
const confirmation = (page: Page) => page.getByRole("dialog", { name: /^Review \d+ changes?$/ });
const yes = (page: Page) => confirmation(page).getByRole("button", { name: /^Yes, (allow this access|apply all \d+)$/ });

/** Every file of the project with its text. */
function tree(served: Served): Record<string, string> {
  const names = readdirSync(served.project, { recursive: true, withFileTypes: true });
  return Object.fromEntries(
    names
      .filter((e) => e.isFile())
      .map((e) => join(e.parentPath, e.name))
      .sort()
      .map((path) => [path, readFileSync(path, "base64")]),
  );
}

/** The paths of the apply calls the page sends from now on. */
function applies(page: Page): string[] {
  const sent: string[] = [];
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (APPLY.test(path)) sent.push(path);
  });
  return sent;
}

/** One read of the chart, after which what came before it was sent too. */
async function roundTrip(page: Page) {
  const read = page.waitForResponse("**/api/v1/org");
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await read;
}

async function openOrg(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();
}

async function openReview(page: Page, served: Served) {
  await openOrg(page, served);
  await opener(page).click();
  const dialog = page.getByRole("dialog", { name: "Import a department" });
  await expect(dialog).toBeVisible();
  await dialog.locator('input[type="file"]').setInputFiles(ZIP);
  await expect(review(page)).toBeVisible();
}

async function axeInBothThemes(page: Page, what: string) {
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    const { violations } = await (await axeFor(page)).analyze();
    expect(violations.map((v) => v.id), `${what}, ${colorScheme}`).toEqual([]);
  }
}

test("the review says what the zip adds, and apply writes it only after the second confirmation", async ({
  page,
  served,
  request,
}) => {
  await openReview(page, served);
  const before = tree(served);
  const dialog = review(page);
  for (const heading of ["Tools", "MCP servers", "Schedules (they arrive paused)", "Turns on"]) {
    await expect(dialog.getByRole("heading", { name: heading, exact: true })).toBeVisible();
  }
  await expect(dialog).toContainText("notes/list_notes");
  await expect(dialog).toContainText("on for seat helper");
  await expect(dialog).toContainText("https://notes.example/mcp");
  await expect(dialog).toContainText("Nothing runs until you review the diff.");
  // The outside text, in full, as text and under its flag.
  await expect(dialog).toContainText("Written outside this project");
  await expect(dialog).toContainText("List the notes <b>of this week</b>.");
  await expect(dialog).not.toContainText("agentic ");
  await expect(dialog.getByRole("button", { name: "Dismiss" })).toBeFocused();
  await axeInBothThemes(page, "the review");
  expect(tree(served), "opening it wrote nothing").toEqual(before);

  await apply(page).click();
  await expect(confirmation(page)).toContainText("on for seat helper");
  await axeInBothThemes(page, "the confirmation");
  expect(tree(served), "the first call wrote nothing").toEqual(before);

  await yes(page).click();
  await expect(page.getByRole("status").filter({ hasText: /import/i })).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  for (const file of Object.keys(DEPARTMENT)) {
    expect(existsSync(join(served.project, file)), file).toBe(true);
  }
  expect(readFileSync(join(served.project, "seats/helper.md"), "utf8")).toBe(DEPARTMENT["seats/helper.md"]);
  // The chart was read again.
  await page.getByRole("button", { name: "Seats" }).click();
  await expect(page.getByRole("tree", { name: "Org chart" }).getByRole("treeitem", { name: /^Helper,/ })).toBeVisible();

  const schedules = async () => {
    const r = await request.get(`${served.origin}/api/v1/schedules`, {
      headers: { "x-am-cli-token": served.cliToken() },
    });
    expect(r.status()).toBe(200);
    const all = (await r.json()) as Array<{ workflow: string; state: string }>;
    return all.filter((s) => s.workflow === "yearly").map((s) => s.state);
  };
  await expect.poll(schedules).toEqual(["paused:owner"]);
});

for (const how of ["the button", "Escape"] as const) {
  test(`dismissing with ${how} sends nothing, changes nothing and gives the focus back`, async ({ page, served }) => {
    const sent = applies(page);
    await openReview(page, served);
    const before = tree(served);
    if (how === "Escape") await page.keyboard.press("Escape");
    else await review(page).getByRole("button", { name: "Dismiss" }).click();
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await expect(opener(page)).toBeFocused();
    await roundTrip(page);
    expect(sent).toEqual([]);
    expect(tree(served)).toEqual(before);
  });
}

test("a click made by a script applies nothing", async ({ page, served }) => {
  const sent = applies(page);
  await openReview(page, served);
  const before = tree(served);
  await apply(page).evaluate((button: HTMLElement) => button.click());
  await roundTrip(page);
  expect(sent).toEqual([]);
  await expect(confirmation(page)).toHaveCount(0);
  expect(tree(served)).toEqual(before);
  // The same button, pressed by a person, asks.
  await apply(page).click();
  await expect(confirmation(page)).toBeVisible();
});

test("an apply call with no token or a made-up one writes nothing", async ({ page, served }) => {
  await openReview(page, served);
  const before = tree(served);
  const first = page.waitForRequest((request) => APPLY.test(new URL(request.url()).pathname));
  await apply(page).click();
  const asked = await first;
  await expect(confirmation(page)).toBeVisible();
  const body = asked.postDataJSON() as { shown?: string; confirmToken?: string };
  expect(body.shown, "what was shown is sent").toMatch(/^[0-9a-f]{64}$/);
  expect(body.confirmToken).toBeUndefined();
  await confirmation(page).getByRole("button", { name: "Keep current access" }).click();
  await expect(review(page)).toBeVisible();

  const csrf = (await asked.allHeaders())["x-am-csrf"] ?? "";
  expect(csrf).not.toBe("");
  const call = (more: object) =>
    page.evaluate(
      async ({ url, token, sent }) => {
        const r = await fetch(url, {
          method: "POST",
          headers: { "content-type": "application/json", "x-am-csrf": token },
          body: JSON.stringify(sent),
        });
        return { status: r.status, code: ((await r.json()) as { code?: string }).code };
      },
      { url: asked.url(), token: csrf, sent: { shown: body.shown, ...more } },
    );
  expect((await call({})).status).toBe(202);
  expect(await call({ confirmToken: "0".repeat(64) })).toEqual({ status: 403, code: "confirm-token-invalid" });
  expect(tree(served)).toEqual(before);
});

test("the whole import works by keyboard alone", async ({ page, served }) => {
  // The browser hands a file picker to the test only once it was asked to, and
  // `waitForEvent` does not wait for that: ask well before Enter opens one.
  page.on("filechooser", () => {});
  await openOrg(page, served);
  await opener(page).focus();
  await page.keyboard.press("Enter");
  const choose = page.getByRole("dialog", { name: "Import a department" }).getByRole("button", { name: "Choose a zip…" });
  await expect(choose).toBeVisible();
  await axeInBothThemes(page, "before a zip is chosen");
  await choose.focus();
  const chooser = page.waitForEvent("filechooser");
  await page.keyboard.press("Enter");
  await (await chooser).setFiles(ZIP);
  await expect(review(page).getByRole("button", { name: "Dismiss" })).toBeFocused();
  await apply(page).focus();
  await page.keyboard.press("Enter");
  await expect(confirmation(page).getByRole("button", { name: "Keep current access" })).toBeFocused();
  await yes(page).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect.poll(() => existsSync(join(served.project, "seats/helper.md"))).toBe(true);
});
