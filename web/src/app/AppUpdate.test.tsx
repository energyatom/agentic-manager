// @vitest-environment happy-dom
// Story 5.33: the shell around the Config update page, for what a real
// project cannot be brought to on demand: the files cannot be read at
// sign-in, and the last file is put right by hand while the page is open.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { EventSocket } from "../api/events";
import type { SignInEnv } from "../api/session";
import { hatOrg } from "../org/testOrg";
import { App } from "./App";

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });
const HELD = {
  held: true,
  firstLoad: false,
  widenings: [],
  changedFiles: [],
  words: "The project waits. `agentic validate` names each file and its fix.",
};
const CLEAR = { ...HELD, held: false, words: "Nothing is held." };
const NONE = { to: 2, files: [], blocked: [], noPath: [], shown: [], partial: false };
const TOO_OLD = { ...NONE, noPath: [{ file: "seats/a.md", from: 0 }] };
const WAITING = {
  ...NONE,
  files: [
    {
      file: "seats/a.md",
      from: 1,
      diff: { text: "-schema_version: 1\n+schema_version: 2\n", label: "config", untrusted: true },
      notes: [],
    },
  ],
  shown: [{ file: "seats/a.md", sha256: "aa" }],
};
const FAILED = [500, { code: "update-unreadable", message: "no" }] as const;

const CHANGED = [409, { code: "config-changed", message: "no", details: { files: ["seats/a.md"] } }] as const;
const UNFINISHED = [
  409,
  {
    code: "update-not-finished",
    message: "no",
    details: {
      file: "tools.yaml",
      cause: "disk-full",
      left: [{ file: "seats/b.md", why: { kind: "saved-since" } }],
    },
  },
] as const;

function rig(
  hold: () => unknown,
  updates: () => readonly [number, unknown],
  update: readonly [number, unknown] = CHANGED,
  /** Story 5.36: when given, the update is two-step, its token arrives on the socket, and this runs at the write. */
  onWrite?: () => void,
) {
  let orgs = 0;
  let hear: (raw: string) => void = () => {};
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
    ...(onWrite === undefined ? {} : { openSocket: () => socket, eventsUrl: "ws://example.invalid/events" }),
    fetch: async (input, init) => {
      const path = String(input);
      if (path === "/api/v1/config/update" && onWrite !== undefined) {
        if (!String(init?.body).includes("confirmToken")) {
          hear(JSON.stringify({ kind: "confirm.token", seq: 1, data: { requestId: "r1", token: "ab".repeat(32) } }));
          return json(202, { requestId: "r1", words: "" });
        }
        onWrite();
        return json(200, { files: ["seats/a.md"] });
      }
      if (path === "/api/v1/session") return json(200, { csrf: "csrf-value" });
      if (path === "/api/v1/org") {
        orgs += 1;
        // Another name at each read, so that a test sees which one is shown.
        const company = orgs === 1 ? "Example Co" : `Example Co ${orgs}`;
        return json(200, { ...hatOrg, company });
      }
      if (path === "/api/v1/config/hold") {
        const answer = hold();
        return answer === null ? json(500, { code: "hold-unreadable", message: "no" }) : json(200, answer);
      }
      if (path === "/api/v1/config/update") return json(...update);
      if (path === "/api/v1/config/updates") return json(...updates());
      if (path === "/api/v1/config/outside") {
        const problems = [{ file: "seats/a.md", line: 1, message: "it is older", fix: "accept it" }];
        return json(200, { state: "invalid", files: [], words: "", diff: null, problems });
      }
      return json(404, { code: "not-found", message: "no such route" });
    },
  };
  render(<App env={env} />);
  return { orgs: () => orgs };
}

afterEach(cleanup);

describe("a held project's files at sign-in", () => {
  it("offers Check again in the page's own words when they cannot be read, then shows them", async () => {
    let answer: readonly [number, unknown] = FAILED;
    rig(() => HELD, () => answer);
    await screen.findByRole("heading", { level: 1, name: "This project is held" });
    const main = screen.getByRole("main");
    expect(main.textContent).toContain("The app could not read this project's config files");
    expect(main.textContent).not.toMatch(/terminal|command|agentic /i);
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByText("The app still could not read the files. Try again.");
    answer = [200, TOO_OLD];
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByRole("heading", { level: 1, name: "1 file cannot be updated by the app" });
  });

  it("reads the org again once the last file was put right by hand", async () => {
    let fixed = false;
    const { orgs } = rig(
      () => (fixed ? CLEAR : HELD),
      () => [200, fixed ? NONE : TOO_OLD],
    );
    await screen.findByRole("heading", { level: 1, name: "1 file cannot be updated by the app" });
    expect(orgs()).toBe(1);
    fixed = true;
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(orgs()).toBe(2));
    await waitFor(() => expect(document.querySelector("[data-slot='company-name']")?.textContent).toBe("Example Co 2"));
    // What the shell read of the files before says nothing of them now.
    await screen.findByRole("heading", { level: 1, name: "Org" });
    expect(screen.queryByRole("region", { name: "Config changed on disk" })).toBeNull();
  });

  it("reads the org once when an update is accepted (story 5.36)", async () => {
    let written = false;
    const { orgs } = rig(
      () => (written ? CLEAR : HELD),
      () => [200, written ? NONE : WAITING],
      CHANGED,
      () => {
        written = true;
      },
    );
    expect(await screen.findByRole("button", { name: "Update 1 file…" })).toBeTruthy();
    expect(orgs()).toBe(1);
    fireEvent.click(screen.getByRole("button", { name: "Update 1 file…" }));
    fireEvent.click(await within(await screen.findByRole("dialog")).findByRole("button", { name: "Update 1 file" }));
    await screen.findByRole("heading", { level: 1, name: "Org" });
    // Let anything still on its way arrive before counting.
    await new Promise((done) => setTimeout(done, 50));
    expect(orgs()).toBe(2);
  });

  it("does not open a goal or note sheet while older files wait, and leads to the update (story 5.36)", async () => {
    rig(() => HELD, () => [200, WAITING]);
    await screen.findByRole("button", { name: "Update 1 file…" });
    fireEvent.click(screen.getByRole("link", { name: /Org/ }));
    await screen.findByRole("tree", { name: "Org chart" });
    for (const hat of ["CEO", "Vision Creator"]) {
      fireEvent.keyDown(screen.getByRole("treeitem", { name: new RegExp(`^Boss, Human seat, you, ${hat}`) }), { key: "Enter" });
      await screen.findByRole("heading", { level: 1, name: "This project's files need an update" });
      expect(screen.queryByRole("dialog", { name: /CEO goals|Guidance notes/ })).toBeNull();
      expect(window.location.hash).toBe("");
      expect(screen.getByText(/waiting for an update/)).toBeTruthy();
      fireEvent.click(screen.getByRole("link", { name: /Org/ }));
      await screen.findByRole("tree", { name: "Org chart" });
    }
  });

  it("keeps what an update came to, and lists no old file, when the person leaves and comes back", async () => {
    let answer: readonly [number, unknown] = [200, WAITING];
    rig(() => HELD, () => answer);
    const update = await screen.findByRole("button", { name: "Update 1 file…" });
    answer = FAILED;
    fireEvent.click(update);
    await screen.findByRole("heading", { level: 1, name: "The app could not read the files" });

    fireEvent.click(screen.getByRole("link", { name: /Org/ }));
    await screen.findByRole("heading", { level: 1, name: "Org" });
    const hold = screen.getByRole("region", { name: "Project hold" });
    expect(hold.textContent).not.toContain("earlier version");
    fireEvent.click(within(hold).getByRole("link"));

    await screen.findByRole("heading", { level: 1, name: "The app could not read the files" });
    expect(screen.getByRole("alert").textContent).toContain("seats/a.md changed after this page showed it");
    expect(screen.queryByRole("button", { name: /^Update/ })).toBeNull();
    answer = [200, WAITING];
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByRole("button", { name: "Update 1 file…" });
    expect(screen.getByText("Changed since shown")).toBeTruthy();
  });

  it("still says which files were not put back when the person leaves and comes back", async () => {
    rig(() => HELD, () => [200, WAITING], UNFINISHED);
    fireEvent.click(await screen.findByRole("button", { name: "Update 1 file…" }));
    await screen.findByRole("list", { name: "Not put back" });

    fireEvent.click(screen.getByRole("link", { name: /Org/ }));
    await screen.findByRole("heading", { level: 1, name: "Org" });
    fireEvent.click(within(screen.getByRole("region", { name: "Project hold" })).getByRole("link"));

    expect((await screen.findByRole("alert")).textContent).toContain("1 file was not put back");
    const left = within(screen.getByRole("list", { name: "Not put back" }));
    expect(left.getByRole("listitem", { name: "seats/b.md" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Update 1 file…" })).toBeTruthy();
  });

  it("warns, and does not report a success, when an update's end is unknown and no file waits", async () => {
    let written = false;
    rig(
      () => (written ? CLEAR : HELD),
      () => [200, written ? NONE : WAITING],
      [500, { code: "internal", message: "no" }],
    );
    const update = await screen.findByRole("button", { name: "Update 1 file…" });
    written = true;
    fireEvent.click(update);
    await screen.findByRole("heading", { level: 1, name: "Org" });
    expect(screen.getByText(/cannot say whether the files were updated/).getAttribute("role")).toBe("alert");
  });

  it("hides what the shell read of the files while the held project's files cannot be read", async () => {
    let answer: readonly [number, unknown] = FAILED;
    let hold: unknown = HELD;
    rig(() => hold, () => answer);
    await screen.findByRole("heading", { level: 1, name: "This project is held" });
    const outside = () => screen.queryByRole("region", { name: "Config changed on disk" });
    expect(outside()).toBeNull();
    answer = [200, NONE];
    hold = CLEAR;
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByRole("heading", { level: 1, name: "Nothing is held" });
    expect(outside()).toBeNull();
  });

  it("still shows a change outside the app when the hold cannot be read", async () => {
    rig(() => null, () => FAILED);
    await screen.findByRole("heading", { level: 1, name: "Org" });
    expect(screen.getByRole("region", { name: "Config changed on disk" })).toBeTruthy();
  });

  it("never says that nothing is held when the hold itself cannot be read", async () => {
    let hold: unknown = HELD;
    rig(() => hold, () => FAILED);
    await screen.findByRole("heading", { level: 1, name: "This project is held" });
    hold = null;
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByRole("heading", { level: 1, name: "The app could not tell whether this project is held" });
    expect(screen.queryByText(/Nothing is held|grants nothing beyond/)).toBeNull();
    await screen.findByText("The app still could not read the files. Try again.");
    hold = HELD;
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByRole("heading", { level: 1, name: "This project is held" });
  });
});
