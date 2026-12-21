// Story 5.1 (AD-13): how the page signs in. The server issues a launch code
// to the browser `agentic serve` opens, in the URL fragment; a failed
// exchange invalidates every outstanding code, so only a well-formed code is
// ever sent, once, and the fragment is stripped at once.
import { describe, expect, it } from "vitest";
import { pairWithCode, signInFromLocation, type SignInEnv } from "./session";

const CODE = "ab".repeat(32);
const ITEM = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";

interface Call {
  path: string;
  method: string;
  body: unknown;
}

function env(hash: string, answer: (path: string) => Response): { env: SignInEnv; calls: Call[]; urls: string[] } {
  const calls: Call[] = [];
  const urls: string[] = [];
  return {
    calls,
    urls,
    env: {
      hash,
      pathname: "/",
      replaceUrl: (url) => urls.push(url),
      fetch: async (input, init) => {
        const path = String(input);
        calls.push({ path, method: init?.method ?? "GET", body: init?.body ? JSON.parse(String(init.body)) : null });
        return answer(path);
      },
    },
  };
}

const ok = () => new Response(JSON.stringify({ csrf: "csrf-value" }), { status: 200 });

describe("signInFromLocation", () => {
  it("exchanges a well-formed launch code once at /api/v1/session and strips the fragment", async () => {
    const t = env(`#code=${CODE}`, ok);
    const r = await signInFromLocation(t.env);
    expect(r).toEqual({ kind: "signed-in", csrf: "csrf-value", pendingItem: null });
    expect(t.calls).toEqual([{ path: "/api/v1/session", method: "POST", body: { code: CODE } }]);
    expect(t.urls).toEqual(["/"]);
  });

  it("never sends a malformed or missing code (a failed exchange would invalidate the real one)", async () => {
    for (const hash of ["", "#", "#code=abc", `#code=${CODE.toUpperCase()}`, `#code=${CODE}0`, "#code=" + "g".repeat(64)]) {
      const t = env(hash, ok);
      const r = await signInFromLocation(t.env);
      expect(r, hash).toEqual({ kind: "needs-pairing", pendingItem: null });
      expect(t.calls, hash).toEqual([]);
      expect(t.urls, hash).toEqual(["/"]);
    }
  });

  it("keeps an Inbox item id only when it is a canonical lowercase UUID", async () => {
    const good = await signInFromLocation(env(`#code=${CODE}&item=${ITEM}`, ok).env);
    expect(good).toMatchObject({ kind: "signed-in", pendingItem: ITEM });
    const bad = await signInFromLocation(env(`#code=${CODE}&item=${ITEM.toUpperCase()}`, ok).env);
    expect(bad).toMatchObject({ kind: "signed-in", pendingItem: null });
    const junk = await signInFromLocation(env(`#code=${CODE}&item=../../x`, ok).env);
    expect(junk).toMatchObject({ pendingItem: null });
  });

  it("shows the envelope's words and fix when the exchange is refused", async () => {
    const refused = () =>
      new Response(JSON.stringify({ code: "launch-code-invalid", message: "That launch code is no longer valid.", fix: "Run `agentic open`." }), {
        status: 401,
      });
    const r = await signInFromLocation(env(`#code=${CODE}`, refused).env);
    expect(r).toEqual({
      kind: "failed",
      message: "That launch code is no longer valid.",
      fix: "Run `agentic open`.",
      pendingItem: null,
    });
  });

  it("says so in words when the server cannot be reached", async () => {
    const t = env(`#code=${CODE}`, ok);
    t.env.fetch = async () => {
      throw new TypeError("Failed to fetch");
    };
    const r = await signInFromLocation(t.env);
    expect(r.kind).toBe("failed");
    expect(r).toMatchObject({ message: expect.stringContaining("reach") });
  });
});

describe("pairWithCode", () => {
  it("trims and upper-cases the typed pairing code and posts it to /api/v1/pair", async () => {
    const t = env("", ok);
    const r = await pairWithCode(t.env, "  abcd2345 \n", null);
    expect(r).toEqual({ kind: "signed-in", csrf: "csrf-value", pendingItem: null });
    expect(t.calls).toEqual([{ path: "/api/v1/pair", method: "POST", body: { code: "ABCD2345" } }]);
  });

  it("does not send an empty code", async () => {
    const t = env("", ok);
    const r = await pairWithCode(t.env, "   ", null);
    expect(r).toMatchObject({ kind: "failed" });
    expect(t.calls).toEqual([]);
  });

  it("carries the refusal's message and fix", async () => {
    const refused = () =>
      new Response(JSON.stringify({ code: "pairing-code-invalid", message: "That pairing code is not right.", fix: "Press Enter in the terminal for a new one." }), {
        status: 401,
      });
    const r = await pairWithCode(env("", refused).env, "ABCD2345", ITEM);
    expect(r).toEqual({
      kind: "failed",
      message: "That pairing code is not right.",
      fix: "Press Enter in the terminal for a new one.",
      pendingItem: ITEM,
    });
  });
});
