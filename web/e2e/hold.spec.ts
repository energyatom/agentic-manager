// Story 5.20: the two-step privilege-widening confirmation dialog and the
// held-project page, end to end on a real `agentic serve` (AD-15, AD-16).
// Keyboard only: every step below is a key press; the mouse is not used.
import AxeBuilder from "@axe-core/playwright";
import type { APIRequestContext, Locator, Page } from "@playwright/test";
import { expect, type Served, test } from "./server";

const TOKEN = /^[0-9a-f]{64}$/;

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
  return (await r.json()) as { held: boolean; firstLoad: boolean; widenings: Array<{ text: string }> };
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

  test("opens on the held page; Return keeps current access; the named button confirms with the token", async ({
    page,
    served,
    request,
  }) => {
    const seen = watchConfirm(page);
    const before = await hold(request, served);
    expect(before.held).toBe(true);
    expect(before.widenings).toHaveLength(3);

    await signIn(page, served);

    // The shell opens the held page first, listing each widening by its sentence.
    await expect(page).toHaveURL(`${served.origin}/hold`);
    await expect(page.getByRole("heading", { level: 1, name: "This project is held" })).toBeVisible();
    const listed = page.getByRole("list", { name: "What it grants" }).getByRole("listitem");
    await expect(listed).toHaveText(before.widenings.map((w) => w.text));
    // No banner on the held page itself.
    await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
    await axeClean(page);

    // One button for the batch; Return on it opens one dialog listing each.
    const review = page.getByRole("button", { name: "Review 3 changes…" });
    await expect(review).toHaveCount(1);
    await tabTo(page, review);
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog", { name: "Review 3 changes" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByRole("listitem")).toHaveText(before.widenings.map((w) => w.text));
    const keep = dialog.getByRole("button", { name: "Keep current access" });
    await expect(keep).toBeFocused();
    await expect(dialog.getByRole("button", { name: "Yes, apply all 3" })).toBeVisible();
    await axeClean(page, "dialog");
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

  test("a confirm with the CLI token, with no token or with a wrong one is refused by the API", async ({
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

    // The page's own confirm, with its token taken out: the API confirms nothing.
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

test("a project with no hold opens on Org and shows no banner", async ({ page, served, request }) => {
  expect((await hold(request, served)).held).toBe(false);
  await signIn(page, served);
  await expect(page.locator("[data-slot='company-name']")).toHaveText("Example Project");
  await expect(page).toHaveURL(`${served.origin}/`);
  await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
  await expect(page.locator("[data-slot='hold-banner']")).toBeEmpty();
});
