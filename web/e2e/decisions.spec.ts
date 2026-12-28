// Story 5.19 (AD-32, AD-15, AD-16; EXPERIENCE.md State Patterns;
// mockups/key-states-keyboard.html §5): a project that stays closed for a
// reason its owner can settle is served with one page that names the reason
// and offers its actions. End to end on the test server `agentic-e2e`
// (./server.ts), over a project that was opened and closed once before it
// was changed. Keyboard only. Written first.
import type { APIRequestContext, Locator, Page } from "@playwright/test";
import { spawnSync } from "node:child_process";
import { appendFileSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join, sep } from "node:path";
import { axeFor } from "./axe";
import { expect, type Served, type Since, start, test as base } from "./server";

const MARKER = ".agentic-open";
const OTHER_ID = "0190f5a8-0000-7000-8000-00000000abcd";
const STUDIO = `mac_name: Studio Mac\nmac_id: ${OTHER_ID}\npid: 4242\nopened_at: 2026-11-21T14:02:00.000Z\n`;

const test = base.extend<{ fixture: string; since: Since | null; served: Served }>({
  fixture: ["valid-ui-unheld", { option: true }],
  since: [null, { option: true }],
  served: async ({ fixture, since }, use) => {
    const { served, stop } = await start(fixture, {}, { locale: null, timezone: null }, since);
    try {
      await use(served);
    } finally {
      await stop();
    }
  },
});

// ------------------------------------------------------- what happened to it

const company = (project: string) => readFileSync(join(project, "company.yaml"), "utf8");
const idOf = (project: string) => /^project_id: (\S+)/m.exec(company(project))?.[1] ?? null;

const anotherMac: Since = {
  change: (project) => {
    writeFileSync(join(project, MARKER), STUDIO);
    return project;
  },
};
const copyOf = (project: string) => {
  const copy = `${project}-copy`;
  cpSync(project, copy, { recursive: true });
  return copy;
};
const original = (copy: string) => copy.replace(/-copy$/, "");
const copied: Since = { change: copyOf };
const diskAway: Since = { change: copyOf, disk: "away" };
const toolFails: Since = { change: (project) => project, disk: "fails" };
const idEdited: Since = {
  change: (project) => {
    writeFileSync(join(project, "company.yaml"), company(project).replace(/^project_id: .*$/m, `project_id: ${OTHER_ID} # mine`));
    return project;
  },
};
const inGit: Since = {
  change: (project) => {
    mkdirSync(join(project, ".git"));
    return project;
  },
};

/** Every file under `dir`, by its path. */
function bytes(dir: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const entry of readdirSync(dir, { recursive: true, withFileTypes: true })) {
    if (entry.isFile()) out[join(entry.parentPath, entry.name)] = readFileSync(join(entry.parentPath, entry.name), "latin1");
  }
  return out;
}

/** The runtime folders this Mac holds, by project id. */
function runtimeFolders(served: Served): string[] {
  const found = readdirSync(served.home, { recursive: true, withFileTypes: true })
    .filter((e) => e.isDirectory() && /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-/.test(e.name))
    .filter((e) => e.parentPath.endsWith(`${sep}agentic-manager-projects`));
  return found.map((e) => join(e.parentPath, e.name)).sort();
}

const runtimeOf = (served: Served, id: string | null) => {
  const dir = runtimeFolders(served).find((path) => id !== null && path.endsWith(id));
  if (dir === undefined) throw new Error(`no runtime folder for ${id}`);
  return dir;
};

// ------------------------------------------------------------------ the page

async function signIn(page: Page, served: Served) {
  await page.goto(served.origin + "/");
  await page.getByLabel("Pairing code").focus();
  await page.keyboard.type(served.pairingCode);
  await page.keyboard.press("Enter");
}

const button = (page: Page | Locator, name: string) => page.getByRole("button", { name, exact: true });
const orgView = (page: Page) => page.locator("[data-slot='company-name']");
/** Opened: the store, the config and the whole page, slow on a busy Mac. */
const opened = (page: Page) => expect(orgView(page)).toBeVisible({ timeout: 20_000 });

/** Presses Tab until `target` has the focus, then Return. */
async function press(page: Page, target: Locator) {
  await expect(target).toBeEnabled();
  for (let i = 0; i < 60; i += 1) {
    if (await target.evaluate((el) => el === document.activeElement)) return page.keyboard.press("Enter");
    await page.keyboard.press("Tab");
  }
  throw new Error("Tab never reached the target");
}

/** Opens `action`'s confirmation from the page. */
async function ask(page: Page, action: string, title: string): Promise<Locator> {
  await press(page, button(page, `${action}…`));
  const dialog = page.getByRole("dialog", { name: title });
  await expect(dialog).toBeVisible();
  await expect(dialog.locator("[data-keep]")).toBeFocused();
  await expect(dialog.locator("[data-keep]")).toContainText("Keep closed");
  return dialog;
}

async function confirm(page: Page, action: string, title: string) {
  const dialog = await ask(page, action, title);
  await press(page, button(dialog, action));
}

async function plainWords(page: Page) {
  const text = (await page.locator("body").innerText()).toLowerCase();
  for (const word of ["terminal", "command", "agentic "]) expect(text).not.toContain(word);
}

async function axeClean(page: Page, what: string) {
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    const { violations } = await (await axeFor(page)).analyze();
    expect(violations.map((v) => v.id), `${what}, ${colorScheme}`).toEqual([]);
  }
}

/** The page, one of its confirmations open and closed again: words and axe. */
async function readable(page: Page, action: string, title: string) {
  await plainWords(page);
  await axeClean(page, "the page");
  await ask(page, action, title);
  await plainWords(page);
  await axeClean(page, "the confirmation");
  await page.keyboard.press("Escape");
}

const cli = (served: Served) => ({ "x-am-cli-token": served.cliToken() });

async function runCount(request: APIRequestContext, served: Served): Promise<number> {
  const r = await request.get(`${served.origin}/api/v1/runs`, { headers: cli(served) });
  const body = (await r.json()) as unknown;
  return (Array.isArray(body) ? body : ((body as { runs?: unknown[] }).runs ?? [])).length;
}

// --------------------------------------------------------------- another Mac

test.describe("open on another Mac", () => {
  test.use({ since: anotherMac });
  const HEADING = "This project is open on another Mac";
  const TITLE = "Open this project here anyway?";

  test("the page names it, and Return and Escape keep it closed", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page.getByRole("heading", { name: HEADING })).toBeVisible();
    const body = page.locator("body");
    await expect(body).toContainText("Studio Mac");
    await expect(body).toContainText(served.project);
    await expect(body).toContainText("The project stays closed until you decide. Nothing runs.");
    const before = [bytes(served.project), runtimeFolders(served)];
    for (const key of ["Enter", "Escape"]) {
      const dialog = await ask(page, "Open here anyway", TITLE);
      await page.keyboard.press(key);
      await expect(dialog).toHaveCount(0);
      await expect(button(page, "Open here anyway…")).toBeFocused();
    }
    expect([bytes(served.project), runtimeFolders(served)]).toEqual(before);
    await readable(page, "Open here anyway", TITLE);
  });

  test("Open here anyway opens it with this Mac's marker", async ({ page, served }) => {
    await signIn(page, served);
    await confirm(page, "Open here anyway", TITLE);
    await opened(page);
    expect(readFileSync(join(served.project, MARKER), "utf8")).not.toContain(OTHER_ID);
  });

  test("Check again says nothing changed, then opens it once the other Mac has closed it", async ({ page, served }) => {
    await signIn(page, served);
    await press(page, button(page, "Check again"));
    await expect(page.getByText("Checked just now. Nothing has changed.")).toBeVisible();
    writeFileSync(join(served.project, MARKER), "");
    await press(page, button(page, "Check again"));
    await expect(page.getByRole("heading", { name: HEADING })).toBeVisible();
    await expect(page.locator("body")).not.toContainText("Studio Mac");
    const { rmSync } = await import("node:fs");
    rmSync(join(served.project, MARKER));
    await press(page, button(page, "Check again"));
    await opened(page);
  });

  test("while it waits no project route answers and the CLI's token decides nothing", async ({ served, request }) => {
    const headers = cli(served);
    for (const path of ["runs", "schedules", "org", "config/hold"]) {
      const r = await request.get(`${served.origin}/api/v1/${path}`, { headers });
      expect(r.status(), path).toBe(409);
      expect(((await r.json()) as { code: string }).code).toBe("project_not_open");
    }
    const status = await request.get(`${served.origin}/api/v1/status`, { headers });
    const { decision } = (await status.json()) as { decision: { kind: string; shown: string; actions: string[] } };
    expect(decision.kind).toBe("another-mac");
    // A run, a schedule, a Source load and an MCP server each need the store
    // or leave a file in the runtime folder: it is byte for byte as it was,
    // and the server has started no process.
    const runtime = runtimeFolders(served)[0]!;
    const idle = bytes(runtime);
    await new Promise((done) => setTimeout(done, 2_000));
    expect(bytes(runtime)).toEqual(idle);
    expect(spawnSync("pgrep", ["-P", String(served.pid)], { encoding: "utf8" }).stdout).toBe("");
    const before = bytes(served.project);
    for (const [path, data] of [
      ["decide", { action: "open-here", shown: decision.shown }],
      ["check", {}],
      ["ignore", {}],
    ] as const) {
      const r = await request.post(`${served.origin}/api/v1/project/${path}`, { headers, data });
      expect(r.status(), path).toBe(403);
      expect(((await r.json()) as { code: string }).code).toBe("ui-class-only");
    }
    expect(bytes(served.project)).toEqual(before);
  });
});

// -------------------------------------------------------- a disk that is away

test.describe("the disk is not connected", () => {
  test.use({ since: diskAway });
  const HEADING = "This project was last opened from a disk that is not connected";

  test("Confirm move opens it as the project here", async ({ page, served }) => {
    const first = bytes(original(served.project));
    await signIn(page, served);
    await expect(page.getByRole("heading", { name: HEADING })).toBeVisible();
    await expect(page.locator("body")).toContainText(original(served.project));
    await expect(button(page, "Treat as new project…")).toBeVisible();
    await readable(page, "Confirm move", "Is this folder the project now?");
    const [folder] = runtimeFolders(served);
    await confirm(page, "Confirm move", "Is this folder the project now?");
    await opened(page);
    expect(runtimeFolders(served)).toEqual([folder]);
    expect(idOf(served.project)).toBe(idOf(original(served.project)));
    expect(bytes(original(served.project))).toEqual(first);
  });

  test("Check again with the disk back shows the reason as it is now", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page.getByRole("heading", { name: HEADING })).toBeVisible();
    served.disk("there");
    await press(page, button(page, "Check again"));
    await expect(page.getByRole("heading", { name: "This folder is a copy of another project" })).toBeVisible();
  });
});

// ------------------------------------------------------------ the id changed

test.describe("the id changed", () => {
  test.use({ since: idEdited });

  test("both ids show, and Keep writes the recorded one back", async ({ page, served }) => {
    const recorded = runtimeFolders(served)[0]!.split(sep).at(-1)!;
    await signIn(page, served);
    await expect(page.getByRole("heading", { name: "This project's id has changed" })).toBeVisible();
    await expect(page.locator("body")).toContainText(recorded);
    await expect(page.locator("body")).toContainText(OTHER_ID);
    await expect(button(page, "Treat as new project…")).toBeVisible();
    const before = company(served.project);
    await readable(page, "Keep this project's state", "Keep this project's state?");
    await confirm(page, "Keep this project's state", "Keep this project's state?");
    await opened(page);
    expect(company(served.project)).toBe(before.replace(OTHER_ID, recorded));
    expect(runtimeFolders(served)).toHaveLength(1);
  });
});

// ------------------------------------------------------------------ the copy

test.describe("a copy", () => {
  // It grants something, so that a first load is held.
  test.use({ fixture: "valid-ui-held-three", since: copied });
  const HEADING = "This folder is a copy of another project";
  const TITLE = "Treat this folder as a new project?";

  test("becomes a new project, held for its review, and the original is untouched", async ({ page, served, request }) => {
    const from = original(served.project);
    const old = idOf(from);
    const first = [bytes(from), bytes(runtimeOf(served, old))];
    await signIn(page, served);
    await expect(page.getByRole("heading", { name: HEADING })).toBeVisible();
    await expect(page.locator("body")).toContainText(from);
    await expect(page.locator("body")).toContainText(served.project);
    await readable(page, "Treat as new project", TITLE);
    await confirm(page, "Treat as new project", TITLE);
    await expect(page).toHaveURL(`${served.origin}/hold`, { timeout: 20_000 });
    const id = idOf(served.project);
    expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-/);
    expect(id).not.toBe(old);
    expect(company(served.project)).toBe(company(from).replace(old!, id!));
    expect([bytes(from), bytes(runtimeOf(served, old))]).toEqual(first);
    const hold = await request.get(`${served.origin}/api/v1/config/hold`, { headers: cli(served) });
    expect(((await hold.json()) as { held: boolean }).held).toBe(true);
    expect(await runCount(request, served)).toBe(0);
    const history = await request.get(`${served.origin}/api/v1/config/history`, { headers: cli(served) });
    expect(history.status()).toBe(200);
    expect(JSON.stringify(await history.json())).toContain("company.yaml");
  });

  test("a file saved after the page loaded is refused, and the page says so", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page.getByRole("heading", { name: HEADING })).toBeVisible();
    appendFileSync(join(served.project, "company.yaml"), "# saved meanwhile\n");
    const before = [bytes(served.project), runtimeFolders(served)];
    await confirm(page, "Treat as new project", TITLE);
    await expect(page.getByText("This changed since the page opened. Nothing was done.")).toBeVisible();
    await expect(page.getByText("The page now shows the reason as it is. Decide again.")).toBeVisible();
    expect([bytes(served.project), runtimeFolders(served)]).toEqual(before);
    await confirm(page, "Treat as new project", TITLE);
    await expect(page).toHaveURL(`${served.origin}/hold`, { timeout: 20_000 });
  });
});

// ---------------------------------------------------------- no action to take

test.describe("what cannot be settled here", () => {
  test.use({ since: toolFails });

  test("shows its words and no button", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page.getByRole("heading", { name: "This project cannot be opened." })).toBeVisible();
    await expect(page.locator("body")).toContainText("the test server's disk tool");
    await expect(page.getByRole("button")).toHaveCount(0);
    await plainWords(page);
    await axeClean(page, "the page");
  });
});

// --------------------------------------------------------------- .gitignore

test.describe("a project in git", () => {
  test.use({ since: inGit });
  const WORDS = "Git can see this project's open marker, .agentic-open.";

  test("Add to .gitignore appends the one line", async ({ page, served }) => {
    writeFileSync(join(served.project, ".gitignore"), "dist\n");
    await signIn(page, served);
    await expect(page.getByText(WORDS)).toBeVisible({ timeout: 20_000 });
    await axeClean(page, "the offer");
    await press(page, button(page, "Add to .gitignore"));
    await expect(page.getByText(WORDS)).toHaveCount(0);
    await expect.poll(() => readFileSync(join(served.project, ".gitignore"), "utf8")).toBe("dist\n.agentic-open\n");
  });

  test("a .gitignore that became a link is refused in words", async ({ page, served }) => {
    await signIn(page, served);
    await expect(page.getByText(WORDS)).toBeVisible({ timeout: 20_000 });
    const elsewhere = `${served.project}-elsewhere`;
    writeFileSync(elsewhere, "x\n");
    symlinkSync(elsewhere, join(served.project, ".gitignore"));
    await press(page, button(page, "Add to .gitignore"));
    await expect(page.getByRole("alert").filter({ hasText: ".gitignore is a link" })).toBeVisible();
    await expect(page.getByText(WORDS)).toBeVisible();
    expect(readFileSync(elsewhere, "utf8")).toBe("x\n");
  });

  test("Not now writes nothing",async ({ page, served }) => {
    await signIn(page, served);
    await expect(page.getByText(WORDS)).toBeVisible({ timeout: 20_000 });
    await press(page, button(page, "Not now"));
    await expect(page.getByText(WORDS)).toHaveCount(0);
    expect(existsSync(join(served.project, ".gitignore"))).toBe(false);
    expect(dirname(served.project)).not.toBe("");
  });
});
