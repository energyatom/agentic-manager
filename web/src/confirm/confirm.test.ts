// Story 5.20 (AD-15, AD-16; EXPERIENCE "Privilege-widening confirmation"):
// the state logic of the two-step confirmation, without a browser. The
// token is held in memory only, sent once, with the named-widening confirm
// only; keeping current access sends nothing.
import { describe, expect, it } from "vitest";
import { createApi } from "../api/client";
import {
  confirmLabel,
  confirmReview,
  dialogTitle,
  keepCurrentAccess,
  landingPath,
  parseTokenFrame,
  reviewLabel,
  showBanner,
  startReview,
  TokenWaiter,
} from "./confirm";

const TOKEN = "ab".repeat(32);
const OTHER = "cd".repeat(32);
const frame = (requestId: string, token: string) =>
  JSON.stringify({ kind: "confirm.token", data: { requestId, itemId: "config", token, expiresAt: "2026-12-21T10:00:00.000Z" } });

const ISSUED = {
  requestId: "req-1",
  expiresAt: "2026-12-21T10:00:00.000Z",
  words: "This Reload widens access.",
  preview: {
    diff: { text: "", label: "config:reload:diff", untrusted: true },
    words: "",
    widenings: [
      { text: "Lets seat alpha reach one.example.org.", label: "config:reload:widening-0", untrusted: true },
      { text: "Lets seat alpha reach two.example.org.", label: "config:reload:widening-1", untrusted: true },
      { text: "Lets seat alpha reach three.example.org.", label: "config:reload:widening-2", untrusted: true },
    ],
  },
};

interface Call {
  path: string;
  method: string;
  body: string | null;
  csrf: string | null;
}

/** A fake server: answers each call with the next response, records the calls. */
function fakeServer(answers: Array<(call: Call) => Response>) {
  const calls: Call[] = [];
  const doFetch: typeof fetch = async (input, init) => {
    const call: Call = {
      path: String(input),
      method: init?.method ?? "GET",
      body: typeof init?.body === "string" ? init.body : null,
      csrf: new Headers(init?.headers).get("x-am-csrf"),
    };
    calls.push(call);
    const answer = answers.shift();
    if (!answer) throw new Error(`unexpected call ${call.method} ${call.path}`);
    return answer(call);
  };
  return { api: createApi(doFetch, "csrf-1"), calls };
}

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });

describe("the words", () => {
  it("names a batch by its count and the widening button by its effect", () => {
    expect(reviewLabel(1)).toBe("Review 1 change…");
    expect(reviewLabel(3)).toBe("Review 3 changes…");
    expect(dialogTitle(1)).toBe("Review 1 change");
    expect(dialogTitle(3)).toBe("Review 3 changes");
    expect(confirmLabel(1)).toBe("Yes, allow this access");
    expect(confirmLabel(3)).toBe("Yes, apply all 3");
  });
});

describe("the confirm token frame", () => {
  it("reads only a confirm.token frame with a 64-hex token", () => {
    expect(parseTokenFrame(frame("req-1", TOKEN))).toEqual({ requestId: "req-1", token: TOKEN });
    expect(parseTokenFrame(frame("req-1", "short"))).toBeNull();
    expect(parseTokenFrame(frame("", TOKEN))).toBeNull();
    expect(parseTokenFrame(JSON.stringify({ kind: "run.started", data: { requestId: "r", token: TOKEN } }))).toBeNull();
    expect(parseTokenFrame("not json")).toBeNull();
  });
});

describe("the token waiter", () => {
  it("holds a token that arrived before its request was answered, and gives it once", async () => {
    const waiter = new TokenWaiter();
    waiter.receive(parseTokenFrame(frame("req-1", TOKEN))!);
    expect(await waiter.wait("req-1", 50)).toBe(true);
    expect(waiter.take("req-1")).toBe(TOKEN);
    expect(waiter.take("req-1")).toBeNull();
  });

  it("waits for a token that arrives after, and times out without one", async () => {
    const waiter = new TokenWaiter();
    const waiting = waiter.wait("req-2", 1000);
    waiter.receive(parseTokenFrame(frame("req-2", OTHER))!);
    expect(await waiting).toBe(true);
    expect(await waiter.wait("req-3", 10)).toBe(false);
  });

  it("forgets every token on clear and never shows one when printed", () => {
    const waiter = new TokenWaiter();
    waiter.receive(parseTokenFrame(frame("req-1", TOKEN))!);
    expect(JSON.stringify(waiter)).not.toContain(TOKEN);
    expect(String(waiter)).not.toContain(TOKEN);
    waiter.clear();
    expect(waiter.size).toBe(0);
    expect(waiter.take("req-1")).toBeNull();
  });
});

describe("the two calls", () => {
  it("call 1 asks with an empty body and lists each effect sentence; keeping sends nothing", async () => {
    const waiter = new TokenWaiter();
    const { api, calls } = fakeServer([
      () => {
        waiter.receive(parseTokenFrame(frame("req-1", TOKEN))!);
        return json(202, ISSUED);
      },
    ]);
    const started = await startReview(api, waiter, 100);
    // Security review round 1, M1: each sentence keeps its untrusted flag.
    expect(started).toEqual({
      ok: true,
      requestId: "req-1",
      sentences: ISSUED.preview.widenings,
      words: ISSUED.words,
      sourceIdsToType: [],
    });
    expect(calls).toEqual([{ path: "/api/v1/config/reload", method: "POST", body: "{}", csrf: "csrf-1" }]);
    keepCurrentAccess(waiter);
    expect(waiter.size).toBe(0);
    expect(calls).toHaveLength(1);
    // The started review holds no token in its state.
    expect(JSON.stringify(started)).not.toContain(TOKEN);
  });

  it("call 2 sends the token once, and only that request's token", async () => {
    const waiter = new TokenWaiter();
    waiter.receive(parseTokenFrame(frame("req-old", OTHER))!);
    waiter.receive(parseTokenFrame(frame("req-1", TOKEN))!);
    const { api, calls } = fakeServer([() => json(200, { version: 1, reason: "first_load", historyIds: [] })]);
    expect(await confirmReview(api, waiter, "req-1")).toEqual({ ok: true });
    expect(calls).toEqual([
      { path: "/api/v1/config/reload", method: "POST", body: JSON.stringify({ confirmToken: TOKEN }), csrf: "csrf-1" },
    ]);
    // Every other token is forgotten after a confirm, whatever it answered.
    expect(waiter.size).toBe(0);
    // No token left: the confirm is not sent at all.
    expect(await confirmReview(api, waiter, "req-1")).toMatchObject({ ok: false });
    expect(calls).toHaveLength(1);
  });

  // Security review round 1, M2 (story 4.18c): a Reload that sets a Source
  // to `cleanup: delete` names the ids to type on call 1, and call 2 carries
  // the ids the person typed.
  it("call 1 keeps the Source ids to type and its words; call 2 sends the typed ids with the token", async () => {
    const waiter = new TokenWaiter();
    const words = "Deleting dropped files cannot be undone: to confirm, type the id of each Source that will delete them (drops).";
    const { api, calls } = fakeServer([
      () => {
        waiter.receive(parseTokenFrame(frame("req-1", TOKEN))!);
        return json(202, { ...ISSUED, words, sourceIdsToType: ["drops"] });
      },
      () => json(200, { version: 2, reason: "reload", historyIds: [] }),
    ]);
    const started = await startReview(api, waiter, 100);
    expect(started).toMatchObject({ ok: true, words, sourceIdsToType: ["drops"] });
    expect(await confirmReview(api, waiter, "req-1", ["drops"])).toEqual({ ok: true });
    expect(calls[1]!.body).toBe(JSON.stringify({ confirmToken: TOKEN, typedSourceIds: ["drops"] }));
  });

  it("a confirm the server answers with anything but 200 confirmed nothing", async () => {
    const waiter = new TokenWaiter();
    waiter.receive(parseTokenFrame(frame("req-1", TOKEN))!);
    const { api } = fakeServer([() => json(202, ISSUED)]);
    const out = await confirmReview(api, waiter, "req-1");
    expect(out).toMatchObject({ ok: false });
    expect(out.ok ? "" : out.message).toContain("was not confirmed");

    waiter.receive(parseTokenFrame(frame("req-2", TOKEN))!);
    const refused = fakeServer([
      () => json(403, { code: "confirm-token-invalid", message: "This confirmation is not valid for this Reload.", fix: "Choose Reload again." }),
    ]);
    expect(await confirmReview(refused.api, waiter, "req-2")).toEqual({
      ok: false,
      message: "This confirmation is not valid for this Reload.",
      fix: "Choose Reload again.",
    });
  });

  it("call 1 with no token on the socket is refused in words, and nothing is held", async () => {
    const waiter = new TokenWaiter();
    const { api } = fakeServer([() => json(202, ISSUED)]);
    const out = await startReview(api, waiter, 10);
    expect(out).toMatchObject({ ok: false });
    expect(waiter.size).toBe(0);
  });

  it("call 1 that widens nothing (200) or is refused is not a review", async () => {
    const waiter = new TokenWaiter();
    const { api } = fakeServer([
      () => json(200, { version: 2, reason: "reload", historyIds: [] }),
      () => json(409, { code: "websocket-required", message: "Open the app's window first." }),
    ]);
    expect(await startReview(api, waiter, 10)).toMatchObject({ ok: false });
    expect(await startReview(api, waiter, 10)).toEqual({ ok: false, message: "Open the app's window first." });
  });
});

describe("where the shell opens", () => {
  it("opens the held page first while the project is held, and shows the banner elsewhere", () => {
    expect(landingPath(true, "/")).toBe("/hold");
    expect(landingPath(false, "/")).toBe("/");
    expect(landingPath(false, "/hold")).toBe("/");
    expect(showBanner(true, "/")).toBe(true);
    expect(showBanner(true, "/hold")).toBe(false);
    expect(showBanner(false, "/")).toBe(false);
  });
});
