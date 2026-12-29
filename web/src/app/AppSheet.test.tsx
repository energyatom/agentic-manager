// @vitest-environment happy-dom
// Story 5.3: the app around the sheet. `#seat=<id>` opens the sheet over the
// Org route and Esc closes it; ⌘Z and ⇧⌘Z undo and redo from anywhere but a
// text field; the outside-change banner appears from the server's read (at
// sign-in and when the window regains focus) and its Reload is the one
// reload call; Settings › History is a route. Written first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { OrgDto } from "../api/generated/OrgDto";
import type { SignInEnv } from "../api/session";
import { hatOrg } from "../org/testOrg";
import { App } from "./App";

const CODE = "cd".repeat(32);
const SHA = "a1".repeat(32);
const ORG = {
  company: "Example Co",
  teams: [{ id: "core", name: "Core team", description: null, parent: null, seatCount: 1 }],
  seats: [
    { id: "alpha", name: "Alpha", role: "Analyst", team: "core", reportsTo: null, human: false, account: null, model: null, tint: null, stepKeys: [] },
  ],
  hats: [],
  goals: [],
  guidance: [],
  companySha256: SHA,
};
const SHEET = {
  id: "alpha",
  name: "Alpha",
  role: "Analyst",
  team: "core",
  teamName: "Core team",
  reportsTo: null,
  description: null,
  goal: null,
  backstory: null,
  instructions: "Do the work.\n",
  file: "seats/alpha.md",
  sha256: SHA,
  alsoReceives: [],
  dropSources: [],
};
const NOT_HELD = { held: false, firstLoad: false, widenings: [], changedFiles: [], words: "" };
const CLEAN = { state: "clean", files: [], words: "", diff: null, problems: [] };
const CHANGED = {
  state: "changed",
  files: ["seats/alpha.md"],
  words: "",
  diff: { text: "-a\n+b", label: "config:outside:diff", untrusted: true },
  problems: [],
};
const HISTORY = {
  starts: [],
  entries: [
    {
      id: "e1",
      seq: 1,
      at: "2026-12-24T10:00:00.000Z",
      who: "You",
      file: "seats/alpha.md",
      kind: "edit",
      refEntry: null,
      diff: { text: "+x", label: "config:history:diff", untrusted: true },
      canUndo: true,
      canRestore: false,
    },
  ],
};

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });

function rig(outside: () => unknown = () => CLEAN, org: () => unknown = () => ORG) {
  // Only the config commands: the sign-in's own exchange is not what these tests are about.
  const posts: Array<{ path: string; body: unknown }> = [];
  const gets: string[] = [];
  const pushed: string[] = [];
  const env: SignInEnv = {
    hash: `#code=${CODE}`,
    pathname: "/",
    replaceUrl: () => {},
    pushUrl: (url) => {
      pushed.push(url);
      window.history.pushState(null, "", url);
    },
    fetch: async (input, init) => {
      const path = String(input);
      if (init?.method === "POST") {
        if (path.startsWith("/api/v1/config/")) {
          posts.push({ path, body: init.body === undefined ? undefined : JSON.parse(String(init.body)) });
        }
      } else {
        gets.push(path);
      }
      if (path === "/api/v1/session" || path === "/api/v1/pair") return json(200, { csrf: "csrf-value" });
      if (path === "/api/v1/org") return json(200, org());
      if (path === "/api/v1/config/hold") return json(200, NOT_HELD);
      if (path === "/api/v1/config/outside") return json(200, outside());
      if (path === "/api/v1/seats/alpha") return json(200, SHEET);
      if (path === "/api/v1/config/history") return json(200, HISTORY);
      if (path === "/api/v1/config/undo" || path === "/api/v1/config/redo") {
        return json(200, { entry: { id: "u" }, label: "Instructions" });
      }
      if (path === "/api/v1/config/reload") return json(200, { files: ["seats/alpha.md"] });
      return json(404, { code: "not-found", message: "no such route" });
    },
  };
  return { env, posts, gets, pushed };
}

// Effects of the App (its listeners) are flushed first, so an event sent now is heard.
const openSeat = async () => {
  await act(async () => {});
  act(() => {
    window.history.pushState(null, "", "#seat=alpha");
    window.dispatchEvent(new PopStateEvent("popstate"));
  });
};

beforeEach(() => window.history.replaceState(null, "", "/"));
afterEach(cleanup);

describe("the sheet in the app", () => {
  it("opens over the Org route for #seat=<id> and Esc closes it and clears the address", async () => {
    const { env } = rig();
    render(<App env={env} />);
    await screen.findByRole("tree", { name: "Org chart" });
    expect(screen.queryByRole("dialog", { name: "Alpha seat sheet" })).toBeNull();
    await openSeat();
    const sheet = await screen.findByRole("dialog", { name: "Alpha seat sheet" });
    expect(await within(sheet).findByRole("textbox", { name: "Instructions" })).toBeTruthy();
    fireEvent.keyDown(sheet, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Alpha seat sheet" })).toBeNull());
    expect(window.location.hash).toBe("");
  });

  it("Return on a seat of the chart opens its sheet", async () => {
    const { env } = rig();
    render(<App env={env} />);
    const tree = await screen.findByRole("tree", { name: "Org chart" });
    fireEvent.click(screen.getByTestId("toggle-core"));
    const seat = within(tree).getByRole("treeitem", { name: /^Alpha,/ });
    fireEvent.keyDown(seat, { key: "Enter" });
    expect(await screen.findByRole("dialog", { name: "Alpha seat sheet" })).toBeTruthy();
    expect(window.location.hash).toBe("#seat=alpha");
  });

  it("a hat's card opens its sheet (5.8), a closed sheet gives the focus back to that card, and an undo reads the org again", async () => {
    let org: OrgDto = hatOrg;
    const { env } = rig(() => CLEAN, () => org);
    render(<App env={env} />);
    await screen.findByRole("tree", { name: "Org chart" });
    const card = (hat: string) => screen.getByRole("treeitem", { name: new RegExp(`^Boss, Human seat, you, ${hat}`) });
    for (const [hat, hash, dialog] of [
      ["CEO", "#goals=boss", "CEO goals"],
      ["Vision Creator", "#guidance=boss", "Guidance notes"],
      ["Chair", "#seat=boss", "boss seat sheet"],
    ] as const) {
      fireEvent.keyDown(card(hat), { key: "Enter" });
      const sheet = await screen.findByRole("dialog", { name: dialog });
      expect(window.location.hash).toBe(hash);
      fireEvent.keyDown(sheet, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(document.activeElement, hat).toBe(card(hat));
    }
    org = { ...hatOrg, goals: [{ id: "g1", label: "Goal G1", text: "Ship.", team: null, target: null, period: null, ends: null }] };
    fireEvent.keyDown(document.body, { key: "z", metaKey: true });
    await waitFor(() => expect(card("CEO").getAttribute("aria-label")).toBe("Boss, Human seat, you, CEO, Goal G1: Ship."));
  });
});

describe("the sheet over the Workflows list (epic org-seats-ui story 7)", () => {
  it("a saved edit reads the estimates again at once, not with the next poll", async () => {
    const { env, gets } = rig();
    const first = env.fetch;
    env.fetch = async (input, init) => {
      const path = String(input);
      if (path === "/api/v1/workflows" || path === "/api/v1/schedules") {
        gets.push(path);
        return json(200, []);
      }
      if (path === "/api/v1/config/edit") return json(200, { entry: { id: "n" }, sha256: SHA, label: "Instructions" });
      return first(input, init);
    };
    window.history.replaceState(null, "", "/workflows");
    env.pathname = "/workflows";
    render(<App env={env} />);
    await screen.findByText(/^No workflows yet/);
    await openSeat();
    const field = await screen.findByRole("textbox", { name: "Instructions" });
    const reads = () => gets.filter((path) => path === "/api/v1/workflows").length;
    const before = reads();
    fireEvent.change(field, { target: { value: "Do it well." } });
    fireEvent.blur(field);
    await waitFor(() => expect(reads()).toBeGreaterThan(before), { timeout: 300 });
  });
});

describe("the org while the page stays open (5.8)", () => {
  it("is read again when the window is looked at, and an older answer never replaces a newer one", async () => {
    const goal = { id: "g1", label: "Goal G1", text: "Ship.", team: null, target: null, period: null, ends: null };
    const { env } = rig(() => CLEAN, () => ({ ...hatOrg, goals: [goal] }));
    // Once the page is up, each read of the org waits here for its answer.
    const waiting: Array<(org: OrgDto) => void> = [];
    let hold = false;
    const first = env.fetch;
    env.fetch = (input, init) =>
      hold && String(input) === "/api/v1/org"
        ? new Promise((give) => waiting.push((org) => give(json(200, org))))
        : first(input, init);
    render(<App env={env} />);
    await screen.findByRole("treeitem", { name: "Boss, Human seat, you, CEO, Goal G1: Ship." });
    await act(async () => {}); // the App's focus listener is in place before the event
    hold = true;
    act(() => {
      window.dispatchEvent(new Event("focus"));
      window.dispatchEvent(new Event("focus"));
    });
    expect(waiting).toHaveLength(2);
    await act(async () => waiting[1]!(hatOrg));
    const ended = "Boss, Human seat, you, CEO, No goal yet";
    expect(await screen.findByRole("treeitem", { name: ended })).toBeTruthy();
    await act(async () => waiting[0]!({ ...hatOrg, goals: [goal] }));
    expect(screen.getByRole("treeitem", { name: ended })).toBeTruthy();
  });
});

describe("⌘Z and ⇧⌘Z", () => {
  it("undo and redo the last config edit from anywhere but a text field", async () => {
    const { env, posts } = rig();
    render(<App env={env} />);
    await screen.findByRole("tree", { name: "Org chart" });
    await act(async () => {}); // the App's key listener is in place before the key is pressed
    fireEvent.keyDown(document.body, { key: "z", metaKey: true });
    await waitFor(() => expect(posts.map((p) => p.path)).toEqual(["/api/v1/config/undo"]));
    fireEvent.keyDown(document.body, { key: "Z", metaKey: true, shiftKey: true });
    await waitFor(() => expect(posts.map((p) => p.path)).toEqual(["/api/v1/config/undo", "/api/v1/config/redo"]));
  });

  it("leave a text field its own undo", async () => {
    const { env, posts } = rig();
    render(<App env={env} />);
    await screen.findByRole("tree", { name: "Org chart" });
    await openSeat();
    const field = await screen.findByRole("textbox", { name: "Instructions" });
    field.focus();
    const event = new KeyboardEvent("keydown", { key: "z", metaKey: true, bubbles: true, cancelable: true });
    field.dispatchEvent(event);
    await act(async () => {});
    expect(event.defaultPrevented).toBe(false);
    expect(posts).toEqual([]);
  });
});

describe("the banner in the app", () => {
  it("shows when the server says a file changed outside, and its Reload is the one reload call", async () => {
    let state: unknown = CHANGED;
    const { env, posts } = rig(() => state);
    render(<App env={env} />);
    const banner = await screen.findByRole("region", { name: "Config changed on disk" });
    expect(banner.textContent).toContain("seats/alpha.md changed outside the app.");
    state = CLEAN;
    fireEvent.click(within(banner).getByRole("button", { name: "Reload" }));
    await waitFor(() => expect(posts).toEqual([{ path: "/api/v1/config/reload", body: {} }]));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Config changed on disk" })).toBeNull());
  });

  it("looks again when the window regains focus", async () => {
    let state: unknown = CLEAN;
    const { env } = rig(() => state);
    render(<App env={env} />);
    await screen.findByRole("tree", { name: "Org chart" });
    expect(screen.queryByRole("region", { name: "Config changed on disk" })).toBeNull();
    state = CHANGED;
    await act(async () => {}); // the App's focus listener is in place before the event
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    expect(await screen.findByRole("region", { name: "Config changed on disk" })).toBeTruthy();
  });
});

describe("Settings › History", () => {
  it("is a link in the sidebar and a route that lists History", async () => {
    const { env } = rig();
    render(<App env={env} />);
    await screen.findByRole("tree", { name: "Org chart" });
    const main = screen.getByRole("navigation", { name: "Main" });
    fireEvent.click(within(main).getByRole("link", { name: /Settings/ }));
    expect(await screen.findByRole("heading", { level: 1, name: "Settings" })).toBeTruthy();
    expect(await screen.findByRole("list", { name: "History" })).toBeTruthy();
    expect(within(screen.getByRole("navigation", { name: "Breadcrumb" })).getByText("Settings")).toBeTruthy();
  });
});
