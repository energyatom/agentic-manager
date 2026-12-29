// Story 5.2 (R2): the org chart, end to end on a real `agentic serve`.
// Company A (templates/samples/company-a) toggles teams by mouse and by keys,
// is walked with the arrows and is read out by the accessibility tree; a
// thirty-seat project is measured for frame rate and Fit; a mocked events
// socket pulses a running seat's dot, which is static under reduced motion.
import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { parse } from "yaml";
import { expect, test } from "./server";

const COMPANY_A = "templates/samples/company-a";
const MOD = process.platform === "darwin" ? "Meta" : "Control";

async function openOrg(page: Page, origin: string, code: string) {
  await page.goto(origin + "/");
  await page.getByLabel("Pairing code").fill(code);
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.locator("[data-slot='company-name']")).toBeVisible();
  // A project that grants something opens on the held page first (5.20).
  if (await page.getByRole("heading", { level: 1, name: "This project is held" }).isVisible()) {
    await page.getByRole("navigation", { name: "Main" }).getByRole("link", { name: "Org" }).click();
  }
  await expect(page.getByRole("tree", { name: "Org chart" })).toBeVisible();
}

const treeItem = (page: Page, name: RegExp) => page.getByRole("tree", { name: "Org chart" }).getByRole("treeitem", { name });

test.describe("Company A", () => {
  test.use({ project: COMPANY_A });

  test("toggles one team and all teams by mouse, and says each seat in words", async ({ page, served }) => {
    await openOrg(page, served.origin, served.pairingCode);
    const d1 = treeItem(page, /^Department 1/);
    await expect(d1).toHaveAttribute("aria-expanded", "false");
    await expect(treeItem(page, /^D1-E2,/)).toHaveCount(0);
    // Story 5.8: one card for each hat the company declares.
    await expect(treeItem(page, /^Owner,/)).toHaveCount(4);
    await expect(treeItem(page, /^Owner,/).first()).toHaveAccessibleName("Owner, Human seat, you, CEO, No goal yet");

    await page.getByTestId("toggle-d1").click();
    await expect(d1).toHaveAttribute("aria-expanded", "true");
    await expect(treeItem(page, /^Department 2/)).toHaveAttribute("aria-expanded", "false");
    await expect(treeItem(page, /^D1-E2,/)).toHaveAccessibleName(
      /^D1-E2, Researcher, gpt-oss-20b on local-lmstudio, Idle, .* this week$/,
    );
    await expect(treeItem(page, /^D1-Head,/)).toHaveAccessibleName(/^D1-Head, Head, gpt-oss-20b on local-lmstudio, Idle, /);
    await page.getByTestId("toggle-d1").click();
    await expect(d1).toHaveAttribute("aria-expanded", "false");

    await page.getByRole("button", { name: "Seats" }).click();
    await expect(page.getByRole("tree", { name: "Org chart" }).locator("[aria-expanded='true']")).toHaveCount(2);
    await expect(treeItem(page, /^D2-E4,/)).toBeVisible();
    await page.getByRole("button", { name: "Teams" }).click();
    await expect(page.getByRole("tree", { name: "Org chart" }).locator("[aria-expanded='true']")).toHaveCount(0);
  });

  // Owner check on PR 250 (2026-12-22): three things to see on the real page.
  test("the team toggle is a target of at least 24x24, the model gives way to an ellipsis before the account, and the Owner card fits its content", async ({
    page,
    served,
  }) => {
    await openOrg(page, served.origin, served.pairingCode);
    await expect(page.getByTestId("chart-scale")).toHaveAttribute("data-zoom", "1");

    // (2) The toggle: a hit target of 24x24 or more, and one that is drawn (a visible glyph).
    for (const id of ["d1", "d2"]) {
      const box = await page.getByTestId(`toggle-${id}`).boundingBox();
      expect(box?.width, `toggle ${id} width`).toBeGreaterThanOrEqual(24);
      expect(box?.height, `toggle ${id} height`).toBeGreaterThanOrEqual(24);
    }
    const glyph = await page.getByTestId("toggle-d1").evaluate((el) => {
      const style = getComputedStyle(el, "::before");
      return { width: parseFloat(style.width), border: parseFloat(style.borderBottomWidth), shown: style.borderBottomStyle };
    });
    expect(glyph.width, "the chevron is at least 8 wide").toBeGreaterThanOrEqual(8);
    expect(glyph.border, "and drawn with a visible stroke").toBeGreaterThanOrEqual(2);
    expect(glyph.shown).toBe("solid");

    // (3) The Owner's cards (story 5.8: one for each hat): nothing but a little padding below the last row.
    const owner = page.locator('[data-card-id^="seat:owner"] .seat-card');
    await expect(owner).toHaveCount(4);
    const gaps = await owner.evaluateAll((cards) =>
      cards.map((card) => {
        const bottom = Math.max(...[...card.children].map((c) => c.getBoundingClientRect().bottom));
        return card.getBoundingClientRect().bottom - bottom;
      }),
    );
    for (const gap of gaps) {
      expect(gap, "space under an Owner card's last row").toBeLessThanOrEqual(16);
      expect(gap, "the last row is inside its card").toBeGreaterThanOrEqual(0);
    }

    // (1) Model and account: the long model is cut with an ellipsis, the account stays whole,
    // the tooltip and the accessible name keep every character.
    await page.getByRole("button", { name: "Seats" }).click();
    const occupant = page.locator('[data-card-id="seat:d2-e1"] .seat-occupant');
    const full = (await occupant.getAttribute("title")) ?? "";
    expect(full).toMatch(/^qwen2\.5:7b-instruct · \S+$/);
    const cut = await occupant.evaluate((el) => {
      const model = el.querySelector<HTMLElement>(".occ-model")!;
      const account = el.querySelector<HTMLElement>(".occ-account")!;
      // The width the account's text needs, against the width its box has (a fraction of a pixel
      // either way is rounding: scrollWidth and clientWidth round differently in WebKit).
      const textWidth = (node: HTMLElement) => {
        const range = document.createRange();
        range.selectNodeContents(node);
        return range.getBoundingClientRect().width;
      };
      return {
        modelCut: model.scrollWidth > model.clientWidth,
        modelEllipsis: getComputedStyle(model).textOverflow,
        accountCut: textWidth(account) > account.getBoundingClientRect().width + 0.5,
        total: el.scrollWidth <= Math.ceil(el.getBoundingClientRect().width),
      };
    });
    expect(cut).toEqual({ modelCut: true, modelEllipsis: "ellipsis", accountCut: false, total: true });
    await expect(treeItem(page, /^D2-E1,/)).toHaveAccessibleName(/qwen2\.5:7b-instruct on \S+/);
  });

  test("toggles with Space and Shift+Mod+E and is walked with the arrows", async ({ page, served }) => {
    await openOrg(page, served.origin, served.pairingCode);
    // Story 5.8: the hats are siblings, and Down from any of them goes to the first one's teams.
    await treeItem(page, /^Owner, Human seat, you, CEO,/).focus();
    await page.keyboard.press("ArrowRight");
    await expect(treeItem(page, /^Owner, Human seat, you, Vision Creator,/)).toBeFocused();
    await page.keyboard.press("ArrowDown");
    await expect(treeItem(page, /^Department 1/)).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("Space");
    await expect(treeItem(page, /^Department 1/)).toHaveAttribute("aria-expanded", "true");
    await page.keyboard.press("ArrowDown");
    await expect(treeItem(page, /^D1-Head,/)).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("ArrowDown");
    await expect(treeItem(page, /^D1-E1,/)).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("ArrowRight");
    await expect(treeItem(page, /^D1-E2,/)).toHaveAttribute("aria-selected", "true");
    await expect(treeItem(page, /^D1-E2,/)).toBeFocused();
    await page.keyboard.press("ArrowUp");
    await page.keyboard.press("ArrowUp");
    await expect(treeItem(page, /^Department 1/)).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("Space");
    await expect(treeItem(page, /^Department 1/)).toHaveAttribute("aria-expanded", "false");

    await page.keyboard.press(`Shift+${MOD}+E`);
    await expect(page.getByRole("tree", { name: "Org chart" }).locator("[aria-expanded='true']")).toHaveCount(2);
    await page.keyboard.press(`Shift+${MOD}+E`);
    await expect(page.getByRole("tree", { name: "Org chart" }).locator("[aria-expanded='true']")).toHaveCount(0);

    // Return opens the sheet route (the fragment; the sheet is a later story).
    await page.keyboard.press("Enter");
    await expect.poll(() => page.evaluate(() => window.location.hash)).toBe("#team=d1");
  });

  test("is axe clean, collapsed and expanded, in light and dark", async ({ page, served }, info) => {
    mkdirSync(info.outputDir, { recursive: true });
    await openOrg(page, served.origin, served.pairingCode);
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const expanded of [false, true]) {
        await page.getByRole("button", { name: expanded ? "Seats" : "Teams" }).click();
        await page.screenshot({ path: join(info.outputDir, `org-company-a-${scheme}-${expanded ? "seats" : "teams"}.png`) });
        const result = await new AxeBuilder({ page }).analyze();
        expect(result.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`), `${scheme} ${expanded}`).toEqual([]);
      }
    }
  });

  test("pulses the running seat's dot at 1 Hz, and holds it still under reduced motion", async ({ page, served }) => {
    // The step key and the seat that runs it, from the project's own workflow.
    const flow = parse(readFileSync(join(served.project, "workflows", "f1.yaml"), "utf8")) as {
      steps: Array<{ id: string; seat?: string }>;
    };
    const step = flow.steps.find((s) => s.seat === "d2-head")!;
    // A slow page: the org read answers 1.2 s late.
    await page.route("**/api/v1/org", async (route) => {
      await new Promise((done) => setTimeout(done, 1200));
      await route.continue();
    });
    // The page keeps nothing of a frame it was not listening for, so the stand-in does
    // not send on a timer: the test sends the frame once the org chart is open, and again
    // until the seat says so (the same standing again changes nothing in the page).
    let socket: { send(data: string): void } | undefined;
    await page.routeWebSocket(/\/api\/v1\/events/, (ws) => {
      ws.onMessage(() => undefined);
      socket = ws;
    });
    const frame = JSON.stringify({
      seq: 1,
      kind: "step.updated",
      data: { id: "step-1", runId: "run-1", stepKey: step.id, seq: 1, status: "running" },
    });
    await openOrg(page, served.origin, served.pairingCode);
    await page.getByTestId("toggle-d2").click();
    const seat = treeItem(page, /^D2-Head,/);
    await expect(async () => {
      expect(socket, "the page opened its events socket").toBeDefined();
      socket!.send(frame);
      await expect(seat).toHaveAccessibleName(/, Working…, /, { timeout: 500 });
    }).toPass({ timeout: 10_000 });
    const dot = page.locator('[data-card-id="seat:d2-head"]').getByTestId("status-dot");
    await expect(dot).toHaveClass(/status-running/);
    const pulse = await dot.evaluate((el) => {
      const style = getComputedStyle(el);
      return { name: style.animationName, duration: style.animationDuration, count: style.animationIterationCount };
    });
    expect(pulse.name).not.toBe("none");
    expect(pulse.duration).toBe("1s");
    expect(pulse.count).toBe("infinite");
    expect(await dot.evaluate((el) => el.getAnimations().length)).toBeGreaterThan(0);
    // The team box says how many work.
    await expect(treeItem(page, /^Department 2/)).toHaveAccessibleName(/, 1 working, /);

    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(() => dot.evaluate((el) => getComputedStyle(el).animationName)).toBe("none");
    expect(await dot.evaluate((el) => el.getAnimations().length)).toBe(0);
  });
});

test.describe("thirty seats", () => {
  test.use({ project: "thirty-seats", viewport: { width: 1440, height: 900 } });

  test("Fit shows the whole chart at 1440x900 and a trace holds 60 fps while it zooms and pulses", async ({ page, browser, browserName, served }, info) => {
    await page.routeWebSocket(/\/api\/v1\/events/, (ws) => {
      ws.onMessage(() => undefined);
      setTimeout(() => {
        // Every seat is working: thirty pulsing dots.
        let n = 0;
        for (const team of ["t1", "t2", "t3"]) {
          const keys = [`${team}-head-step`, ...Array.from({ length: 9 }, (_, i) => `${team}-e${i + 1}-step`)];
          for (const key of keys) {
            n += 1;
            ws.send(JSON.stringify({ seq: n, kind: "step.updated", data: { id: `s${n}`, runId: "r", stepKey: key, seq: n, status: "running" } }));
          }
        }
      }, 500);
    });
    await openOrg(page, served.origin, served.pairingCode);
    await page.getByRole("button", { name: "Seats" }).click();
    await expect.poll(() => page.locator(".seat-card .status-running").count()).toBe(30);
    await expect(page.getByRole("tree", { name: "Org chart" }).getByRole("treeitem")).toHaveCount(1 + 3 + 30);

    await page.keyboard.press(`${MOD}+0`);
    const scale = page.getByTestId("chart-scale");
    const fit = await scale.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return { zoom: Number(el.getAttribute("data-zoom")), left: r.left, right: r.right, top: r.top, bottom: r.bottom, w: innerWidth, h: innerHeight };
    });
    info.annotations.push({ type: "fit", description: `zoom ${fit.zoom.toFixed(2)}, chart ${Math.round(fit.right - fit.left)}x${Math.round(fit.bottom - fit.top)} in ${fit.w}x${fit.h}` });
    expect(fit.left).toBeGreaterThanOrEqual(0);
    expect(fit.right).toBeLessThanOrEqual(fit.w);
    expect(fit.top).toBeGreaterThanOrEqual(0);
    expect(fit.bottom).toBeLessThanOrEqual(fit.h);

    const tracePath = join(info.outputDir, "org-30-seats-trace.json");
    mkdirSync(info.outputDir, { recursive: true });
    const measure = () =>
      page.evaluate(
      () =>
        new Promise<number[]>((done) => {
          const gaps: number[] = [];
          let last = performance.now();
          const end = last + 3000;
          let n = 0;
          // Zoom in and out ten times a second while thirty dots pulse.
          const zoom = setInterval(() => {
            n += 1;
            document.dispatchEvent(new KeyboardEvent("keydown", { key: n % 2 ? "+" : "-", metaKey: true, ctrlKey: true, bubbles: true, cancelable: true }));
          }, 100);
          const tick = (t: number) => {
            gaps.push(t - last);
            last = t;
            if (t < end) requestAnimationFrame(tick);
            else {
              clearInterval(zoom);
              done(gaps);
            }
          };
          requestAnimationFrame(tick);
        }),
    );
    const summarise = (frames: number[]) => {
      const used = frames.slice(1);
      const total = used.reduce((a, b) => a + b, 0);
      const sorted = [...used].sort((a, b) => a - b);
      return {
        fps: (used.length / total) * 1000,
        p95: sorted[Math.floor(sorted.length * 0.95)]!,
        slow: used.filter((g) => g > 20).length,
        count: used.length,
      };
    };
    // Once plain, and once with Chromium's timeline trace recording (the recorded trace the ticket asks
    // for); recording itself costs frames, so the plain run holds the 60 fps line.
    await measure(); // warm-up: the first second pays for first layout and style work
    const plain = summarise(await measure());
    let traced: ReturnType<typeof summarise> | null = null;
    if (browserName === "chromium") {
      await browser.startTracing(page, { path: tracePath, categories: ["devtools.timeline"] });
      traced = summarise(await measure());
      await browser.stopTracing();
    }
    const words = (name: string, r: ReturnType<typeof summarise>) =>
      `${name}: ${r.fps.toFixed(1)} fps, p95 ${r.p95.toFixed(1)} ms, ${r.slow} of ${r.count} frames over 20 ms`;
    const fitWords = `Fit: zoom ${fit.zoom.toFixed(2)}, chart ${Math.round(fit.right - fit.left)}x${Math.round(fit.bottom - fit.top)} in ${fit.w}x${fit.h}`;
    await page.screenshot({ path: join(info.outputDir, "org-30-seats.png") });
    const report = [fitWords, words("plain", plain), ...(traced === null ? [] : [words("traced", traced)])].join("\n");
    writeFileSync(join(info.outputDir, "org-30-seats-fps.txt"), `${report}\n`);
    info.annotations.push({ type: "fps", description: report.replace("\n", "; ") });
    console.log(`[${browserName}] ${report}`);
    // 60 fps is a frame every 16.7 ms. One missed frame in three seconds is 57 fps, so on Chromium
    // (the "chromium" project; the ticket's 60 fps trace is a Chromium trace, and a local run on the
    // installed Chrome counts too) the hard line is 55 fps with the 95th-percentile frame inside 20 ms.
    // WebKit, Firefox and Edge on CI runners paint in software (headless WebKit on the Linux runner
    // measured 5.67 fps), so an fps number there means nothing: those engines run the whole test (Fit,
    // thirty seats, zoom, pulse) and only record their numbers, as the annotation above and the log.
    if (info.project.name === "chromium" || info.project.name.startsWith("local-")) {
      expect(plain.fps, report).toBeGreaterThanOrEqual(55);
      expect(plain.p95, report).toBeLessThanOrEqual(20);
      if (traced !== null) expect(traced.fps, report).toBeGreaterThanOrEqual(55);
    }
  });
});
