// Story 5.58 (DR-526): "Could not reach the local server." is all the page says
// of any request that fails. These tests pin the words for a server that is
// really gone, and that the test helper names the request and the browser's
// reason, which a failing test then prints (./server.ts). On the test server
// `agentic-e2e`: no network, the Keychain is in memory.
import type { Locator, Page } from "@playwright/test";
import { expect, lostRequests, type Served, test } from "./server";

test.use({ project: "card-seats", answers: {} });

const WORDS = "Could not reach the local server. Check that `agentic serve` is still running, then reload this page.";
const ACCESS = "/api/v1/seats/d1-e1/access";

async function openCard(page: Page, served: Served): Promise<Locator> {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("heading", { level: 1, name: "This project is held" })).toBeVisible();
  await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();
  await page.evaluate(() => {
    window.location.hash = "seat=d1-e1";
  });
  const sheet = page.getByRole("dialog", { name: "D1-E1 seat sheet" });
  await expect(skill(sheet)).toBeVisible();
  return sheet;
}

const skill = (sheet: Locator) =>
  sheet.getByRole("region", { name: "Skills", exact: true }).getByRole("listitem", { name: "structured-review" });
const detach = (sheet: Locator) => skill(sheet).getByRole("button", { name: "Detach structured-review" }).click();
const named = (method: string, path: string) => new RegExp(`^\\S+Z ${method} ${path}: \\S`);

test("signing in to a server that is gone says so, and the helper names the request", async ({ page, served }) => {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  process.kill(served.pid, "SIGKILL");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByText("Could not reach the local server.")).toBeVisible();
  await expect.poll(() => lostRequests(page)).toContainEqual(expect.stringMatching(named("POST", "/api/v1/pair")));
});

test("a change on a card whose server is gone says so, and the helper names the request", async ({ page, served }) => {
  const sheet = await openCard(page, served);
  process.kill(served.pid, "SIGKILL");
  await detach(sheet);
  await expect(sheet.getByText(WORDS).first()).toBeVisible();
  await expect.poll(() => lostRequests(page)).toContainEqual(expect.stringMatching(named("POST", ACCESS)));
});

// What story 5.48's run showed, made on purpose: the change is saved, and only
// the read after it is lost, by the browser and not by the server.
test("a card whose read after a saved change is lost says so until it is read again", async ({ page, served }) => {
  const sheet = await openCard(page, served);
  await page.route(`**${ACCESS}`, (route) =>
    route.request().method() === "GET" ? route.abort("connectionreset") : route.fallback(),
  );
  await detach(sheet);
  const tools = sheet.getByRole("region", { name: "Tools & connectors", exact: true });
  await expect(tools.getByText(WORDS)).toBeVisible();
  await expect(skill(sheet)).toBeVisible();
  await expect
    .poll(() => lostRequests(page).filter((line) => line.includes(ACCESS)))
    .toEqual([expect.stringMatching(named("GET", ACCESS))]);

  await page.unroute(`**${ACCESS}`);
  await tools.getByRole("button", { name: "Try again" }).click();
  await expect(skill(sheet)).toHaveCount(0);
  await expect(tools.getByText(WORDS)).toHaveCount(0);
});
