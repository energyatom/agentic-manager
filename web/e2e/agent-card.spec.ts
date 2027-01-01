// Story 5.17 (EXPERIENCE "Seat sheet (Agent card)", "Capabilities", "Folder
// access", "Skills", "Drop folder", "Reference files", "Saved links";
// key-seat-sheet.html §1, §4): the Agent card on Company A, end to end on
// `agentic serve`. The unit tests beside the components pin the same names.
//
// A folder inside the project is only ever read (AD-30), so writing is tried
// with the folder `shared` beside it, and refused for the sample's own.
import type { Locator, Page } from "@playwright/test";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { expect, test } from "./server";

type Served = { origin: string; pairingCode: string; project: string; home: string; cliToken(): string };

const MOD = process.platform === "darwin" ? "Meta" : "Control";
const HELD = "This project is held";

test.use({ project: "card-seats", viewport: { width: 1440, height: 900 } });

async function openOrg(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  // The sample grants tools, so it opens on the held page (5.20).
  await expect(page.getByRole("heading", { level: 1, name: HELD })).toBeVisible();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();
}

/** Opens a seat's card and waits until both of its reads are drawn. */
async function openCard(page: Page, id: string, name: string): Promise<Locator> {
  await page.evaluate((seat) => {
    window.location.hash = `seat=${seat}`;
  }, id);
  const sheet = page.getByRole("dialog", { name: `${name} seat sheet` });
  await expect(sheet.getByRole("button", { name: /^Model: / })).toBeVisible();
  await expect(sheet.getByRole("region", { name: "Capabilities" })).toBeVisible();
  return sheet;
}

const region = (sheet: Locator, name: string) => sheet.getByRole("region", { name, exact: true });
const chip = (sheet: Locator, name: string) =>
  region(sheet, "Capabilities").getByRole("button", { name: new RegExp(`^${name}`) });
const on = (sheet: Locator) =>
  region(sheet, "Capabilities").locator("button[aria-pressed='true']").allTextContents();
const details = async (page: Page, sheet: Locator, name: string) => {
  await region(sheet, "Capabilities").getByRole("button", { name: `Details of ${name}` }).click();
  return page.getByRole("dialog", { name, exact: true });
};
const dialog = (page: Page) => page.getByRole("dialog", { name: /^Review \d+ changes?$/ });
const text = (served: Served, id: string) => readFileSync(join(served.project, "seats", `${id}.md`), "utf8");

async function entries(page: Page, served: Served): Promise<number> {
  const answer = await page.request.get(`${served.origin}/api/v1/config/history`, {
    headers: { "x-am-cli-token": served.cliToken() },
  });
  return ((await answer.json()) as { entries: unknown[] }).entries.length;
}

/** Return keeps current access: the dialog closes and the file is as it was. */
async function keep(page: Page, served: Served, id: string) {
  const before = text(served, id);
  await expect(dialog(page).getByRole("button", { name: "Keep current access" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeHidden();
  expect(text(served, id)).toBe(before);
}

test("the card's sections stand in order, with the chips in the first 600 px and the summary at the foot", async ({
  page,
  served,
}) => {
  await openOrg(page, served);
  const sheet = await openCard(page, "d1-e1", "D1-E1");
  await expect(sheet.locator("section[aria-label] h3")).toHaveText([
    "Identity",
    "Brain",
    "Capabilities",
    "Skills",
    "Tools & connectors",
    "Knowledge & inbox",
    "Tasks",
    "Memory notes",
    "Budget",
    "What this seat can touch",
  ]);
  await expect(region(sheet, "Brain")).toBeInViewport();
  const row = await region(sheet, "Capabilities").getByRole("list", { name: "Capabilities" }).boundingBox();
  // A failure says where each line above them stands.
  const above = await sheet.evaluate((el) =>
    [...el.querySelectorAll("header, nav, .card-body > section:nth-of-type(-n + 3) > *, .card-fields > *")].map((part) => {
      const { y, height } = part.getBoundingClientRect();
      return `${Math.round(y)}+${Math.round(height)} ${part.className} ${part.textContent?.slice(0, 60)}`;
    }),
  );
  expect(row!.y, above.join("\n")).toBeLessThan(600);
  // The UX asks for two lines, of nine chips: ten do not fit in two at this
  // width with their arrows, so four are the most (see story 5.17's PR).
  expect(row!.height).toBeLessThan(120);
  await expect(sheet.locator(".card-foot")).toBeInViewport();
  await expect(sheet.locator(".card-foot")).not.toBeEmpty();

  // Option and 3 goes to Powers, wherever the focus is but in a field.
  await sheet.getByRole("button", { name: "Limits" }).focus();
  await page.keyboard.press("Alt+Digit3");
  const powers = region(sheet, "Capabilities").getByRole("heading", { name: "Capabilities" });
  await expect(powers).toBeFocused();
  await expect(powers).toBeInViewport();
  await expect(sheet.getByRole("button", { name: "Powers" })).toHaveAttribute("aria-current", "true");
});

test("a capability waits, drawn off, until its confirmation, and then its tools are in the panel", async ({
  page,
  served,
}) => {
  await openOrg(page, served);
  const sheet = await openCard(page, "d1-e1", "D1-E1");
  const calculate = chip(sheet, "Calculate & analyse");
  const original = text(served, "d1-e1");
  await calculate.click();
  await expect(calculate).toHaveAttribute("aria-pressed", "false");
  await expect(calculate).toHaveAttribute("data-waiting", "true");
  await sheet.getByRole("button", { name: "Review 1 change…" }).click();
  await keep(page, served, "d1-e1");
  expect(text(served, "d1-e1")).toBe(original);

  const before = await entries(page, served);
  await sheet.getByRole("button", { name: "Review 1 change…" }).click();
  await dialog(page).getByRole("button", { name: "Switch on Calculate & analyse" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(calculate).toHaveAttribute("aria-pressed", "true");
  expect(text(served, "d1-e1")).toMatch(/calculate:\n\s+on: true/);
  expect(await entries(page, served)).toBe(before + 1);
  await expect(region(sheet, "What this seat can touch").locator("[data-new='true']").first()).toBeVisible();

  // Off again at once, with Undo.
  await calculate.click();
  await expect(calculate).toHaveAttribute("aria-pressed", "false");
  await expect.poll(() => text(served, "d1-e1")).not.toMatch(/calculate:\n\s+on: true/);
});

test("an Account as search provider is confirmed with the host the words go to", async ({ page, served }) => {
  const mac = join(served.home, "Library", "Application Support");
  const support = existsSync(join(mac, "agentic-manager")) ? mac : join(served.home, "data");
  writeFileSync(
    join(support, "agentic-manager", "accounts.yaml"),
    "schema_version: 2\naccounts:\n  - id: finder\n    provider: tavily\n    name: Tavily\n    base_url: https://api.tavily.com\n    secret_ref: finder\n",
    { mode: 0o600 },
  );
  await openOrg(page, served);
  const sheet = await openCard(page, "d1-e1", "D1-E1");
  const search = await details(page, sheet, "Web search");
  await search.getByRole("combobox", { name: "Provider" }).selectOption("finder");
  await page.keyboard.press("Escape");
  await expect(search).toBeHidden();
  await sheet.getByRole("button", { name: "Review 1 change…" }).click();
  await expect(dialog(page).getByRole("list", { name: "Changes" }).getByRole("listitem").first()).toContainText(
    "D1-E1 may send search queries to api.tavily.com.",
  );
  await keep(page, served, "d1-e1");
});

test("a new seat arrives with its role's switches, goal and backstory; one with none has Folder access alone", async ({
  page,
  served,
}) => {
  await openOrg(page, served);
  await page.getByTestId("toggle-d1").click();
  const add = async (name: string, role: string) => {
    await page.getByRole("treeitem", { name: /^D1-Head,/ }).focus();
    await page.keyboard.press("n");
    const popover = page.getByRole("dialog", { name: "Add a seat under D1-Head" });
    await popover.getByRole("textbox", { name: "Name" }).fill(name);
    await popover.getByRole("radio", { name: role }).click();
    await popover.getByRole("button", { name: "Create" }).click();
    await expect(page.getByRole("treeitem", { name: new RegExp(`^${name},`) })).toBeVisible();
  };
  await add("Fresh", "Analyst");
  const fresh = await openCard(page, "fresh", "Fresh");
  expect((await on(fresh)).map((t) => t.replace(/^✓/, ""))).toEqual([
    "Folder access",
    "Tables",
    "Write documents",
    "Calculate & analyse",
  ]);
  await expect(region(fresh, "Budget").getByRole("button")).toContainText("template default");
  await page.keyboard.press("Escape");
  await expect(fresh).toBeHidden();

  await add("Finder", "Researcher");
  const finder = await openCard(page, "finder", "Finder");
  await expect(finder.getByRole("textbox", { name: "Goal" })).not.toHaveValue("");
  await expect(finder.getByRole("textbox", { name: "Backstory" })).not.toHaveValue("");
  await page.keyboard.press("Escape");

  const bare = await openCard(page, "bare", "Bare");
  expect((await on(bare)).map((t) => t.replace(/^✓/, ""))).toEqual(["Folder access"]);
});

test("the linked folder shows what the model reads and where the files go; a link and writing ask first", async ({
  page,
  served,
}) => {
  await openOrg(page, served);
  let sheet = await openCard(page, "d1-e2", "D1-E2");
  let folders = await details(page, sheet, "Folder access");
  await expect(folders.getByRole("button", { name: "Read only: let it write in files/d1-inputs" })).toBeVisible();
  const types = folders.getByRole("list", { name: "File types" });
  for (const badge of ["CSV ✓ text", "PDF ✓ text layer", "PNG ✗", "DOCX ✗"]) {
    await expect(types.getByText(badge, { exact: true })).toBeVisible();
  }
  await expect(folders).not.toContainText("Leaves this Mac");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");

  sheet = await openCard(page, "d1-e1", "D1-E1");
  folders = await details(page, sheet, "Folder access");
  await expect(folders).toContainText("Leaves this Mac → api.anthropic.com");
  await folders.getByRole("textbox", { name: "Folder to link" }).fill("../shared");
  await folders.getByRole("button", { name: "Link folder…" }).click();
  await expect(dialog(page)).toContainText("../shared");
  await expect(dialog(page)).toContainText("api.anthropic.com");
  await keep(page, served, "d1-e1");
  await folders.getByRole("button", { name: "Link folder…" }).click();
  await dialog(page).getByRole("button", { name: "Link folder" }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(folders.getByRole("listitem", { name: "../shared" })).toContainText("1 file");

  await folders.getByRole("button", { name: "Read only: let it write in ../shared" }).click();
  await keep(page, served, "d1-e1");
  // The sample's own folder is inside the project, where a seat never writes.
  await folders.getByRole("button", { name: "Read only: let it write in files/d1-inputs" }).click();
  await expect(sheet.getByRole("alert")).toContainText("inside the project");
  await expect(dialog(page)).toBeHidden();

  await folders.getByRole("button", { name: "Unlink ../shared" }).click();
  await expect.poll(() => text(served, "d1-e1")).not.toContain("../shared");
  expect(existsSync(join(served.project, "..", "shared", "note.txt")), "an unlink deletes nothing").toBe(true);
});

test("goal, backstory and tint are edits of the seat's file, each with Undo", async ({ page, served }) => {
  await openOrg(page, served);
  await page.getByTestId("toggle-d1").click();
  const sheet = await openCard(page, "d1-e1", "D1-E1");
  const original = text(served, "d1-e1");
  for (const [name, words] of [
    ["Goal", "Review each input by noon."],
    ["Backstory", "Has read many of them."],
  ] as const) {
    const before = await entries(page, served);
    await sheet.getByRole("textbox", { name }).fill(words);
    await sheet.getByRole("heading", { name: "D1-E1" }).click();
    await expect(page.getByRole("status").filter({ hasText: `Changed ${name}.` })).toBeVisible();
    expect(text(served, "d1-e1")).toContain(words);
    expect(await entries(page, served)).toBe(before + 1);
    await page.keyboard.press(`${MOD}+z`);
    await expect(page.getByRole("status").filter({ hasText: `Undid ${name}.` })).toBeVisible();
    expect(text(served, "d1-e1")).toBe(original);
  }
  // The cards are drawn beside the tree's items, not in them.
  const avatar = page.locator('[data-card-id="seat:d1-e1"] .avatar');
  await expect(avatar).toHaveAttribute("style", /--avatar-steel/);
  await sheet.getByRole("radio", { name: "Plum" }).check();
  await expect(avatar).toHaveAttribute("style", /--avatar-plum/);
  await expect.poll(() => text(served, "d1-e1")).toContain("tint: plum");
});

test("a further skill gives instructions and no access, by keyboard alone", async ({ page, served }) => {
  await openOrg(page, served);
  const sheet = await openCard(page, "d1-e1", "D1-E1");
  const reach = async () => [
    await region(sheet, "Tools & connectors").textContent(),
    await region(sheet, "What this seat can touch").textContent(),
  ];
  const before = await reach();
  await sheet.getByRole("button", { name: "Powers" }).focus();
  await page.keyboard.press("s");
  await expect(page.getByRole("combobox", { name: "Filter skills" })).toBeFocused();
  await page.keyboard.type("asking");
  await page.keyboard.press("Enter");
  const skills = region(sheet, "Skills");
  const card = skills.getByRole("listitem", { name: "asking" });
  await expect(card).toContainText("read_pdf_url not granted");
  await expect.poll(() => text(served, "d1-e1")).toMatch(/skills:\n\s+- structured-review\n\s+- asking\n/);
  expect(await reach()).toEqual(before);

  await card.getByRole("button", { name: "Detach asking" }).focus();
  await page.keyboard.press("Backspace");
  await expect(card).toHaveCount(0);
  await expect.poll(() => text(served, "d1-e1")).not.toContain("- asking");
  expect(await reach()).toEqual(before);
});

test("pasted links are one file in the drop folder", async ({ page, served }) => {
  await openOrg(page, served);
  const sheet = await openCard(page, "d2-e1", "D2-E1");
  const inbox = region(sheet, "Knowledge & inbox");
  const waiting = inbox.getByRole("list", { name: "Drop folders" });
  await expect(waiting).toContainText(/\d+ files? waiting/);
  const count = async () => Number(/(\d+) files? waiting/.exec((await waiting.textContent()) ?? "")?.[1]);
  const before = await count();
  await inbox.getByRole("button", { name: "Paste links…" }).click();
  await inbox
    .getByRole("textbox", { name: "Links, one a line" })
    .fill("https://a.unlisted.example/1\nhttps://a.unlisted.example/2\nhttps://b.unlisted.example/\n");
  await inbox.getByRole("button", { name: /^Put in / }).click();
  await expect(inbox).toContainText(/3 links saved as links-.*\.txt/);
  await expect(inbox).toContainText("Host not allowed: a.unlisted.example, b.unlisted.example");
  await expect.poll(count, { timeout: 10_000 }).toBe(before + 1);
});

test("a reference file is copied and kept; a link's host is allowed only by its confirmation", async ({
  page,
  served,
}) => {
  await openOrg(page, served);
  const sheet = await openCard(page, "d1-e1", "D1-E1");
  const knowledge = region(sheet, "Knowledge & inbox");
  await knowledge.getByRole("button", { name: /No reference files/ }).click();
  await knowledge
    .getByLabel("Add file…")
    .setInputFiles({ name: "guide.md", mimeType: "text/markdown", buffer: Buffer.from("Read this.\n") });
  const row = knowledge.getByRole("listitem", { name: "guide.md" });
  await expect(row).toContainText("Kept");
  const copies = () =>
    readdirSync(served.home, { recursive: true, encoding: "utf8" }).filter((f) =>
      f.endsWith(join("knowledge", "d1-e1", "guide.md")),
    );
  expect(copies()).toHaveLength(1);
  await row.getByRole("button", { name: "Remove guide.md" }).click();
  await row.getByRole("button", { name: "Take it off the list" }).click();
  await expect(row).toHaveCount(0);
  expect(copies(), "the copy stays").toHaveLength(1);

  await knowledge.getByRole("button", { name: "Add link…" }).click();
  await knowledge.getByRole("textbox", { name: "Title" }).fill("Unlisted");
  await knowledge.getByRole("textbox", { name: "Address" }).fill("https://unlisted.example/a");
  await knowledge.getByRole("button", { name: "Save link" }).click();
  await dialog(page).getByRole("button", { name: "Save link" }).click();
  const link = knowledge.getByRole("listitem", { name: "Unlisted" });
  await expect(link).toContainText("Host not allowed");
  await link.getByRole("button", { name: "Allow unlisted.example…" }).click();
  await keep(page, served, "d1-e1");
  const before = await entries(page, served);
  await link.getByRole("button", { name: "Allow unlisted.example…" }).click();
  await dialog(page).getByRole("button", { name: "Allow unlisted.example" }).click();
  await expect(link).not.toContainText("Host not allowed");
  expect(await entries(page, served)).toBe(before + 1);
});

test("the card and its panels have no axe violation in light and dark", async ({ page, served }) => {
  await openOrg(page, served);
  const sheet = await openCard(page, "d1-e1", "D1-E1");
  await chip(sheet, "Tables").click();
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    for (const panel of [null, "Web search", "Folder access"]) {
      if (panel !== null) await details(page, sheet, panel);
      const seen = await (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
      expect(
        seen.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`),
        `${colorScheme} ${panel}`,
      ).toEqual([]);
      if (panel !== null) await page.keyboard.press("Escape");
    }
  }
});
