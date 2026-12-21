// Story 5.1: the shell, end to end on a real `agentic serve`.
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, test } from "./server";

// What the page did wrong, collected from the first byte: a CSP violation
// (the event, plus the console line some engines print instead) and any
// request that left the loopback origin.
async function watch(page: Page, origin: string) {
  const violations: string[] = [];
  const offOrigin: string[] = [];
  await page.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (e) => {
      console.error(`CSP violation: ${e.violatedDirective} ${e.blockedURI}`);
    });
  });
  page.on("console", (m) => {
    if (/content security policy|csp violation/i.test(m.text())) violations.push(m.text());
  });
  page.on("pageerror", (e) => violations.push(`page error: ${e.message}`));
  page.on("request", (r) => {
    const url = new URL(r.url());
    const wsOrigin = origin.replace("http:", "ws:");
    if (!url.protocol.startsWith("data") && url.origin !== origin && url.origin !== wsOrigin) offOrigin.push(r.url());
  });
  return { violations, offOrigin };
}

async function signIn(page: Page, origin: string, code: string) {
  await page.goto(origin + "/");
  await page.getByLabel("Pairing code").fill(code);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toHaveText("Example Project");
}

test("the shell opens signed in and the Org route lists the teams", async ({ page, served }) => {
  const seen = await watch(page, served.origin);
  const response = await page.goto(served.origin + "/");
  const csp = response?.headers()["content-security-policy"] ?? "";
  expect(csp).toContain("default-src 'none'");
  expect(csp).toContain("connect-src 'self'");
  expect(csp).not.toMatch(/unsafe-|https?:\/\/(?!127\.0\.0\.1|localhost)/);

  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();

  await expect(page.locator("[data-slot='company-name']")).toHaveText("Example Project");
  await expect(page.getByRole("navigation", { name: "Breadcrumb" })).toContainText("Org");
  const teams = page.getByRole("list", { name: "Teams" });
  await expect(teams.getByRole("listitem")).toHaveCount(2);
  await expect(teams).toContainText("Core team");
  await expect(teams).toContainText("Support team");
  await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" })).toHaveAttribute(
    "aria-current",
    "page",
  );

  expect(seen.violations).toEqual([]);
  expect(seen.offOrigin).toEqual([]);
});

test("a wrong pairing code is refused in words and the page stays usable", async ({ page, served }) => {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill("AAAAAAAA");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("alert")).toContainText("pairing code");
  await expect(page.getByLabel("Pairing code")).toBeVisible();
});

for (const scheme of ["light", "dark"] as const) {
  test(`follows the OS (${scheme}) and is axe clean`, async ({ page, served }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await signIn(page, served.origin, served.pairingCode);
    const bg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    expect(bg).toBe(scheme === "light" ? "rgb(245, 245, 247)" : "rgb(22, 22, 24)");
    // AM_E2E_SHOTS=<folder> keeps a picture of each theme for a design check.
    if (process.env.AM_E2E_SHOTS) await page.screenshot({ path: `${process.env.AM_E2E_SHOTS}/org-${scheme}.png` });
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`)).toEqual([]);
  });
}

test("the sidebar is reachable by keyboard alone and focus is visible", async ({ page, served }) => {
  await signIn(page, served.origin, served.pairingCode);
  await page.keyboard.press("Tab");
  const focused = page.locator(":focus");
  await expect(focused).toBeVisible();
  const outline = await focused.evaluate((el) => getComputedStyle(el).outlineStyle);
  expect(outline).not.toBe("none");
});
