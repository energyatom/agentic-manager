// Story 5.6 (R14; EXPERIENCE "Stop everything"; mockups/key-org.html §5;
// DR-332): Stop everything, Resume schedules and Release, by keyboard, end to
// end on the test server (./server.ts). Written first.
import type { Page } from "@playwright/test";
import { axeFor } from "./axe";
import { activateSchedules, answers, goTo, openMeterCo, runStatus, schedules, startRun } from "./meter";
import { expect, test } from "./server";

// A call takes long enough to be stopped in flight.
test.use({ project: "meter-seats", answers: answers(20_000), locale: "en-IN" });

const popover = (page: Page) => page.getByRole("dialog", { name: "Stop everything?" });
const banner = (page: Page) => page.getByRole("region", { name: "Everything is stopped" });
const meter = (page: Page) => page.getByTestId("cost-meter");

async function axeClean(page: Page, what: string) {
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    const found = await (await axeFor(page)).withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"]).analyze();
    expect(found.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`), what).toEqual([]);
  }
}

test("Cmd+. then Return stops the running step, shows the banner on every page and freezes the meter; each schedule resumes on its own, before and after the release", async ({
  page,
  served,
  request,
}) => {
  await openMeterCo(page, served);
  activateSchedules(served);
  const run = await startRun(request, served, "big");
  await expect(meter(page)).toHaveText("₹60,000 of ₹1,50,000 · running");

  // Escape stops nothing.
  await page.keyboard.press("Meta+.");
  await expect(popover(page)).toContainText("Stops 1 running workflow and pauses 2 schedules.");
  // The destructive confirm's colours, not the accent's.
  const [stopAll, danger] = await popover(page)
    .getByRole("button", { name: "Stop all" })
    .evaluate((button) => {
      const probe = document.createElement("i");
      probe.style.color = "var(--err)";
      document.body.append(probe);
      const colours = [getComputedStyle(button).backgroundColor, getComputedStyle(probe).color];
      probe.remove();
      return colours;
    });
  expect(stopAll).toBe(danger);
  await axeClean(page, "the popover");
  await page.keyboard.press("Escape");
  await expect(popover(page)).toBeHidden();
  expect(await runStatus(request, served, run)).toBe("running");
  expect(await schedules(request, served)).toEqual({ early: "active", late: "active" });
  await expect(banner(page)).toHaveCount(0);

  await page.keyboard.press("Meta+.");
  await expect(popover(page)).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(popover(page)).toBeHidden();
  await expect.poll(() => runStatus(request, served, run)).toBe("cancelled");
  expect(await schedules(request, served)).toEqual({ early: "paused:stop", late: "paused:stop" });
  await expect(banner(page)).toContainText("Nothing starts on its own until you release it.");
  await axeClean(page, "the banner");
  await goTo(page, "Models & Costs");
  await expect(banner(page)).toBeVisible();

  await expect(meter(page)).not.toContainText("running");
  const frozen = await meter(page).textContent();
  await page.waitForTimeout(2_500);
  expect(await meter(page).textContent()).toBe(frozen);

  // One schedule resumed; the other stays as it is.
  await banner(page).getByRole("button", { name: "Resume schedules…" }).click();
  const resume = page.getByRole("dialog", { name: "Resume schedules" });
  await expect(resume.getByRole("listitem")).toHaveCount(2);
  await axeClean(page, "Resume schedules");
  await resume.getByRole("button", { name: /^Resume early/ }).click();
  await expect(resume.getByRole("listitem")).toHaveCount(1);
  expect(await schedules(request, served)).toEqual({ early: "active", late: "paused:stop" });
  await page.keyboard.press("Escape");
  await expect(resume).toBeHidden();

  // Return on the release popover keeps it stopped.
  await banner(page).getByRole("button", { name: "Release…" }).click();
  const release = page.getByRole("dialog", { name: "Release Stop everything?" });
  await expect(release).toContainText("1 stays paused until you resume it.");
  await axeClean(page, "Release");
  await page.keyboard.press("Enter");
  await expect(release).toBeHidden();
  await expect(banner(page)).toBeVisible();

  const released = page.waitForResponse((r) => r.url().endsWith("/api/v1/stop/release"));
  await banner(page).getByRole("button", { name: "Release…" }).click();
  await release.getByRole("button", { name: "Release", exact: true }).click();
  expect((await released).status()).toBe(200);
  await expect(banner(page)).toHaveCount(0);
  expect(await schedules(request, served)).toEqual({ early: "active", late: "paused:stop" });

  // The one still paused resumes on its own after the release, in Workflows (5.7).
  await expect(
    page.getByText("Stop everything is released. 1 schedule is still paused. Resume it in Workflows."),
  ).toBeVisible();
  await page.getByRole("button", { name: "Open Workflows" }).click();
  await page.getByRole("button", { name: /^Resume late/ }).click();
  await expect.poll(() => schedules(request, served)).toEqual({ early: "active", late: "active" });
});

test("a stop made in the terminal shows in the app when it opens", async ({ page, served, request }) => {
  const r = await request.post(`${served.origin}/api/v1/stop`, {
    headers: { "x-am-cli-token": served.cliToken() },
    data: {},
  });
  expect(r.ok()).toBe(true);
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").fill(served.pairingCode);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(banner(page)).toBeVisible();
  // Nothing paused: nothing to resume.
  await expect(banner(page).getByRole("button", { name: "Resume schedules…" })).toHaveCount(0);
});
