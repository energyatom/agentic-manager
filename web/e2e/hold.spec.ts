// Story 5.20: the two-step privilege-widening confirmation dialog and the
// held-project page, end to end on a real `agentic serve` (AD-15, AD-16).
// Keyboard only: every step below is a key press; the mouse is not used.
import AxeBuilder from "@axe-core/playwright";
import type { APIRequestContext, Locator, Page } from "@playwright/test";
import { expect, type Served, test } from "./server";

const TOKEN = /^[0-9a-f]{64}$/;
const WELL_LABEL = "⚠ Untrusted · from the project's files";

/** Signs in with the pairing code by keyboard. */
async function signIn(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").focus();
  await page.keyboard.type(served.pairingCode);
  await page.keyboard.press("Enter");
}

/** Presses Tab until `target` has focus (keyboard only). */
async function tabTo(page: Page, target: Locator) {
  for (let i = 0; i < 40; i += 1) {
    if (await target.evaluate((el) => el === document.activeElement)) return;
    await page.keyboard.press("Tab");
  }
  throw new Error("Tab never reached the target");
}

/** axe finds no violation, in light and in dark. */
async function axeClean(page: Page, scope?: string) {
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    const builder = new AxeBuilder({ page });
    const result = await (scope ? builder.include(scope) : builder).analyze();
    expect(result.violations, `${colorScheme}: ${JSON.stringify(result.violations, null, 1)}`).toEqual([]);
  }
  await page.emulateMedia({ colorScheme: "light" });
}

/** `GET /api/v1/config/hold` as the CLI asks it. */
async function hold(request: APIRequestContext, served: Served) {
  const r = await request.get(`${served.origin}/api/v1/config/hold`, {
    headers: { "x-am-cli-token": served.cliToken() },
  });
  expect(r.status()).toBe(200);
  return (await r.json()) as { held: boolean; firstLoad: boolean; widenings: Array<{ text: string }>; words: string };
}

/** The runs the server knows, as the CLI asks them. */
async function runs(request: APIRequestContext, served: Served) {
  const r = await request.get(`${served.origin}/api/v1/runs`, { headers: { "x-am-cli-token": served.cliToken() } });
  expect(r.status()).toBe(200);
  const body = (await r.json()) as unknown;
  return Array.isArray(body) ? body : ((body as { runs?: unknown[] }).runs ?? []);
}

/** Every confirm token the page's own WebSocket received, and every confirm call it sent. */
function watchConfirm(page: Page) {
  const tokens: string[] = [];
  const confirmBodies: string[] = [];
  page.on("websocket", (ws) => {
    ws.on("framereceived", ({ payload }) => {
      const frame = JSON.parse(String(payload)) as { kind?: string; data?: { token?: string } };
      if (frame.kind === "confirm.token" && frame.data?.token) tokens.push(frame.data.token);
    });
  });
  page.on("request", (r) => {
    if (r.url().endsWith("/api/v1/config/reload")) confirmBodies.push(r.postData() ?? "");
  });
  const consoleLines: string[] = [];
  page.on("console", (m) => consoleLines.push(m.text()));
  return { tokens, confirmBodies, consoleLines };
}

test.describe("a project held for a widening seat file", () => {
  test.use({ project: "valid-ui-held-three" });

  test("the hold flow: opens on the held page; Return keeps current access; the named button confirms with the token", async ({
    page,
    served,
    request,
  }) => {
    const seen = watchConfirm(page);
    const before = await hold(request, served);
    expect(before.held).toBe(true);
    expect(before.widenings).toHaveLength(3);
    // Story 4.55: the hold's words name the button the dialog shows below.
    expect(before.words).toContain("Review it in the app (Reload) before anything runs: click 'Yes, apply all 3'");

    await signIn(page, served);

    // The shell opens the held page first, listing each widening by its sentence.
    await expect(page).toHaveURL(`${served.origin}/hold`);
    await expect(page.getByRole("heading", { level: 1, name: "This project is held" })).toBeVisible();
    const listed = page.getByRole("list", { name: "What it grants" }).getByRole("listitem");
    await expect(listed).toHaveText(before.widenings.map((w) => w.text));
    // Security review round 1, M1: the sentences come from the project's
    // files (untrusted), so they sit in the untrusted well, apart from the
    // page's own words.
    const pageWell = page.getByRole("group", { name: WELL_LABEL });
    await expect(pageWell).toBeVisible();
    await expect(pageWell.getByText(WELL_LABEL)).toBeVisible();
    await expect(pageWell.getByRole("listitem")).toHaveText(before.widenings.map((w) => w.text));
    await expect(pageWell.getByRole("heading")).toHaveCount(0);
    await expect(pageWell).not.toContainText("Nothing runs");
    // No banner on the held page itself.
    await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
    // (Its axe checks are the three tests below: the flow carries no axe
    // call, so a crash here would be the page's own, owner 2026-12-21.)

    // One button for the batch; Return on it opens one dialog listing each.
    const review = page.getByRole("button", { name: "Review 3 changes…" });
    await expect(review).toHaveCount(1);
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Review 3 changes" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("listitem")).toHaveText(before.widenings.map((w) => w.text));
    await expect(dialog.getByRole("group", { name: WELL_LABEL }).getByRole("listitem")).toHaveText(
      before.widenings.map((w) => w.text),
    );
    await expect(dialog.getByText("The list changed since this page loaded")).toHaveCount(0);
    const keep = dialog.getByRole("button", { name: "Keep current access" });
    await expect(keep).toBeFocused();
    await expect(dialog.getByRole("button", { name: "Yes, apply all 3" })).toBeVisible();
    await expect.poll(() => seen.tokens.length).toBe(1);

    // Return keeps current access: nothing sent, still held, zero runs.
    await page.keyboard.press("Enter");
    await expect(dialog).toBeHidden();
    await expect(page.getByRole("status")).toContainText("Nothing changed");
    expect(seen.confirmBodies.map((b) => JSON.parse(b || "{}"))).toEqual([{}]);
    expect((await hold(request, served)).held).toBe(true);
    expect(await runs(request, served)).toEqual([]);

    // Escape keeps current access too.
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await expect(keep).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    expect(seen.confirmBodies.map((b) => JSON.parse(b || "{}"))).toEqual([{}, {}]);
    expect((await hold(request, served)).held).toBe(true);

    // The named widening button confirms it, with this dialog's token only.
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await expect.poll(() => seen.tokens.length).toBe(3);
    const yes = dialog.getByRole("button", { name: "Yes, apply all 3" });
    await tabTo(page, yes);
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(`${served.origin}/`);
    await expect(page.getByRole("navigation", { name: "Breadcrumb" })).toContainText("Org");
    await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
    expect((await hold(request, served)).held).toBe(false);

    const sent = seen.confirmBodies.map((b) => JSON.parse(b || "{}") as { confirmToken?: string });
    expect(sent).toHaveLength(4);
    expect(sent[3]).toEqual({ confirmToken: seen.tokens[2] });
    expect(seen.tokens[2]).toMatch(TOKEN);
    // The token was held in memory only: never in storage, the address or the console.
    const stored = await page.evaluate(() => JSON.stringify([{ ...localStorage }, { ...sessionStorage }, document.cookie]));
    for (const token of seen.tokens) {
      expect(stored).not.toContain(token);
      expect(page.url()).not.toContain(token);
      expect(seen.consoleLines.join("\n")).not.toContain(token);
    }
  });

  // The held page's and the dialog's axe checks, split from the flow above
  // (owner, 2026-12-21: find whether the page or axe crashed Firefox).
  test("axe: the held page's own content (main) is clean in light and dark", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page).toHaveURL(`${served.origin}/hold`);
    await expect(page.getByRole("group", { name: WELL_LABEL })).toBeVisible();
    await axeClean(page, "main");
  });

  test("axe: the whole held page is clean in light and dark", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page).toHaveURL(`${served.origin}/hold`);
    await expect(page.getByRole("group", { name: WELL_LABEL })).toBeVisible();
    await axeClean(page);
  });

  test("axe: the confirmation dialog, open, is clean in light and dark", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page).toHaveURL(`${served.origin}/hold`);
    const review = page.getByRole("button", { name: "Review 3 changes…" });
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Review 3 changes" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Keep current access" })).toBeFocused();
    await axeClean(page, "dialog");
  });

  // The CLI token and a wrong token are refused by the API (403). With the
  // token taken out, the server reads the call as a new call 1 and answers
  // 202 with nothing written; what this asserts there is the page's own
  // words for that answer, not an API 4xx (security review round 1, L3).
  test("the API refuses the CLI token and a wrong token; a confirm with no token writes nothing and the page says so", async ({
    page,
    served,
    request,
  }) => {
    // The CLI token is not a person at the window: the Reload route is UI class.
    const cli = await request.post(`${served.origin}/api/v1/config/reload`, {
      headers: { "x-am-cli-token": served.cliToken(), "content-type": "application/json" },
      data: { confirmToken: "ab".repeat(32) },
    });
    expect(cli.status()).toBe(403);
    expect(((await cli.json()) as { code: string }).code).toBe("ui-class-only");
    expect((await hold(request, served)).held).toBe(true);

    await signIn(page, served);
    await expect(page).toHaveURL(`${served.origin}/hold`);
    const review = page.getByRole("button", { name: "Review 3 changes…" });
    const dialog = page.getByRole("dialog", { name: "Review 3 changes" });
    const yes = dialog.getByRole("button", { name: "Yes, apply all 3" });

    // The page's own confirm, with its token taken out: the server answers
    // 202 (a new call 1, nothing written) and the page says it was not confirmed.
    await page.route("**/api/v1/config/reload", async (route) => {
      const body = JSON.parse(route.request().postData() || "{}") as { confirmToken?: string };
      if (body.confirmToken === undefined) return route.continue();
      await route.continue({ postData: "{}" });
    });
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await tabTo(page, yes);
    await page.keyboard.press("Enter");
    await expect(page.getByRole("alert")).toContainText("was not confirmed");
    expect((await hold(request, served)).held).toBe(true);
    await page.unroute("**/api/v1/config/reload");

    // A wrong token: refused in the server's own words, nothing written.
    await page.route("**/api/v1/config/reload", async (route) => {
      const body = JSON.parse(route.request().postData() || "{}") as { confirmToken?: string };
      if (body.confirmToken === undefined) return route.continue();
      await route.continue({ postData: JSON.stringify({ confirmToken: "cd".repeat(32) }) });
    });
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await tabTo(page, yes);
    await page.keyboard.press("Enter");
    await expect(page.getByRole("alert")).toContainText("This confirmation is not valid");
    expect((await hold(request, served)).held).toBe(true);
    expect(await runs(request, served)).toEqual([]);
  });

  test("the banner shows on the other routes while the hold lasts", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page).toHaveURL(`${served.origin}/hold`);
    const org = page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" });
    await tabTo(page, org);
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(`${served.origin}/`);
    const banner = page.getByRole("region", { name: "Project hold" });
    await expect(banner).toContainText("Nothing runs until it is confirmed");
    await expect(banner).not.toContainText("not built yet");
    await expect(banner.getByRole("button")).toHaveCount(0);
    await axeClean(page);
    // The banner leads back to the held page (still signed in).
    await tabTo(page, banner.getByRole("link", { name: "Review 3 changes…" }));
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(`${served.origin}/hold`);
    await expect(page.getByRole("heading", { level: 1, name: "This project is held" })).toBeVisible();
  });
});

// Security review round 1, M2 (story 4.18c): a Source set to `cleanup:
// delete` is confirmed only with its id typed by the person; the page shows
// the warning, keeps the widening button off until the id matches, and
// sends the typed id with the token.
test.describe("a project held for a Source that deletes dropped files", () => {
  test.use({ project: "valid-ui-held-delete" });

  test("the warning shows, the id must be typed, and only then the confirm takes it in", async ({
    page,
    served,
    request,
  }) => {
    const seen = watchConfirm(page);
    const before = await hold(request, served);
    expect(before.held).toBe(true);
    expect(before.widenings.some((w) => w.text.includes("drops") && w.text.includes("delete"))).toBe(true);
    const count = before.widenings.length;
    const reviewName = count === 1 ? "Review 1 change…" : `Review ${count} changes…`;
    const yesName = count === 1 ? "Yes, allow this access" : `Yes, apply all ${count}`;

    await signIn(page, served);
    await expect(page).toHaveURL(`${served.origin}/hold`);
    const review = page.getByRole("button", { name: reviewName });
    const dialog = page.getByRole("dialog");
    const yes = dialog.getByRole("button", { name: yesName });
    const field = dialog.getByLabel("Type drops to confirm");

    await tabTo(page, review);
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("Deleting dropped files cannot be undone.", { exact: false }).first()).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Keep current access" })).toBeFocused();
    await expect(field).toHaveValue("");
    await expect(yes).toBeDisabled();
    await axeClean(page, "dialog");

    // Not typed, or typed wrong: the widening button stays off.
    await tabTo(page, field);
    await page.keyboard.type("drop");
    await expect(yes).toBeDisabled();
    // Return in the field keeps current access (Keep is the default).
    await page.keyboard.press("Enter");
    await expect(dialog).toBeHidden();
    expect((await hold(request, served)).held).toBe(true);

    // Typed, but the id taken out of the confirm: the API refuses it (422)
    // in its own words, and nothing is written.
    await page.route("**/api/v1/config/reload", async (route) => {
      const body = JSON.parse(route.request().postData() || "{}") as { confirmToken?: string };
      if (body.confirmToken === undefined) return route.continue();
      await route.continue({ postData: JSON.stringify({ confirmToken: body.confirmToken }) });
    });
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await tabTo(page, field);
    await page.keyboard.type("drops");
    await expect(yes).toBeEnabled();
    await tabTo(page, yes);
    await page.keyboard.press("Enter");
    await expect(page.getByRole("alert")).toContainText("confirmed only with that Source id typed");
    expect((await hold(request, served)).held).toBe(true);
    await page.unroute("**/api/v1/config/reload");

    // Typed and sent: taken in, the hold clears.
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    await expect(dialog).toBeVisible();
    await expect(field).toHaveValue("");
    await tabTo(page, field);
    await page.keyboard.type("drops");
    await tabTo(page, yes);
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(`${served.origin}/`);
    expect((await hold(request, served)).held).toBe(false);
    const last = JSON.parse(seen.confirmBodies.at(-1) ?? "{}") as { confirmToken?: string; typedSourceIds?: string[] };
    expect(last.typedSourceIds).toEqual(["drops"]);
    expect(last.confirmToken).toMatch(TOKEN);
  });
});

test("a project with no hold opens on Org and shows no banner", async ({ page, served, request }) => {
  expect((await hold(request, served)).held).toBe(false);
  await signIn(page, served);
  await expect(page.locator("[data-slot='company-name']")).toHaveText("Example Project");
  await expect(page).toHaveURL(`${served.origin}/`);
  await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
  await expect(page.locator("[data-slot='hold-banner']")).toBeEmpty();
});
