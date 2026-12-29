// @vitest-environment happy-dom
// Story 5.1 (mockups/key-org.html §1): the shell after the sign-in, and the
// Org route listing the project's teams from /api/v1/org.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { SignInEnv } from "../api/session";
import { App } from "./App";

const CODE = "cd".repeat(32);
const NO_DIRECTION = { hats: [], goals: [], guidance: [], companySha256: "" };
const ORG = {
  ...NO_DIRECTION,
  company: "Example Co",
  teams: [
    { id: "alpha", name: "Alpha team", description: "Does the first thing", parent: null, seatCount: 3 },
    { id: "beta", name: "Beta team", description: null, parent: "alpha", seatCount: 1 },
  ],
  seats: [],
};

interface Seen {
  path: string;
  headers: Record<string, string>;
}

// `GET /api/v1/config/hold` (story 4.18a), as the server answers it.
const NOT_HELD = { held: false, firstLoad: false, widenings: [], changedFiles: [], words: "Nothing is held." };
const HELD_FIRST = {
  held: true,
  firstLoad: true,
  widenings: [{ text: "Lets seat one reach example.org.", label: "config", untrusted: true }],
  changedFiles: ["seats/one.md"],
  words: "Review it in the app before anything runs",
};
const HELD_CHANGED = { ...HELD_FIRST, firstLoad: false };
const HELD = {
  held: true,
  firstLoad: true,
  widenings: [
    { text: "Lets seat alpha reach one.example.org.", label: "config:hold:widening-0", untrusted: true },
    { text: "Lets seat alpha reach two.example.org.", label: "config:hold:widening-1", untrusted: true },
  ],
  changedFiles: ["seats/alpha.md"],
  words: "this project has not been confirmed on this Mac yet",
};

function rig(
  hash: string,
  org: () => Response = () => json(200, ORG),
  hold: () => Response = () => json(200, NOT_HELD),
) {
  const seen: Seen[] = [];
  const replaced: string[] = [];
  const env: SignInEnv = {
    hash,
    pathname: "/",
    replaceUrl: (url) => replaced.push(url),
    fetch: async (input, init) => {
      const path = String(input);
      seen.push({ path, headers: Object.fromEntries(new Headers(init?.headers).entries()) });
      if (path === "/api/v1/session" || path === "/api/v1/pair") return json(200, { csrf: "csrf-value" });
      if (path === "/api/v1/org") return org();
      if (path === "/api/v1/config/hold") return hold();
      return json(404, { code: "not-found", message: "no such route" });
    },
  };
  return { env, seen, replaced };
}

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });

/** A held project opens on the held page (story 5.20); the banner shows on the other routes. */
async function bannerOnOrg(): Promise<HTMLElement> {
  await screen.findByRole("heading", { level: 1, name: "This project is held" });
  fireEvent.click(within(screen.getByRole("navigation", { name: "Main" })).getByText("Org"));
  await screen.findByRole("heading", { level: 1, name: "Org" });
  return screen.getByRole("region", { name: "Project hold" });
}

afterEach(cleanup);

describe("the app shell", () => {
  it("signs in with the launch code and shows the company, the breadcrumb and the sidebar", async () => {
    const { env, seen } = rig(`#code=${CODE}`);
    render(<App env={env} />);
    expect(await screen.findByText("Example Co", { selector: "[data-slot='company-name']" })).toBeTruthy();

    const crumbs = screen.getByRole("navigation", { name: "Breadcrumb" });
    expect(within(crumbs).getByText("Org")).toBeTruthy();

    const main = screen.getByRole("navigation", { name: "Main" });
    const labels = ["Org", "Inbox", "Runs", "Workflows", "Tables", "Connectors", "Dashboards", "Models & Costs", "Settings"];
    for (const label of labels) expect(within(main).getByText(label), label).toBeTruthy();
    expect(within(main).getByText("Org").closest("a")?.getAttribute("aria-current")).toBe("page");
    // Not built yet: drawn, but not links.
    expect(within(main).getByText("Inbox").closest("[aria-disabled='true']")).toBeTruthy();

    const org = seen.find((s) => s.path === "/api/v1/org");
    expect(org?.headers["x-am-csrf"]).toBe("csrf-value");
  });

  it("lists the teams on the Org route and in the sidebar", async () => {
    const { env } = rig(`#code=${CODE}`);
    render(<App env={env} />);
    // Story 5.2: the Org route is the org chart, a tree of team boxes.
    const tree = await screen.findByRole("tree", { name: "Org chart" });
    expect(within(tree).getAllByRole("treeitem")).toHaveLength(2);
    expect(within(tree).getByRole("treeitem", { name: /^Alpha team/ })).toBeTruthy();
    expect(within(tree).getByRole("treeitem", { name: /^Beta team/ })).toBeTruthy();
    const side = screen.getByRole("navigation", { name: "Teams" });
    expect(within(side).getByText("Beta team")).toBeTruthy();
    expect(screen.getByRole("heading", { level: 1, name: "Org" })).toBeTruthy();
  });

  it("says so when the project has no teams", async () => {
    const { env } = rig(`#code=${CODE}`, () => json(200, { ...NO_DIRECTION, company: "Example Co", teams: [], seats: [] }));
    render(<App env={env} />);
    expect(await screen.findByText("No teams yet")).toBeTruthy();
  });

  it("shows the refusal's message and fix when the config cannot be read", async () => {
    const { env } = rig(`#code=${CODE}`, () =>
      json(409, { code: "config-unreadable", message: "The project's config cannot be read.", fix: "Run `agentic validate`." }),
    );
    render(<App env={env} />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The project's config cannot be read.");
    expect(alert.textContent).toContain("Run `agentic validate`.");
  });

  it("asks for the pairing code when there is no launch code, then signs in", async () => {
    const { env, seen } = rig("");
    render(<App env={env} />);
    const field = await screen.findByLabelText("Pairing code");
    fireEvent.change(field, { target: { value: "abcd2345" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await waitFor(() => expect(screen.getByText("Example Co")).toBeTruthy());
    // Story 5.2: the Org route also reads the budgets and the runs that are running.
    // Story 5.3: and whether a config file changed outside the app.
    // The Org page fetches them after it draws, so the set is awaited, not read at once.
    await waitFor(() =>
      expect(seen.map((s) => s.path).sort()).toEqual([
        // Story 5.6: once for the chart, once for the toolbar's meter.
        "/api/v1/budgets",
        "/api/v1/budgets",
        "/api/v1/config/hold",
        "/api/v1/config/outside",
        "/api/v1/org",
        "/api/v1/pair",
        // Story 5.19: whether git could take the open marker in.
        "/api/v1/project/ignore",
        "/api/v1/runs",
        // Story 5.16: whether a project is open, before anything of one is read.
        "/api/v1/status",
        // Story 5.6: whether Stop everything holds, and what runs.
        "/api/v1/stop",
      ]),
    );
  });

  it("tells the owner what to do on the sign-in page: serve opens it, or type the pairing code from the terminal", async () => {
    const { env } = rig("");
    render(<App env={env} />);
    const form = (await screen.findByLabelText("Pairing code")).closest("form")!;
    const text = form.textContent ?? "";
    // Round 2 (owner check): it must not say to "open this page with agentic serve".
    expect(text).not.toMatch(/open this page with/i);
    expect(text).toContain("agentic serve opens this page in your browser, signed in");
    expect(text).toContain("--no-browser");
    expect(text).toMatch(/type the pairing code shown in the terminal/);
    expect(text).toContain("press Enter in that terminal");
  });

  it("draws each page that is not built yet as visibly disabled, with its words on screen", async () => {
    const { env } = rig(`#code=${CODE}`);
    render(<App env={env} />);
    await screen.findByText("Example Co", { selector: "[data-slot='company-name']" });
    const main = screen.getByRole("navigation", { name: "Main" });
    // Story 5.3: Settings is built (its History page), so it is a link; story
    // 5.5a: so is Models & Costs (its Accounts); story 5.7: so is Workflows.
    const notBuilt = ["Inbox", "Runs", "Tables", "Connectors", "Dashboards"];
    for (const label of notBuilt) {
      const item = within(main).getByText(label).closest("[aria-disabled='true']") as HTMLElement;
      expect(item, label).toBeTruthy();
      // Visible text (not only a tooltip), in the item itself.
      expect(item.textContent, label).toContain("not built yet");
      expect(item.querySelector("[data-slot='not-built']"), label).toBeTruthy();
      // Not a link, not in the tab order.
      expect(item.getAttribute("href"), label).toBeNull();
      expect(item.getAttribute("tabindex"), label).toBeNull();
      expect(item.className, label).toContain("nav-item-disabled");
    }
    const org = within(main).getByText("Org").closest("a")!;
    expect(org.textContent).not.toContain("not built yet");
    expect(org.className).not.toContain("nav-item-disabled");
    expect(within(main).getAllByRole("link").map((a) => a.textContent)).toEqual([
      org.textContent,
      within(main).getByText("Workflows").closest("a")!.textContent,
      within(main).getByText("Models & Costs").closest("a")!.textContent,
      within(main).getByText("Settings").closest("a")!.textContent,
    ]);
  });

  it("says plainly that the project is held, and why, when it was opened from files for the first time", async () => {
    const { env, seen } = rig(`#code=${CODE}`, undefined, () => json(200, HELD_FIRST));
    const { container } = render(<App env={env} />);
    const banner = await bannerOnOrg();
    expect(container.querySelector("[data-slot='hold-banner']")?.contains(banner)).toBe(true);
    const text = banner.textContent ?? "";
    expect(text).toContain("This project is held");
    expect(text).toContain("for the first time on this Mac");
    expect(text).toContain("Nothing runs until it is confirmed");
    // Story 5.20: the page is built, so the banner no longer says it is not.
    expect(text).not.toContain("not built yet");
    // Its one action is the link to the held-project page; it confirms
    // nothing. The widening sentences are model-influenced text, so the
    // banner shows only their count; the page shows them as text.
    expect(within(banner).queryAllByRole("button")).toHaveLength(0);
    const links = within(banner).getAllByRole("link");
    expect(links.map((a) => [a.textContent, a.getAttribute("href")])).toEqual([["Review 1 change…", "/hold"]]);
    expect(text).not.toContain("example.org");
    expect(seen.find((s) => s.path === "/api/v1/config/hold")?.headers["x-am-csrf"]).toBe("csrf-value");
    // The link goes back to the held-project page, inside the page.
    fireEvent.click(links[0]!);
    expect(await screen.findByRole("heading", { level: 1, name: "This project is held" })).toBeTruthy();
    expect(screen.queryByRole("region", { name: "Project hold" })).toBeNull();
  });

  it("says plainly that the project is held when its files changed outside the app", async () => {
    const { env } = rig(`#code=${CODE}`, undefined, () => json(200, HELD_CHANGED));
    render(<App env={env} />);
    const banner = await bannerOnOrg();
    expect(banner.textContent).toContain("changed outside the app");
    expect(banner.textContent).toContain("Nothing runs until it is confirmed");
    expect(banner.textContent).not.toContain("for the first time");
  });

  it("shows no banner when the project is not held", async () => {
    const { env, seen } = rig(`#code=${CODE}`);
    const { container } = render(<App env={env} />);
    await screen.findByText("Example Co", { selector: "[data-slot='company-name']" });
    await waitFor(() => expect(seen.some((s) => s.path === "/api/v1/config/hold")).toBe(true));
    expect(screen.queryByRole("region", { name: "Project hold" })).toBeNull();
    expect(container.querySelector("[data-slot='hold-banner']")?.textContent).toBe("");
  });

  it("says so, in the server's words, when it cannot tell whether the project is held", async () => {
    const { env } = rig(`#code=${CODE}`, undefined, () =>
      json(500, { code: "hold-unreadable", message: "The hold cannot be read.", fix: "Run `agentic status`." }),
    );
    render(<App env={env} />);
    const banner = await screen.findByRole("region", { name: "Project hold" });
    expect(banner.textContent).toContain("Could not tell whether this project is held");
    expect(banner.textContent).toContain("The hold cannot be read.");
    expect(banner.textContent).toContain("Run `agentic status`.");
    // Not known to be held, so the shell stays on the route it was opened at.
    expect(screen.getByRole("heading", { level: 1, name: "Org" })).toBeTruthy();
  });

  it("opens the held-project page first while the project is held (story 5.20)", async () => {
    const { env, replaced } = rig(`#code=${CODE}`, () => json(200, ORG), () => json(200, HELD));
    render(<App env={env} />);
    expect(await screen.findByRole("heading", { level: 1, name: "This project is held" })).toBeTruthy();
    expect(replaced.at(-1)).toBe("/hold");
    const list = screen.getByRole("list", { name: "What it grants" });
    const listed = within(list).getAllByRole("listitem");
    expect(listed.map((li) => li.textContent)).toEqual(HELD.widenings.map((w) => w.text));
    // Security review round 1, M1: the sentences are untrusted, so they sit
    // in the untrusted well, apart from the page's own words.
    const well = screen.getByRole("group", { name: "⚠ Untrusted · from the project's files" });
    expect(well.contains(list)).toBe(true);
    expect(well.contains(screen.getByRole("heading", { level: 1, name: "This project is held" }))).toBe(false);
    expect(screen.getByRole("button", { name: "Review 2 changes…" })).toBeTruthy();
    // No banner on the held page itself.
    expect(screen.queryByRole("region", { name: "Project hold" })).toBeNull();
  });

  it("keeps the extension points for later stories: hold banner, toolbar actions, content, dialog root", async () => {
    const { env } = rig(`#code=${CODE}`);
    const { container } = render(<App env={env} />);
    await screen.findByText("Example Co", { selector: "[data-slot='company-name']" });
    for (const slot of ["hold-banner", "toolbar-actions", "content"]) {
      expect(container.querySelector(`[data-slot='${slot}']`), slot).toBeTruthy();
    }
    expect(document.getElementById("am-dialog-root")).toBeTruthy();
  });
});
