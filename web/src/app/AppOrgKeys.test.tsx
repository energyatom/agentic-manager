// @vitest-environment happy-dom
// Story 5.49 (DR-571): ⌥↓ and ⌥↑ pressed while the chart does not yet show the
// last change. Such a key waits for the chart that shows it: it never moves a
// seat by the old chart, and is never lost without a word. Written first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { OrgDto } from "../api/generated/OrgDto";
import type { SignInEnv } from "../api/session";
import { seat } from "../org/testOrg";
import { App } from "./App";

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });

type Boss = "lead" | "reader";

/** Lead with Scout and Reader under it, or Scout alone under Reader. */
function orgWith(scoutUnder: Boss): OrgDto {
  return {
    company: "Example Co",
    teams: [{ id: "core", name: "Core team", description: null, parent: null, seatCount: 3 }],
    seats: [
      seat("lead", { name: "Lead", role: "Head" }),
      seat("reader", { name: "Reader", reportsTo: "lead" }),
      seat("scout", { name: "Scout", reportsTo: scoutUnder }),
    ],
    hats: [],
    goals: [],
    guidance: [],
    companySha256: "a1".repeat(32),
  };
}

const ORG = "/api/v1/org";
const CHANGE = "/api/v1/org/change";
const UNDO = "/api/v1/config/undo";

/** The app on a server that moves Scout; `hold` keeps the answers of a path back until `release`. */
function rig(start: Boss) {
  let under = start;
  const undone: Boss[] = [];
  const moves: string[] = [];
  /** The moves, undos and redos, in the order the server had them. */
  const log: string[] = [];
  const held = new Map<string, Array<() => void>>();
  /** What a path answers in place of its own answer. */
  const instead = new Map<string, () => Response>();
  /** Story 5.52: the paths that ask for a confirmation; each question is in the log. */
  const asks = new Set<string>();
  let questions = 0;
  let hear: (raw: string) => void = () => {};
  const tokenOf = (n: number) => String(n).padStart(64, "0");
  const answerOf = (path: string, init: RequestInit | undefined): Response => {
    const other = instead.get(path);
    if (other !== undefined) return other();
    if (asks.has(path)) {
      const { change, confirmToken } = JSON.parse(String(init?.body)) as {
        change?: { seat: string; under: Boss };
        confirmToken?: string;
      };
      if (confirmToken === undefined) {
        questions += 1;
        const what = change === undefined ? path.replace("/api/v1/config/", "") : `${change.seat} under ${change.under}`;
        log.push(`asks: ${what}`);
        const requestId = `q${questions}`;
        hear(JSON.stringify({ kind: "confirm.token", seq: questions, data: { requestId, token: tokenOf(questions) } }));
        const widenings = [{ untrusted: true, text: `This does: ${what}.` }];
        return json(202, { requestId, expiresAt: "2026-12-31T10:00:00.000Z", words: "Sure?", preview: { diff: "", words: "", widenings } });
      }
      if (confirmToken !== tokenOf(questions)) return json(409, { code: "refused", message: "Not that token." });
    }
    switch (path) {
      case "/api/v1/session":
        return json(200, { csrf: "csrf-value" });
      case ORG:
        return json(200, orgWith(under));
      case "/api/v1/config/hold":
        return json(200, { held: false, firstLoad: false, widenings: [], changedFiles: [], words: "" });
      case "/api/v1/config/outside":
        return json(200, { state: "clean", files: [], words: "", diff: null, problems: [] });
      case UNDO:
        log.push("undo");
        under = undone.pop() ?? under;
        return json(200, { entry: { id: "u" }, label: "Scout" });
      case "/api/v1/config/redo":
        log.push("redo");
        return json(409, { code: "refused", message: "Nothing to put back." });
      case CHANGE: {
        const { change } = JSON.parse(String(init?.body)) as { change: { seat: string; under: Boss } };
        moves.push(`${change.seat} under ${change.under}`);
        log.push(`${change.seat} under ${change.under}`);
        undone.push(under);
        under = change.under;
        return json(200, { edited: {}, node: null });
      }
      default:
        return json(404, { code: "not-found", message: "no such route" });
    }
  };
  const env: SignInEnv = {
    hash: `#code=${"cd".repeat(32)}`,
    pathname: "/",
    replaceUrl: () => {},
    pushUrl: () => {},
    openSocket: () => ({
      addEventListener: (type, listener) => {
        if (type === "message") hear = (raw) => listener({ data: raw });
      },
      close: () => {},
    }),
    eventsUrl: "ws://example.invalid/events",
    fetch: async (input, init) => {
      const path = String(input);
      const answer = answerOf(path, init);
      const queue = held.get(path);
      if (queue !== undefined) await new Promise<void>((go) => queue.push(go));
      return answer;
    },
  };
  return {
    env,
    moves,
    log,
    undone,
    instead,
    asks,
    hold: (path: string) => void held.set(path, []),
    /** Gives every held answer of `path`, and holds no more. */
    release: async (path: string) => {
      const queue = held.get(path) ?? [];
      held.delete(path);
      await act(async () => queue.forEach((go) => go()));
    },
  };
}

const card = (name: string) => screen.getByRole("treeitem", { name: new RegExp(`^${name},`) });
const press = (key: string) => act(async () => void fireEvent.keyDown(card("Scout"), { key, altKey: true }));
const undo = () => act(async () => void fireEvent.keyDown(document.body, { key: "z", metaKey: true }));
const redo = () => act(async () => void fireEvent.keyDown(document.body, { key: "Z", metaKey: true, shiftKey: true }));
/** What every alert on the page says. */
const alerts = () => screen.queryAllByRole("alert").map((el) => el.textContent).join(" ");
/** The line under the chart. */
const hint = () => document.querySelector(".org-hint")?.textContent ?? "";
const boss = () => card("Scout").parentElement?.closest("[role='treeitem']")?.getAttribute("aria-label") ?? "";
const NOT_MOVED = "Scout was not moved by that key";

async function open(env: SignInEnv) {
  render(<App env={env} />);
  await screen.findByRole("tree", { name: "Org chart" });
  await act(async () => {});
  fireEvent.click(screen.getByRole("button", { name: "Seats" }));
}

/** Scout is drawn alone under Reader, and the last change can be undone to Lead. */
async function moved() {
  const r = rig("reader");
  r.undone.push("lead");
  await open(r.env);
  return r;
}

beforeEach(() => {
  window.history.replaceState(null, "", "/");
  window.localStorage.clear();
});
afterEach(cleanup);

describe("⌥↓ and ⌥↑ before the chart shows the last change (5.49)", () => {
  it("⌥↓ after 'Undid …' waits for the chart, then moves the seat by it", async () => {
    const r = await moved();
    r.hold(ORG);
    await undo();
    expect(screen.getByText(/^Undid Scout/)).toBeTruthy();
    expect(boss()).toMatch(/^Reader,/);
    await press("ArrowDown");
    expect(r.moves).toEqual([]);
    await r.release(ORG);
    await waitFor(() => expect(r.moves).toEqual(["scout under reader"]));
    await waitFor(() => expect(boss()).toMatch(/^Reader,/));
  });

  it("⌥↓ while the undo itself is on its way waits too", async () => {
    const r = await moved();
    r.hold(UNDO);
    await undo();
    await press("ArrowDown");
    expect(r.moves).toEqual([]);
    await r.release(UNDO);
    await waitFor(() => expect(r.moves).toEqual(["scout under reader"]));
  });

  it("⌥↑ while ⌥↓ is on its way moves the seat back once the chart shows the first move", async () => {
    const r = rig("lead");
    await open(r.env);
    r.hold(CHANGE);
    await press("ArrowDown");
    await press("ArrowUp");
    expect(r.moves).toEqual(["scout under reader"]);
    await r.release(CHANGE);
    await waitFor(() => expect(r.moves).toEqual(["scout under reader", "scout under lead"]));
    await waitFor(() => expect(boss()).toMatch(/^Lead,/));
  });

  it("a chart asked for before the undo ended does not count as the new one", async () => {
    const r = await moved();
    r.hold(ORG);
    r.hold(UNDO);
    await act(async () => void window.dispatchEvent(new Event("focus")));
    await undo();
    await press("ArrowDown");
    await r.release(ORG);
    expect(r.moves).toEqual([]);
    expect(hint()).not.toContain("no seat beside it");
    await r.release(UNDO);
    await waitFor(() => expect(r.moves).toEqual(["scout under reader"]));
  });

  it("when the chart cannot be read again the key says so, and the next one asks for the chart first", async () => {
    const r = await moved();
    r.instead.set(ORG, () => json(500, { code: "internal", message: "no" }));
    r.hold(ORG);
    await undo();
    await press("ArrowDown");
    await r.release(ORG);
    await waitFor(() => expect(hint()).toContain(NOT_MOVED));
    expect(r.moves).toEqual([]);
    r.instead.delete(ORG);
    await press("ArrowDown");
    await waitFor(() => expect(r.moves).toEqual(["scout under reader"]));
  });

  it("a key that waited for a refused change moves nothing, and both are said", async () => {
    const r = rig("lead");
    await open(r.env);
    r.hold(CHANGE);
    r.instead.set(CHANGE, () => json(409, { code: "refused", message: "That file changed." }));
    await press("ArrowDown");
    await press("ArrowUp");
    r.instead.delete(CHANGE);
    await r.release(CHANGE);
    await waitFor(() => expect(hint()).toContain("That file changed."));
    expect(hint()).toContain(NOT_MOVED);
    expect(r.moves).toEqual([]);
  });

  it("a key that waited moves nothing when the change asks for a confirmation that is not given, and says so", async () => {
    const r = rig("lead");
    await open(r.env);
    r.hold(CHANGE);
    // A confirmation whose token never reaches this window ends as a refusal.
    r.instead.set(CHANGE, () => json(202, { requestId: "q1", expiresAt: "2026-12-30T10:00:00.000Z", words: "Sure?" }));
    await press("ArrowDown");
    await press("ArrowDown");
    r.instead.delete(CHANGE);
    await r.release(CHANGE);
    await waitFor(() => expect(hint()).toContain("did not reach this window"), { timeout: 12_000 });
    expect(hint()).toContain(NOT_MOVED);
    expect(r.moves).toEqual([]);
  }, 15_000);

  it("a key that waits when the chart is left moves nothing, and says so", async () => {
    const r = await moved();
    r.hold(ORG);
    await undo();
    await press("ArrowDown");
    fireEvent.click(within(screen.getByRole("navigation", { name: "Main" })).getByRole("link", { name: /Settings/ }));
    await r.release(ORG);
    // Settings › History has an alert of its own here.
    await waitFor(() => expect(screen.getAllByRole("alert").map((el) => el.textContent).join()).toContain(NOT_MOVED));
    expect(r.moves).toEqual([]);
  });

  it("after a chart that could not be read while a refused undo was out, the next key asks for the chart", async () => {
    const r = await moved();
    r.instead.set(ORG, () => json(500, { code: "internal", message: "no" }));
    r.hold(ORG);
    await undo();
    r.instead.set(UNDO, () => json(409, { code: "refused", message: "Nothing to undo." }));
    r.hold(UNDO);
    await undo();
    // The read of the chart fails while the second undo is out, which is then refused.
    await r.release(ORG);
    await r.release(UNDO);
    r.instead.clear();
    await press("ArrowDown");
    await waitFor(() => expect(r.moves).toEqual(["scout under reader"]));
  });

  it("a key on a chart that shows everything acts at once", async () => {
    const r = rig("lead");
    await open(r.env);
    await press("ArrowDown");
    expect(r.moves).toEqual(["scout under reader"]);
  });
});

describe("⌘Z and ⇧⌘Z never overtake a move key that waits (5.49, review)", () => {
  it("⌘Z, ⌥↓, ⌘Z: the second undo takes back that move, not an older edit", async () => {
    const r = rig("reader");
    r.undone.push("reader", "lead");
    await open(r.env);
    r.hold(ORG);
    await undo();
    await press("ArrowDown");
    await undo();
    expect(r.log).toEqual(["undo"]);
    await r.release(ORG);
    await waitFor(() => expect(r.log).toEqual(["undo", "scout under reader", "undo"]));
    expect(r.undone, "the older edit is still there to undo").toEqual(["reader"]);
    await waitFor(() => expect(boss()).toMatch(/^Lead,/));
  });

  it("⌥↓, ⌥↑, ⌘Z: the undo takes back ⌥↑", async () => {
    const r = rig("lead");
    await open(r.env);
    r.hold(CHANGE);
    await press("ArrowDown");
    await press("ArrowUp");
    await undo();
    expect(r.log).toEqual(["scout under reader"]);
    await r.release(CHANGE);
    await waitFor(() => expect(r.log).toEqual(["scout under reader", "scout under lead", "undo"]));
    await waitFor(() => expect(boss()).toMatch(/^Reader,/));
  });

  it("⌥↓, ⌥↑, ⌘Z, ⌥↑: a key after the undo stays after it", async () => {
    const r = rig("lead");
    await open(r.env);
    r.hold(CHANGE);
    await press("ArrowDown");
    await press("ArrowUp");
    await undo();
    await press("ArrowUp");
    await r.release(CHANGE);
    await waitFor(() => expect(r.log).toEqual(["scout under reader", "scout under lead", "undo", "scout under lead"]));
  });

  it("⇧⌘Z waits its turn too", async () => {
    const r = await moved();
    r.hold(ORG);
    await undo();
    await press("ArrowDown");
    await redo();
    expect(r.log).toEqual(["undo"]);
    await r.release(ORG);
    await waitFor(() => expect(r.log).toEqual(["undo", "scout under reader", "redo"]));
  });

  it("when the first move is refused, the undo that waited is not sent, and says so", async () => {
    const r = rig("lead");
    r.undone.push("lead");
    await open(r.env);
    r.hold(CHANGE);
    r.instead.set(CHANGE, () => json(409, { code: "refused", message: "That file changed." }));
    await press("ArrowDown");
    await press("ArrowUp");
    await undo();
    r.instead.delete(CHANGE);
    await r.release(CHANGE);
    await waitFor(() => expect(alerts()).toContain("Undo was not done"));
    expect(hint()).toContain("That file changed.");
    expect(hint()).toContain(NOT_MOVED);
    expect(r.log).toEqual([]);
  });

  it("when the chart is left, neither the key that waits nor the undo after it is done, and both are said", async () => {
    const r = await moved();
    r.undone.unshift("reader");
    r.hold(ORG);
    await undo();
    await press("ArrowDown");
    await undo();
    fireEvent.click(within(screen.getByRole("navigation", { name: "Main" })).getByRole("link", { name: /Settings/ }));
    await r.release(ORG);
    await waitFor(() => expect(alerts()).toContain("Undo was not done"));
    expect(alerts()).toContain(NOT_MOVED);
    expect(r.log).toEqual(["undo"]);
  });
});

// Story 5.52 (DR-582): a confirmation opens while a move key waits for the
// chart and ⌘Z or ⇧⌘Z waits behind it. What waits was pressed before the
// question was seen, so it is dropped and said, whatever the answer is.
describe("⌘Z and ⇧⌘Z that wait when a confirmation opens are dropped (5.52)", () => {
  const review = () => screen.findByRole("dialog", { name: "Review 1 change" });
  const click = (name: string) => act(async () => void fireEvent.click(screen.getByRole("button", { name })));
  const openers = [
    {
      by: "an undo",
      path: UNDO,
      start: "reader" as Boss,
      older: ["reader", "lead"] as Boss[],
      first: undo,
      waits: "ArrowDown",
      asks: "asks: undo",
      yes: "Undo it",
      done: "undo",
      after: { yes: /^Lead,/, no: /^Reader,/ },
    },
    {
      by: "a move",
      path: CHANGE,
      start: "lead" as Boss,
      older: ["lead", "reader"] as Boss[],
      first: () => press("ArrowDown"),
      waits: "ArrowUp",
      asks: "asks: scout under reader",
      yes: "Move Scout",
      done: "scout under reader",
      after: { yes: /^Reader,/, no: /^Lead,/ },
    },
  ];
  const cases = openers.flatMap((o) =>
    (["Undo", "Redo"] as const).flatMap((queued) => (["yes", "no"] as const).map((answer) => ({ ...o, queued, answer }))),
  );

  it.each(cases)("$queued behind a move key, a confirmation opened by $by, answered $answer", async (c) => {
    const r = rig(c.start);
    r.undone.push(...c.older);
    await open(r.env);
    r.asks.add(c.path);

    // What is asked when nothing waits.
    await c.first();
    const asked = (await review()).textContent;
    await click("Keep current access");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(r.log).toEqual([c.asks]);

    r.hold(c.path);
    await c.first();
    await press(c.waits);
    await (c.queued === "Undo" ? undo() : redo());
    const before = [c.asks, c.asks];
    expect(r.log).toEqual(before);
    await r.release(c.path);
    expect((await review()).textContent).toBe(asked);
    // Read now, judged last: what is sent matters more than what is said.
    const said = `${alerts()} ${hint()}`;
    expect(r.log).toEqual(before);

    await click(c.answer === "yes" ? c.yes : "Keep current access");
    // On a failure the log shows what was sent.
    const sent = () => `the server got: ${r.log.join(", ")}`;
    await waitFor(() => expect(screen.queryByRole("dialog"), sent()).toBeNull());
    await waitFor(() => expect(boss(), sent()).toMatch(c.after[c.answer]));
    const then = c.answer === "yes" ? [...before, c.done] : before;
    expect(r.log).toEqual(then);

    // A new ⌘Z is the next thing the server gets, and is done.
    r.asks.clear();
    await undo();
    // Each case is set up so that this undo takes Scout to the other manager.
    await waitFor(() => expect(boss(), sent()).toMatch(c.after[c.answer === "yes" ? "no" : "yes"]));
    expect(r.log).toEqual([...then, "undo"]);

    expect(said).toContain(`${c.queued} was not done`);
    expect(said).toContain(NOT_MOVED);
  });
});
