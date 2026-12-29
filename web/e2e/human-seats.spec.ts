// Story 5.8 (R7, R8; key-org.html §1, key-seat-sheet.html §1 Also receives):
// the owner's hats, CEO goals and guidance notes, end to end on a real
// `agentic serve`. Company A shows one card for each hat with a live fact; a
// goal and a 30-day note set in their sheets show on the card, on the team
// and under each seat's Also receives, save as config edits with Undo and
// History, and keep what was typed when the file changed outside the app.
// The server's clock cannot be moved from here: expiry is proved on FakeClock
// in crates/am-app/tests/direction.rs.
import type { APIRequestContext, Locator, Page } from "@playwright/test";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { expect, test } from "./server";

const COMPANY_A = "templates/samples/company-a";
const MOD = process.platform === "darwin" ? "Meta" : "Control";
const GOAL = "Deliver Report R1 every week with every finding traceable.";
const NOTE = "State confidence for every finding";

async function openOrg(page: Page, served: { origin: string; pairingCode: string }) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  // A project that grants something opens on the held page first (5.20).
  if (await page.getByRole("heading", { level: 1, name: "This project is held" }).isVisible()) {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  }
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();
}

const treeItem = (page: Page, name: RegExp) => page.getByRole("tree", { name: "Org chart" }).getByRole("treeitem", { name });
/** The tree item of the owner's card for `hat`. */
const hat = (page: Page, name: string) => treeItem(page, new RegExp(`^\\w+, Human seat, you, ${name}(,|$)`));
/** What the eye reads on the card of node `id`. */
const card = (page: Page, id: string) => page.locator(`[data-card-id="${id}"]`);
const company = (project: string) => readFileSync(join(project, "company.yaml"), "utf8");

const goalSheet = (page: Page) => page.getByRole("dialog", { name: /goal/i });
const noteSheet = (page: Page) => page.getByRole("dialog", { name: /guidance/i });
const goalText = (sheet: Locator) => sheet.getByRole("textbox", { name: /^Goal/ });
const noteText = (sheet: Locator) => sheet.getByRole("textbox", { name: /^Note/ });
const save = (sheet: Locator) => sheet.getByRole("button", { name: "Save", exact: true });

async function openSheet(page: Page, name: string, sheet: Locator) {
  await hat(page, name).focus();
  await page.keyboard.press("Enter");
  await expect(sheet).toBeVisible();
  return sheet;
}

/** Leaves the sheet by Esc. */
async function leave(page: Page, sheet: Locator) {
  await page.keyboard.press("Escape");
  await expect(sheet).toBeHidden();
}

async function setGoal(page: Page, text: string) {
  const sheet = await openSheet(page, "CEO", goalSheet(page));
  await goalText(sheet).fill(text);
  await sheet.getByRole("combobox", { name: /^Period/ }).selectOption("quarter");
  await save(sheet).click();
  await expect(page.getByRole("status").filter({ hasText: /Changed Goal G\d+\./ })).toBeVisible();
  await leave(page, sheet);
}

/** Sets a 30-day note on the team or seat drawn as `scope`. */
async function setNote(page: Page, text: string, scope: string) {
  const sheet = await openSheet(page, "Vision Creator", noteSheet(page));
  await noteText(sheet).fill(text);
  await sheet.getByRole("combobox", { name: /^For/ }).selectOption({ label: scope });
  await sheet.getByRole("spinbutton", { name: /days/i }).fill("30");
  await save(sheet).click();
  await expect(page.getByRole("status").filter({ hasText: /Changed Note N\d+\./ })).toBeVisible();
  await leave(page, sheet);
}

async function companyHistory(request: APIRequestContext, served: { origin: string; cliToken(): string }) {
  const r = await request.get(`${served.origin}/api/v1/config/history`, { headers: { "x-am-cli-token": served.cliToken() } });
  expect(r.status()).toBe(200);
  type Entry = { who: string; kind: string; file: string; diff: { text: string } };
  return ((await r.json()) as { entries: Entry[] }).entries.filter((e) => e.file === "company.yaml");
}

test.describe("Company A", () => {
  test.use({ project: COMPANY_A });

  test("collapsed, each hat is one card side by side with You, its chip and a live fact", async ({ page, served }) => {
    await openOrg(page, served);
    await expect(page.getByRole("tree", { name: "Org chart" }).locator("[aria-expanded='true']")).toHaveCount(0);
    const boxes = [];
    for (const [id, name, fact] of [
      ["seat:owner", "CEO", "No goal yet"],
      ["seat:owner/hat:vision-creator", "Vision Creator", "No guidance notes"],
      ["seat:owner/hat:reviewer", "Reviewer", "Nothing to review yet"],
      ["seat:owner/hat:developer", "Developer", "No proposals waiting"],
    ] as const) {
      await expect(card(page, id)).toHaveCount(1);
      await expect(card(page, id).getByText("You", { exact: true })).toBeVisible();
      await expect(card(page, id).getByText(name, { exact: true })).toBeVisible();
      await expect(card(page, id)).toContainText(fact);
      await expect(hat(page, name)).toHaveCount(1);
      await expect(hat(page, name)).toHaveAccessibleName(`Owner, Human seat, you, ${name}, ${fact}`);
      const box = await card(page, id).boundingBox();
      expect(box, id).not.toBeNull();
      boxes.push(box!);
    }
    for (const [i, box] of boxes.slice(1).entries()) {
      const before = boxes[i]!;
      expect(box.y, "one row").toBeCloseTo(before.y, 0);
      expect(box.x, "no card covers the one before it").toBeGreaterThanOrEqual(before.x + before.width);
    }
  });

  test("the arrows walk the hats as siblings, and Down from any of them goes to the first one's teams", async ({ page, served }) => {
    await openOrg(page, served);
    await hat(page, "CEO").focus();
    for (const name of ["Vision Creator", "Reviewer", "Developer"]) {
      await page.keyboard.press("ArrowRight");
      await expect(hat(page, name)).toBeFocused();
      await page.keyboard.press("ArrowDown");
      await expect(treeItem(page, /^Department 1/)).toBeFocused();
      await page.keyboard.press("ArrowUp");
      await expect(hat(page, "CEO")).toBeFocused();
      await hat(page, name).focus();
    }
  });

  test("a goal and a 30-day note on a team show on the CEO card, the team and each seat below", async ({ page, request, served }) => {
    await openOrg(page, served);
    await setGoal(page, GOAL);
    await expect(card(page, "seat:owner")).toContainText("Goal G1 · this quarter");
    await expect(hat(page, "CEO")).toHaveAccessibleName(`Owner, Human seat, you, CEO, Goal G1 · this quarter: ${GOAL}`);

    await setNote(page, NOTE, "Department 1");
    await expect(card(page, "seat:owner/hat:vision-creator")).toContainText("1 guidance note");
    await expect(card(page, "team:d1")).toContainText(`◇ ${NOTE} · 30 days left`);
    await expect(treeItem(page, /^Department 1/)).toHaveAccessibleName(new RegExp(`${NOTE}.*30 days left$`));
    await expect(card(page, "team:d2")).not.toContainText("◇");

    const entries = await companyHistory(request, served);
    expect(entries.slice(0, 2).map((e) => [e.who, e.kind])).toEqual([
      ["You", "edit"],
      ["You", "edit"],
    ]);
    expect(entries[0]!.diff.text).toContain(NOTE);
    expect(entries[1]!.diff.text).toContain(GOAL);

    // Expanded, the team shows the pill and its name still ends with the note.
    await page.getByRole("button", { name: "Seats" }).click();
    await expect(card(page, "team:d1")).toContainText("◇ Note N1 · 30 days left");
    await expect(treeItem(page, /^Department 1/)).toHaveAccessibleName(new RegExp(`${NOTE}.*30 days left$`));
    for (const name of ["D1-Head", "D1-E1", "D1-E2", "D1-E3"]) {
      await treeItem(page, new RegExp(`^${name},`)).focus();
      await page.keyboard.press("Enter");
      const sheet = page.getByRole("dialog", { name: `${name} seat sheet` });
      const received = sheet.getByRole("list", { name: "Also receives" });
      await expect(received).toContainText("CEO goal G1");
      await expect(received).toContainText(GOAL);
      await expect(received).toContainText("Guidance N1 (30 days left)");
      await expect(received).toContainText(NOTE);
      await leave(page, sheet);
    }
    await treeItem(page, /^D2-E1,/).focus();
    await page.keyboard.press("Enter");
    const other = page.getByRole("dialog", { name: "D2-E1 seat sheet" });
    await expect(other.getByRole("list", { name: "Also receives" })).toContainText("CEO goal G1");
    await expect(other.getByRole("list", { name: "Also receives" })).not.toContainText("Guidance");
  });

  test("the toast's Undo and ⌘Z give company.yaml its old bytes back and the card its old fact", async ({ page, served }) => {
    await openOrg(page, served);
    const original = company(served.project);
    await setGoal(page, GOAL);
    expect(company(served.project)).toContain(GOAL);
    await page.getByRole("status").getByRole("button", { name: "Undo" }).click();
    await expect.poll(() => company(served.project)).toBe(original);
    await expect(card(page, "seat:owner")).toContainText("No goal yet");

    await setNote(page, NOTE, "Department 2");
    await expect(card(page, "team:d2")).toContainText("◇");
    await page.keyboard.press(`${MOD}+z`);
    await expect.poll(() => company(served.project)).toBe(original);
    await expect(card(page, "team:d2")).not.toContainText("◇");
    await expect(card(page, "seat:owner/hat:vision-creator")).toContainText("No guidance notes");
  });

  test("two goals are counted, and one is changed and removed from the sheet", async ({ page, served }) => {
    await openOrg(page, served);
    await setGoal(page, GOAL);
    await setGoal(page, "Answer every question within a day.");
    await expect(card(page, "seat:owner")).toContainText("2 goals");

    const sheet = await openSheet(page, "CEO", goalSheet(page));
    await sheet.getByRole("button", { name: /^Edit.*G2/ }).click();
    await expect(goalText(sheet)).toHaveValue("Answer every question within a day.");
    await goalText(sheet).fill("Answer every question within an hour.");
    await save(sheet).click();
    await expect.poll(() => company(served.project)).toContain("within an hour.");
    expect(company(served.project)).not.toContain("within a day.");

    await sheet.getByRole("button", { name: /^Remove.*G2/ }).click();
    await expect.poll(() => company(served.project)).not.toContain("within an hour.");
    await leave(page, sheet);
    await expect(card(page, "seat:owner")).toContainText("Goal G1 · this quarter");
  });

  // Story 5.36 (DR-491 2): CI runs this in Chromium, WebKit, Firefox and Edge.
  test("Cancel edit leaves no half-typed date or number behind", async ({ page, served }) => {
    await openOrg(page, served);
    await setGoal(page, GOAL);
    await setNote(page, NOTE, "Department 1");
    for (const [name, sheet, edit, field] of [
      ["CEO", goalSheet(page), /^Edit.*G1/, (s: Locator) => s.getByLabel("Ends")],
      ["Vision Creator", noteSheet(page), /^Edit.*N1/, (s: Locator) => s.getByRole("spinbutton", { name: /days/i })],
    ] as const) {
      const open = await openSheet(page, name, sheet);
      await open.getByRole("button", { name: edit }).click();
      const control = field(open);
      await control.click();
      // A date takes its first segment and a number its "e", and neither reads as a value.
      await page.keyboard.type(name === "CEO" ? "2" : "e");
      expect(await control.evaluate((el: HTMLInputElement) => el.validity.badInput || el.value !== ""), `${name}: typed`).toBe(true);
      await open.getByRole("button", { name: "Cancel edit" }).click();
      await expect(field(open)).toHaveValue("");
      expect(await field(open).evaluate((el: HTMLInputElement) => el.validity.badInput), `${name}: after Cancel edit`).toBe(false);
      await leave(page, open);
    }
  });

  test("the Reviewer and Developer cards count the open Inbox items, and say their page is not built yet", async ({ page, served }) => {
    const item = (id: string, kind: string, status = "open") => ({
      id,
      kind,
      status,
      runId: "run-1",
      stepRunId: "step-1",
      taint: false,
      title: "Words",
      body: "Words",
      createdAt: "2026-12-28T09:00:00.000Z",
      maxReturns: null,
      decision: null,
      resolvedBy: null,
      resolvedAt: null,
      choices: [],
      choice: null,
      closed: null,
    });
    await page.route("**/api/v1/inbox", (route) =>
      route.fulfill({
        json: [item("i1", "review"), item("i2", "review"), item("i3", "proposal"), item("i4", "question"), item("i5", "review", "resolved")],
      }),
    );
    await openOrg(page, served);
    await expect(card(page, "seat:owner/hat:reviewer")).toContainText("2 to review");
    await expect(card(page, "seat:owner/hat:developer")).toContainText("1 proposal waiting");
    await expect(hat(page, "Reviewer")).toHaveAccessibleName("Owner, Human seat, you, Reviewer, 2 to review");
    for (const name of ["Reviewer", "Developer"]) {
      await hat(page, name).focus();
      await page.keyboard.press("Enter");
      await expect(page.locator(".org-hint")).toContainText(/page opens here once it is built/);
      await expect(page.getByRole("dialog")).toHaveCount(0);
    }
  });

  test("with the keyboard alone: Return opens the sheet, Save saves, and Esc goes back to the card", async ({ page, served }) => {
    await openOrg(page, served);
    /** Tab, from where the focus is, until `to` has it. */
    const tabTo = async (to: Locator) => {
      for (let i = 0; i < 30; i += 1) {
        if (await to.evaluate((el) => el === document.activeElement)) return;
        await page.keyboard.press("Tab");
      }
      await expect(to).toBeFocused();
    };
    for (const [name, sheet, field, text] of [
      ["CEO", goalSheet(page), goalText(goalSheet(page)), GOAL],
      ["Vision Creator", noteSheet(page), noteText(noteSheet(page)), NOTE],
    ] as const) {
      await openSheet(page, name, sheet);
      await tabTo(field);
      await page.keyboard.type(text);
      if (name === "Vision Creator") {
        const scope = sheet.getByRole("combobox", { name: /^For/ });
        await tabTo(scope);
        await page.keyboard.type("Department 1");
        await expect(scope.locator("option:checked")).toHaveText("Department 1");
      }
      await tabTo(save(sheet));
      await page.keyboard.press("Enter");
      await expect.poll(() => company(served.project)).toContain(text);
      const saved = company(served.project);
      await leave(page, sheet);
      await expect(hat(page, name)).toBeFocused();
      expect(company(served.project), "Esc after Save writes nothing more").toBe(saved);
    }
  });

  test("Esc saves a complete entry and closes, and an untouched sheet writes nothing", async ({ page, served }) => {
    await openOrg(page, served);
    const original = company(served.project);
    await leave(page, await openSheet(page, "CEO", goalSheet(page)));
    expect(company(served.project)).toBe(original);

    const sheet = await openSheet(page, "CEO", goalSheet(page));
    await goalText(sheet).fill(GOAL);
    await leave(page, sheet);
    await expect.poll(() => company(served.project)).toContain(GOAL);
    await expect(hat(page, "CEO")).toBeFocused();
  });

  test("a company.yaml changed outside the app refuses the save and keeps the typed text in the sheet", async ({ page, served }) => {
    await openOrg(page, served);
    const sheets = [
      ["CEO", goalSheet(page), goalText(goalSheet(page)), GOAL],
      ["Vision Creator", noteSheet(page), noteText(noteSheet(page)), NOTE],
    ] as const;
    const theirs = company(served.project).replace("name: Department 2", "name: Department Two");
    for (const [name, sheet, field, text] of sheets) {
      await openSheet(page, name, sheet);
      await field.fill(text);
      if (name === "Vision Creator") {
        await sheet.getByRole("combobox", { name: /^For/ }).selectOption({ label: "Department 1" });
      }
      writeFileSync(join(served.project, "company.yaml"), theirs);
      await save(sheet).click();
      await expect(sheet.getByRole("alert")).toContainText("changed outside the app");
      await expect(field).toHaveValue(text);
      // Esc tries again and is refused: the sheet stays, with the text.
      await page.keyboard.press("Escape");
      await expect(sheet.getByRole("alert")).toContainText("changed outside the app");
      await expect(field).toHaveValue(text);
      expect(company(served.project)).toBe(theirs);
      // Emptied, there is nothing to save and it closes.
      await field.fill("");
      await field.focus();
      await leave(page, sheet);
    }
  });

  test("both sheets lead to the owner's own seat sheet", async ({ page, served }) => {
    await openOrg(page, served);
    for (const [name, sheet] of [
      ["CEO", goalSheet(page)],
      ["Vision Creator", noteSheet(page)],
    ] as const) {
      await openSheet(page, name, sheet);
      const named = { name: /seat sheet/i };
      await sheet.getByRole("button", named).or(sheet.getByRole("link", named)).click();
      const seat = page.getByRole("dialog", { name: "Owner seat sheet" });
      await expect(seat).toBeVisible();
      await expect(sheet).toBeHidden();
      await leave(page, seat);
    }
  });

  test("goal and note text is drawn as the plain text it is", async ({ page, served }) => {
    await openOrg(page, served);
    const markup = "<b>Bold</b> **words**";
    await setGoal(page, markup);
    await setNote(page, markup, "Department 1");
    await expect(card(page, "team:d1")).toContainText(`◇ ${markup} · 30 days left`);
    await expect(card(page, "team:d1").locator("b, strong")).toHaveCount(0);
    await expect(hat(page, "CEO")).toHaveAccessibleName(`Owner, Human seat, you, CEO, Goal G1 · this quarter: ${markup}`);
  });

  test("the chart with a goal and a note and both sheets are axe clean in light and dark", async ({ page, served }) => {
    await openOrg(page, served);
    await setGoal(page, GOAL);
    await setNote(page, NOTE, "Department 1");
    const clean = async (what: string) => {
      for (const scheme of ["light", "dark"] as const) {
        await page.emulateMedia({ colorScheme: scheme });
        const { violations } = await (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
        expect(violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`), `${what} ${scheme}`).toEqual([]);
      }
    };
    await clean("teams");
    await page.getByRole("button", { name: "Seats" }).click();
    await clean("seats");
    const goals = await openSheet(page, "CEO", goalSheet(page));
    await clean("goal sheet");
    await leave(page, goals);
    await openSheet(page, "Vision Creator", noteSheet(page));
    await clean("guidance sheet");
  });

  test("under reduced motion nothing new moves", async ({ page, served }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await openOrg(page, served);
    const moving = () =>
      page.evaluate(() => document.getAnimations().filter((a) => a.playState === "running" && a.effect?.getTiming().duration !== 0).length);
    await setGoal(page, GOAL);
    await setNote(page, NOTE, "Department 1");
    expect(await moving(), "the chart").toBe(0);
    for (const [name, sheet] of [
      ["CEO", goalSheet(page)],
      ["Vision Creator", noteSheet(page)],
    ] as const) {
      await openSheet(page, name, sheet);
      expect(await moving(), name).toBe(0);
      await leave(page, sheet);
    }
  });
});

test.describe("a hat of the project's own", () => {
  test.use({ project: "hat-seats" });

  test("has a chip and no fact, and Return opens the seat sheet", async ({ page, served }) => {
    await openOrg(page, served);
    await expect(treeItem(page, /^Boss,/)).toHaveCount(2);
    await expect(card(page, "seat:boss/hat:chair")).toContainText("Chair");
    await expect(hat(page, "Chair")).toHaveAccessibleName("Boss, Human seat, you, Chair");
    await hat(page, "Chair").focus();
    await page.keyboard.press("Enter");
    const sheet = page.getByRole("dialog", { name: "Boss seat sheet" });
    await expect(sheet).toBeVisible();
    await leave(page, sheet);
    await expect(hat(page, "Chair")).toBeFocused();
  });
});

// Owner, 2026-12-28: a hat names its seat.
test.describe("two people", () => {
  test.use({ project: "two-people" });

  test("each hat shows on the seat that wears it, and on no other", async ({ page, served }) => {
    await openOrg(page, served);
    await expect(treeItem(page, /^Boss,/)).toHaveCount(1);
    await expect(treeItem(page, /^Boss,/)).toHaveAccessibleName("Boss, Human seat, you, CEO, No goal yet");
    await expect(treeItem(page, /^Deputy,/)).toHaveCount(1);
    await expect(treeItem(page, /^Deputy,/)).toHaveAccessibleName("Deputy, Human seat, you, Chair");
    // The third hat names no seat, so it is on nobody's card.
    await expect(page.getByText("Scribe")).toHaveCount(0);
  });
});

test.describe("no hats declared", () => {
  test.use({ project: "thirty-seats" });

  // Held already before story 5.8: it stays so.
  test("the person has one card with no chip, and Return opens the seat sheet", async ({ page, served }) => {
    await openOrg(page, served);
    const boss = treeItem(page, /^Boss,/);
    await expect(boss).toHaveCount(1);
    await expect(boss).toHaveAccessibleName("Boss, Human seat, you");
    await expect(page.locator('[data-card-id^="seat:boss"]')).toHaveCount(1);
    await boss.focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("dialog", { name: "Boss seat sheet" })).toBeVisible();
  });
});
