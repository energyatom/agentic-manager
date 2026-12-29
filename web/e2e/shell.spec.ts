// Story 5.1: the shell, end to end on a real `agentic serve`.
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { cssTokens } from "../src/styles/contrast";
import { expect, test } from "./server";

const TOKENS_CSS = readFileSync(new URL("../src/styles/tokens.css", import.meta.url), "utf8");

/** A colour token of tokens.css for one theme, as the browser reports it: `rgb(r, g, b)`. */
function tokenRgb(scheme: "light" | "dark", name: string): string {
  const hex = cssTokens(TOKENS_CSS, scheme)[name];
  if (!hex || !/^#[0-9a-fA-F]{6}$/.test(hex)) throw new Error(`--${name} is not a #RRGGBB token (${hex})`);
  const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  return `rgb(${r}, ${g}, ${b})`;
}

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
  // Story 5.2: the Org route is the org chart, a tree of team boxes.
  const teams = page.getByRole("tree", { name: "Org chart" });
  await expect(teams.getByRole("treeitem")).toHaveCount(2);
  await expect(teams.getByRole("treeitem", { name: /^Core team/ })).toBeVisible();
  await expect(teams.getByRole("treeitem", { name: /^Support team/ })).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" })).toHaveAttribute(
    "aria-current",
    "page",
  );

  expect(seen.violations).toEqual([]);
  expect(seen.offOrigin).toEqual([]);
});

// The launch code goes only to the browser `agentic serve` opens itself
// (AD-13), so no test can read a real one from a `--no-browser` server, and a
// seam that handed it out would weaken the rule. These two tests drive the
// page's real fragment path in a real browser against the real server's page
// and assets and its real Org read. Only `POST /api/v1/session` is answered by
// the test: it asks the real server for a session with the pairing code
// (`/api/v1/pair`, through the browser context, so the cookie is the server's)
// and hands the page that session's answer. What the server does with a real
// launch code is covered by am-server's session tests.
const LAUNCH_CODE = "ab".repeat(32);

test("a launch code in the address signs in once and is stripped from the address", async ({ page, served }) => {
  const sent: string[] = [];
  await page.route("**/api/v1/session", async (route) => {
    sent.push(route.request().postData() ?? "");
    // The page's own request carries its Origin; the server refuses one without.
    const paired = await page.request.post(`${served.origin}/api/v1/pair`, {
      data: { code: served.pairingCode },
      headers: { Origin: served.origin },
    });
    await route.fulfill({ status: paired.status(), contentType: "application/json", body: await paired.text() });
  });
  const seen = await watch(page, served.origin);

  await page.goto(`${served.origin}/#code=${LAUNCH_CODE}`);

  await expect(page.locator("[data-slot='company-name']")).toHaveText("Example Project");
  await expect(page.getByRole("tree", { name: "Org chart" }).getByRole("treeitem")).toHaveCount(2);
  // The fragment (and with it the code) is gone from the address bar and from history.
  expect(page.url()).toBe(`${served.origin}/`);
  expect(await page.evaluate(() => window.location.hash)).toBe("");
  // One exchange, carrying exactly the code from the fragment.
  expect(sent.map((body) => JSON.parse(body))).toEqual([{ code: LAUNCH_CODE }]);
  expect(seen.violations).toEqual([]);
  expect(seen.offOrigin).toEqual([]);
});

test("a malformed launch code is never sent, and the address is still stripped", async ({ page, served }) => {
  const sent: string[] = [];
  await page.route("**/api/v1/session", async (route) => {
    sent.push(route.request().postData() ?? "");
    await route.abort();
  });

  // Not 64 lowercase hex: a failed exchange would invalidate every code (AD-13).
  await page.goto(`${served.origin}/#code=NOT-A-CODE&item=also-not-an-id`);

  await expect(page.getByLabel("Pairing code")).toBeVisible();
  expect(page.url()).toBe(`${served.origin}/`);
  expect(sent).toEqual([]);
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
    expect(bg).toBe(tokenRgb(scheme, "bg"));
    // AM_E2E_SHOTS=<folder> keeps a picture of each theme for a design check.
    if (process.env.AM_E2E_SHOTS) await page.screenshot({ path: `${process.env.AM_E2E_SHOTS}/org-${scheme}.png` });
    const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`)).toEqual([]);
  });
}

// Round 2 (owner check, 2026-12-21): what the owner saw on their Mac.

// On a 1x screen a half-pixel border is painted as one pixel, so the thin
// border only shows on a 2x screen (the owner's Mac): the test runs there.
test.describe("on a 2x screen (a retina Mac)", () => {
  test.use({ deviceScaleFactor: 2 });

  for (const scheme of ["light", "dark"] as const) {
    test(`the pairing-code box has a visible 1px control border on the panel (${scheme})`, async ({ page, served }) => {
      await page.emulateMedia({ colorScheme: scheme });
      await page.goto(served.origin + "/");
      const field = page.getByLabel("Pairing code");
      await expect(field).toBeVisible();
      const style = await field.evaluate((el) => {
        const s = getComputedStyle(el);
        return { width: s.borderTopWidth, style: s.borderTopStyle, color: s.borderTopColor, fill: s.backgroundColor };
      });
      expect(style.style).toBe("solid");
      expect(style.width).toBe("1px");
      // The served stylesheet draws it at the line width (1px), not the
      // hairline width (0.5px): Chrome reports a snapped width above, so the
      // rule itself is read.
      const declared = await page.evaluate(() => {
        for (const sheet of Array.from(document.styleSheets)) {
          for (const rule of Array.from(sheet.cssRules)) {
            if (rule instanceof CSSStyleRule && rule.selectorText === ".field") return rule.style.getPropertyValue("border");
          }
        }
        return "no .field rule";
      });
      expect(declared).toBe("var(--line-width) solid var(--control)");
      // DESIGN.md `control` (3:1 non-text against `surface`, the panel and the fill).
      // The expected colours come from tokens.css (which the vitest contrast
      // test holds equal to DESIGN.md), so a token change cannot break this.
      expect(style.color).toBe(tokenRgb(scheme, "control"));
      expect(style.fill).toBe(tokenRgb(scheme, "surface"));
      if (process.env.AM_E2E_SHOTS) await page.screenshot({ path: `${process.env.AM_E2E_SHOTS}/pairing-${scheme}.png` });
    });
  }
});

test("the sidebar runs the full height of the window, and stays there when the content is taller", async ({
  page,
  served,
}) => {
  await signIn(page, served.origin, served.pairingCode);
  const viewport = page.viewportSize()!;
  const side = page.locator("[data-slot='sidebar']");
  let box = (await side.boundingBox())!;
  expect(box.y).toBe(0);
  expect(box.height).toBeGreaterThanOrEqual(viewport.height);
  // Nothing but the sidebar is at the foot of its column (no empty strip).
  const footIsSidebar = () =>
    page.evaluate(() => document.elementFromPoint(8, window.innerHeight - 4)?.closest("[data-slot='sidebar']") !== null);
  expect(await footIsSidebar()).toBe(true);

  await page.evaluate(() => {
    const filler = document.createElement("div");
    filler.style.height = "3000px";
    document.querySelector("[data-slot='content']")!.appendChild(filler);
    window.scrollTo(0, document.documentElement.scrollHeight);
  });
  box = (await side.boundingBox())!;
  expect(box.y).toBe(0);
  expect(box.height).toBeGreaterThanOrEqual(viewport.height);
  expect(await footIsSidebar()).toBe(true);
});

test("pages that are not built yet look disabled, say so on screen and are skipped by the keyboard", async ({
  page,
  served,
}) => {
  await signIn(page, served.origin, served.pairingCode);
  const main = page.getByRole("navigation", { name: "Main" });
  const org = main.getByRole("link", { name: "Org" });
  // Settings (story 5.3, its History page), Models & Costs (story 5.5a, its
  // Accounts) and Workflows (story 5.7) are built, so they are links.
  for (const label of ["Settings", "Models & Costs", "Workflows"]) {
    await expect(main.getByRole("link", { name: label })).toBeVisible();
  }
  for (const label of ["Inbox", "Runs", "Tables", "Connectors", "Dashboards"]) {
    const item = main.locator("[aria-disabled='true']", { hasText: label });
    await expect(item, label).toBeVisible();
    await expect(item.locator("[data-slot='not-built']"), label).toBeVisible();
    await expect(item.locator("[data-slot='not-built']"), label).toHaveText("not built yet");
  }
  // Dimmed: the disabled label's colour is not the enabled label's colour.
  const colour = (selector: string) =>
    main.locator(selector).first().evaluate((el) => getComputedStyle(el.querySelector(".nav-label")!).color);
  expect(await colour("[aria-disabled='true']")).not.toBe(await colour("a[href]"));
  await expect(org).toHaveAttribute("aria-current", "page");
  // Tab through the page: focus never lands on a disabled item.
  for (let i = 0; i < 6; i += 1) {
    await page.keyboard.press("Tab");
    const onDisabled = await page.evaluate(() => document.activeElement?.closest("[aria-disabled='true']") !== null);
    expect(onDisabled).toBe(false);
  }
});

test("a project that grants nothing shows no hold banner, and the API agrees", async ({ page, request, served }) => {
  await signIn(page, served.origin, served.pairingCode);
  await expect(page.getByRole("region", { name: "Project hold" })).toHaveCount(0);
  await expect(page.locator("[data-slot='hold-banner']")).toBeEmpty();
  const r = await request.get(`${served.origin}/api/v1/config/hold`, { headers: { "x-am-cli-token": served.cliToken() } });
  expect(((await r.json()) as { held: boolean }).held).toBe(false);
});

test.describe("a project opened from files for the first time on this Mac", () => {
  // `valid` grants tools, hosts and prices, so a fresh HOME holds it.
  test.use({ project: "valid" });

  test("says plainly that it is held and that nothing runs until it is confirmed, with no action but the link to review it", async ({
    page,
    request,
    served,
  }) => {
    await signIn(page, served.origin, served.pairingCode);
    // Story 5.20: a held project opens on the held-project page; the banner
    // shows on the other routes.
    await expect(page).toHaveURL(`${served.origin}/hold`);
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
    await expect(page).toHaveURL(`${served.origin}/`);
    const banner = page.getByRole("region", { name: "Project hold" });
    await expect(banner).toBeVisible();
    await expect(banner).toContainText("This project is held");
    await expect(banner).toContainText("for the first time on this Mac");
    await expect(banner).toContainText("Nothing runs until it is confirmed");
    await expect(banner).not.toContainText("not built yet");
    await expect(banner.getByRole("button")).toHaveCount(0);
    await expect(banner.getByRole("link")).toHaveCount(1);
    await expect(banner.getByRole("link")).toHaveAttribute("href", "/hold");
    // It sits in the slot story 5.20 extends.
    await expect(page.locator("[data-slot='hold-banner']").getByRole("region", { name: "Project hold" })).toBeVisible();
    // The server says the same.
    const r = await request.get(`${served.origin}/api/v1/config/hold`, { headers: { "x-am-cli-token": served.cliToken() } });
    const hold = (await r.json()) as { held: boolean; firstLoad: boolean };
    expect(hold.held).toBe(true);
    expect(hold.firstLoad).toBe(true);
    // Readable in both themes.
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      const results = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
      expect(results.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join(" ")}`), scheme).toEqual([]);
      if (process.env.AM_E2E_SHOTS) await page.screenshot({ path: `${process.env.AM_E2E_SHOTS}/held-${scheme}.png` });
    }
  });
});

test("the sidebar is reachable by keyboard alone and focus is visible", async ({ page, served }) => {
  await signIn(page, served.origin, served.pairingCode);
  await page.keyboard.press("Tab");
  const focused = page.locator(":focus");
  await expect(focused).toBeVisible();
  const outline = await focused.evaluate((el) => getComputedStyle(el).outlineStyle);
  expect(outline).not.toBe("none");
});
