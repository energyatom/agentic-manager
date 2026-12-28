// @vitest-environment happy-dom
// Story 5.19: the page of a project that stays closed until a person decides,
// and the open report's .gitignore offer, with a fake server: the words of
// each reason, what each call sends, and what the page says when a decision
// does not go through. Written before the page.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EventSocket } from "../api/events";
import type { ProjectDecisionDto } from "../api/generated/ProjectDecisionDto";
import type { ProjectStatusDto } from "../api/generated/ProjectStatusDto";
import type { SignInEnv } from "../api/session";
import { App } from "../app/App";

const decision = (over: Partial<ProjectDecisionDto>): ProjectDecisionDto => ({
  kind: "another-mac",
  mac: "Studio Mac",
  since: "2026-11-21T14:02:00.000Z",
  folder: null,
  recordedId: null,
  foundId: null,
  actions: ["open-here"],
  waiting: null,
  shown: "shown-1",
  ...over,
});
const held = (d: ProjectDecisionDto | null, refusal: string | null = null): ProjectStatusDto => ({
  project: "not-open",
  folder: "/example/folder",
  refusal,
  step: null,
  decision: d,
});
const OPEN: ProjectStatusDto = { project: "open", folder: "/example/folder", refusal: null, step: null, decision: null };
const COPY = decision({ kind: "copy", mac: null, since: null, folder: "/example/original", actions: ["treat-as-new"] });
const DECIDE = "/api/v1/project/decide";
const CHECK = "/api/v1/project/check";
const IGNORE = "/api/v1/project/ignore";
const TOKEN = "ab".repeat(32);

const json = (code: number, body: unknown) => new Response(JSON.stringify(body), { status: code });

function rig(first: ProjectStatusDto) {
  let hear: (raw: string) => void = () => {};
  let asks = 0;
  const server = {
    status: first,
    offer: false,
    /** Whether call 1's token reaches the page. */
    sends: true,
    /** What the second call to decide answers. */
    decided: () => json(200, OPEN),
    posts: {} as Record<string, () => Response>,
  };
  const sent: Array<{ path: string; body: unknown }> = [];
  const socket: EventSocket = {
    addEventListener: (type, listener) => {
      if (type === "message") hear = (raw) => listener({ data: raw });
    },
    close: () => {},
  };
  const env: SignInEnv = {
    hash: `#code=${"cd".repeat(32)}`,
    pathname: "/",
    replaceUrl: () => {},
    openSocket: () => socket,
    eventsUrl: "ws://example.invalid/events",
    fetch: async (input, init) => {
      const path = String(input);
      if (path === "/api/v1/session") return json(200, { csrf: "csrf-value" });
      if (init?.method === "POST") {
        const body = JSON.parse(String(init.body ?? "{}")) as { confirmToken?: string };
        sent.push({ path, body });
        if (server.posts[path] !== undefined) return server.posts[path]();
        if (path !== DECIDE) return json(500, { code: "failed", message: "Not in this test." });
        if (body.confirmToken !== undefined) return server.decided();
        asks += 1;
        const requestId = `ask-${asks}`;
        if (server.sends) hear(JSON.stringify({ kind: "confirm.token", data: { requestId, token: TOKEN } }));
        return json(202, { requestId, words: "" });
      }
      if (path === "/api/v1/status") return json(200, server.status);
      if (path === IGNORE) return json(200, { offer: server.offer });
      if (path === "/api/v1/org") {
        return json(200, { company: "Example Co", teams: [], seats: [], hats: [], goals: [], guidance: [], companySha256: "" });
      }
      return json(404, { code: "not-found", message: "no such route" });
    },
  };
  render(<App env={env} />);
  return { server, sent, hear: (raw: string) => act(async () => hear(raw)) };
}

const settle = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));
const press = async (name: string) => {
  fireEvent.click(screen.getByRole("button", { name }));
  await settle();
};
const inShell = () => screen.queryByText("Example Co", { selector: "[data-slot='company-name']" }) !== null;
const buttons = () => screen.getAllByRole("button").map((b) => b.textContent);
const text = () => document.body.textContent ?? "";

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("why the project stays closed", () => {
  it.each<[string, ProjectDecisionDto, string, string[], string[]]>([
    [
      "another Mac",
      decision({}),
      "This project is open on another Mac",
      ["Studio Mac opened it on", "has not closed it", "/example/folder"],
      ["Check again", "Open here anyway…"],
    ],
    [
      "a marker that names no Mac",
      decision({ mac: null, since: null }),
      "This project is open on another Mac",
      ["Another Mac opened it and has not closed it", "/example/folder"],
      ["Check again", "Open here anyway…"],
    ],
    [
      "a disk that is away",
      decision({ kind: "disk-away", folder: "/Volumes/Work/project", actions: ["treat-as-new", "confirm-move"] }),
      "This project was last opened from a disk that is not connected",
      ["/Volumes/Work/project", "/example/folder"],
      ["Check again", "Treat as new project…", "Confirm move…"],
    ],
    [
      "an id that changed",
      decision({ kind: "id-changed", recordedId: "id-old", foundId: "id-new", actions: ["treat-as-new", "keep-state"] }),
      "This project's id has changed",
      ["id-old", "id-new"],
      ["Treat as new project…", "Keep this project's state…"],
    ],
    [
      "an id that is gone",
      decision({ kind: "id-changed", recordedId: "id-old", actions: ["treat-as-new", "keep-state"] }),
      "This project's id is missing",
      ["id-old", "none"],
      ["Treat as new project…", "Keep this project's state…"],
    ],
    [
      "a copy",
      COPY,
      "This folder is a copy of another project",
      ["/example/original", "/example/folder"],
      ["Treat as new project…"],
    ],
  ])("%s: names it and offers its actions", async (_, why, title, says, offers) => {
    rig(held(why));
    await settle();
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: title }));
    for (const words of [...says, "The project stays closed until you decide. Nothing runs."]) expect(text()).toContain(words);
    expect(buttons()).toEqual(offers);
    for (const word of ["terminal", "command", "agentic "]) expect(text().toLowerCase()).not.toContain(word);
  });

  it("shows what nobody can settle here with no button", async () => {
    rig(held(null, "It was last opened by a newer version of the app. Nothing was changed."));
    await settle();
    expect(screen.getByRole("heading", { name: "This project cannot be opened." })).toBeTruthy();
    expect(text()).toContain("newer version of the app");
    expect(screen.queryByRole("button")).toBeNull();
  });
});

describe("deciding", () => {
  it("keeps the project closed on Return and Escape, and asks the server nothing", async () => {
    const { sent } = rig(held(decision({})));
    await settle();
    for (const key of ["Enter", "Escape"]) {
      const opener = screen.getByRole("button", { name: "Open here anyway…" });
      opener.focus();
      fireEvent.click(opener);
      const dialog = screen.getByRole("dialog", { name: "Open this project here anyway?" });
      const keep = within(dialog).getByRole("button", { name: /Keep closed/ });
      expect(document.activeElement).toBe(keep);
      fireEvent.keyDown(keep, { key });
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(document.activeElement).toBe(opener);
    }
    expect(sent).toEqual([]);
  });

  it("sends what was shown twice, the second time with the token, and opens the project", async () => {
    const { sent } = rig(held(COPY));
    await settle();
    await press("Treat as new project…");
    await press("Treat as new project");
    const body = { action: "treat-as-new", shown: "shown-1" };
    expect(sent).toEqual([
      { path: DECIDE, body },
      { path: DECIDE, body: { ...body, confirmToken: TOKEN } },
    ]);
    expect(inShell()).toBe(true);
  });

  it("shows the next reason when one decision leaves another", async () => {
    const { server } = rig(held(COPY));
    await settle();
    server.decided = () => json(200, held(decision({ shown: "shown-2" })));
    await press("Treat as new project…");
    await press("Treat as new project");
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "This project is open on another Mac" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says on the page and in the confirmation that an earlier decision waits", async () => {
    rig(held(decision({ waiting: "treat-as-new" })));
    await settle();
    expect(text()).toContain("You already chose Treat as new project. It is carried out together with this decision.");
    await press("Open here anyway…");
    const dialog = screen.getByRole("dialog").textContent ?? "";
    expect(dialog).toContain("Treat as new project is carried out too.");
    expect(dialog).not.toContain("Nothing else in the folder changes");
  });

  it("says when what was shown changed, and shows the reason as it is now", async () => {
    const { server, sent } = rig(held(COPY));
    await settle();
    server.decided = () => json(409, { code: "decision-changed", message: "Changed." });
    await press("Treat as new project…");
    server.status = held({ ...COPY, folder: "/example/other", shown: "shown-2" });
    await press("Treat as new project");
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("This changed since the page opened. Nothing was done.");
    expect(alert.textContent).toContain("The page now shows the reason as it is. Decide again.");
    expect(document.activeElement).toBe(alert);
    expect(text()).toContain("/example/other");
    server.decided = () => json(200, OPEN);
    await press("Treat as new project…");
    await press("Treat as new project");
    expect(sent.at(-1)?.body).toMatchObject({ shown: "shown-2" });
    expect(inShell()).toBe(true);
  });

  it("sends what the confirmation was opened on, when the page moved on behind it", async () => {
    const { server, sent, hear } = rig(held(decision({ kind: "disk-away", folder: "/example/away", actions: ["treat-as-new", "confirm-move"] })));
    await settle();
    await press("Treat as new project…");
    server.status = held({ ...COPY, shown: "shown-2" });
    await hear(JSON.stringify({ kind: "project.updated", seq: 1, data: {} }));
    expect(screen.getByRole("heading", { name: "This folder is a copy of another project" })).toBeTruthy();
    await press("Treat as new project");
    expect(sent[0]?.body).toEqual({ action: "treat-as-new", shown: "shown-1" });
  });

  it("says so when the confirmation never arrives, and decides nothing", async () => {
    const { server, sent } = rig(held(COPY));
    server.sends = false;
    await settle();
    await press("Treat as new project…");
    await press("Treat as new project");
    await act(async () => void (await vi.advanceTimersByTimeAsync(10_000)));
    expect(screen.getByRole("alert").textContent).toContain("did not reach this window");
    expect(sent).toHaveLength(1);
  });

  it("gives the server's reason when it could not be done", async () => {
    const { server } = rig(held(COPY));
    await settle();
    server.decided = () => json(500, { code: "failed", message: "The disk is full. The project stays closed." });
    await press("Treat as new project…");
    await press("Treat as new project");
    expect(screen.getByRole("alert").textContent).toContain("The disk is full.");
    expect(buttons()).toEqual(["Treat as new project…"]);
  });
});

describe("Check again", () => {
  it("says when nothing changed, and opens the project once nothing holds it", async () => {
    const { server, sent } = rig(held(decision({})));
    await settle();
    server.posts[CHECK] = () => json(200, held(decision({})));
    await press("Check again");
    expect(screen.getByRole("status").textContent).toBe("Checked just now. Nothing has changed.");
    server.posts[CHECK] = () => json(200, OPEN);
    await press("Check again");
    expect(sent.map((s) => s.path)).toEqual([CHECK, CHECK]);
    expect(inShell()).toBe(true);
  });
});

describe("the .gitignore line", () => {
  const WORDS = "Git can see this project's open marker, .agentic-open.";

  it("is not offered when git cannot take the marker", async () => {
    rig(OPEN);
    await settle();
    expect(inShell()).toBe(true);
    expect(text()).not.toContain(WORDS);
  });

  it("is added with one click", async () => {
    const { server, sent } = rig(OPEN);
    server.offer = true;
    server.posts[IGNORE] = () => json(200, { offer: false });
    await settle();
    expect(text()).toContain(WORDS);
    await press("Add to .gitignore");
    expect(sent).toEqual([{ path: IGNORE, body: {} }]);
    expect(text()).not.toContain(WORDS);
  });

  it("stays, with the reason, when it could not be added", async () => {
    const { server } = rig(OPEN);
    server.offer = true;
    server.posts[IGNORE] = () => json(500, { code: "failed", message: "The file could not be written." });
    await settle();
    await press("Add to .gitignore");
    expect(screen.getByRole("alert").textContent).toContain("could not be written");
    expect(text()).toContain(WORDS);
  });

  it("goes on Not now, and nothing is sent", async () => {
    const { server, sent } = rig(OPEN);
    server.offer = true;
    await settle();
    await press("Not now");
    expect(text()).not.toContain(WORDS);
    expect(sent).toEqual([]);
  });
});
