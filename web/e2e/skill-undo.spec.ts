// Story 5.48 (EXPERIENCE "Undo toast", "Privilege-widening confirmation"; AD-15,
// AD-38; owner, 2026-12-30, DR-577): detaching a seat's only skill takes the
// tool that reads skill files away in one step, and Undo, by ⌘Z or by the
// toast, opens the confirmation before it gives it back. End to end on the
// test server `agentic-e2e`: no network, the Keychain is in memory.
import type { Locator, Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { axeFor } from "./axe";
import { expect, test } from "./server";

type Served = { origin: string; pairingCode: string; project: string; cliToken(): string };

const MOD = process.platform === "darwin" ? "Meta" : "Control";

test.use({ project: "card-seats", answers: {}, viewport: { width: 1440, height: 900 } });

/** Signs in and opens the card of D1-E1, whose one skill is `structured-review`. */
async function openCard(page: Page, served: Served): Promise<Locator> {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  // The sample grants tools, so it opens on the held page (5.20).
  await expect(page.getByRole("heading", { level: 1, name: "This project is held" })).toBeVisible();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();
  await page.evaluate(() => {
    window.location.hash = "seat=d1-e1";
  });
  const sheet = page.getByRole("dialog", { name: "D1-E1 seat sheet" });
  await expect(sheet.getByRole("button", { name: /^Model: / })).toBeVisible();
  await expect(skills(sheet)).toBeVisible();
  return sheet;
}

const skills = (sheet: Locator) => sheet.getByRole("region", { name: "Skills", exact: true });
const card = (sheet: Locator, name: string) => skills(sheet).getByRole("listitem", { name });
const file = (served: Served) => readFileSync(join(served.project, "seats", "d1-e1.md"), "utf8");
const review = (page: Page) => page.getByRole("dialog", { name: /^Review \d+ changes?$/ });
const status = (page: Page, words: RegExp) => page.getByRole("status").filter({ hasText: words });

async function entries(page: Page, served: Served): Promise<number> {
  const answer = await page.request.get(`${served.origin}/api/v1/config/history`, {
    headers: { "x-am-cli-token": served.cliToken() },
  });
  return ((await answer.json()) as { entries: unknown[] }).entries.length;
}

/** Detaches `name` in one step; the toast then offers Undo. */
async function detach(page: Page, sheet: Locator, name: string) {
  await card(sheet, name).getByRole("button", { name: `Detach ${name}` }).click();
  await expect(card(sheet, name)).toHaveCount(0);
  await expect(status(page, /^Changed /).getByRole("button", { name: "Undo" })).toBeVisible();
  await expect(review(page)).toHaveCount(0);
}

for (const by of ["⌘Z", "the toast"] as const) {
  test(`Undo by ${by} of detaching the only skill asks first, and Return keeps the access as it is`, async ({ page, served }) => {
    const sheet = await openCard(page, served);
    const attached = file(served);
    await detach(page, sheet, "structured-review");
    const detached = file(served);
    expect(detached).not.toBe(attached);
    const before = await entries(page, served);

    if (by === "⌘Z") await page.keyboard.press(`${MOD}+z`);
    else await status(page, /^Changed /).getByRole("button", { name: "Undo" }).click();
    await expect(review(page).getByRole("list", { name: "Changes" }).getByRole("listitem")).toHaveCount(1);
    await expect(review(page)).toContainText("read_skill_file");
    await expect(review(page).getByRole("button", { name: "Keep current access" })).toBeFocused();
    expect(file(served), "asking writes nothing").toBe(detached);
    await page.keyboard.press("Enter");
    await expect(review(page)).toHaveCount(0);
    expect(file(served)).toBe(detached);
    expect(await entries(page, served)).toBe(before);

    // The same edit is still the next one to undo.
    await page.keyboard.press(`${MOD}+z`);
    await expect(review(page)).toContainText("read_skill_file");
    await review(page).getByRole("button", { name: "Undo it" }).click();
    await expect(review(page)).toHaveCount(0);
    await expect(status(page, /^Undid /)).toBeVisible();
    await expect(card(sheet, "structured-review")).toBeVisible();
    expect(file(served)).toBe(attached);
    expect(await entries(page, served), "one History entry").toBe(before + 1);

    // Redo takes the tool away again, in one step.
    await page.keyboard.press(`${MOD}+Shift+z`);
    await expect(status(page, /^Put back /)).toBeVisible();
    await expect(review(page)).toHaveCount(0);
    await expect(card(sheet, "structured-review")).toHaveCount(0);
    expect(file(served)).toBe(detached);
  });
}

test("with another skill left, detaching one and its Undo ask nothing", async ({ page, served }) => {
  const sheet = await openCard(page, served);
  await skills(sheet).getByRole("button", { name: "Attach skill…" }).click();
  await page.getByRole("option", { name: /^asking/ }).click();
  await expect(card(sheet, "asking")).toBeVisible();
  const both = file(served);
  await detach(page, sheet, "asking");
  expect(file(served)).not.toBe(both);

  await page.keyboard.press(`${MOD}+z`);
  await expect(status(page, /^Undid /)).toBeVisible();
  await expect(review(page)).toHaveCount(0);
  await expect(card(sheet, "asking")).toBeVisible();
  expect(file(served)).toBe(both);
});

// Story 5.57 (register DR-612): the caption says what a first skill gives.
// 1024×700 is the minimum window (DESIGN.md, Layout).
test.describe("in the smallest window", () => {
  test.use({ viewport: { width: 1024, height: 700 } });

  test("the Skills caption fits the card in light and dark, with no axe violation", async ({ page, served }) => {
    const sheet = await openCard(page, served);
    const caption = skills(sheet).getByText(
      "A skill adds instructions. The first one also lets this seat read the skill's own files.",
      { exact: true },
    );
    await expect(caption).toBeVisible();
    await expect(skills(sheet)).not.toContainText("never access");
    for (const colorScheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
      await caption.scrollIntoViewIfNeeded();
      await expect(caption).toBeInViewport({ ratio: 1 });
      const cut = await caption.evaluate((el) => {
        const text = document.createRange();
        text.selectNodeContents(el);
        const words = text.getBoundingClientRect();
        const card = el.closest("[role=dialog]")!.getBoundingClientRect();
        // A pixel either way is rounding.
        return (
          words.left < card.left - 1 ||
          words.right > card.right + 1 ||
          el.scrollWidth > el.clientWidth + 1 ||
          el.scrollHeight > el.clientHeight + 1
        );
      });
      expect(cut, `${colorScheme}: the caption is cut`).toBe(false);
      const seen = await (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
      expect(
        seen.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`),
        colorScheme,
      ).toEqual([]);
    }
  });
});
