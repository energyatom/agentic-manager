// @vitest-environment happy-dom
// Story 5.3 (AD-15, AD-16): the banner's Reload is the one UI-class reload
// call. A change that widens nothing is taken in by call 1 (200); one that
// widens answers 202 and goes through the two-step confirmation exactly as
// the held page does (story 5.20's calls). Written first.
import { describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import { reloadOutside, TokenWaiter } from "./confirm";

const TOKEN = "ab".repeat(32);

function api(answer: Answer<unknown>): { api: Api; posts: Array<{ path: string; body: unknown }> } {
  const posts: Array<{ path: string; body: unknown }> = [];
  return {
    posts,
    api: {
      get: async () => ({ ok: false, error: { code: "x", message: "x" } as never }),
      post: async <T,>(path: string, body: unknown) => {
        posts.push({ path, body });
        return answer as Answer<T>;
      },
    },
  };
}

describe("the banner's Reload", () => {
  it("takes a change that widens nothing in with one call", async () => {
    const { api: a, posts } = api({ ok: true, status: 200, data: { files: ["seats/alpha.md"] } });
    const out = await reloadOutside(a, new TokenWaiter(), 50);
    expect(out).toEqual({ kind: "taken-in" });
    expect(posts).toEqual([{ path: "/api/v1/config/reload", body: {} }]);
  });

  it("a change that widens waits for its token on the socket and hands back what to review", async () => {
    const waiter = new TokenWaiter();
    const { api: a } = api({
      ok: true,
      status: 202,
      data: {
        requestId: "r1",
        words: "Taking these changes in widens access in 1 way(s); read each before you confirm.",
        preview: { diff: { text: "d", label: "l", untrusted: true }, words: "w", widenings: [{ text: "Lets alpha reach example.org.", label: "w0", untrusted: true }] },
      },
    });
    waiter.receive({ requestId: "r1", token: TOKEN });
    const out = await reloadOutside(a, waiter, 50);
    expect(out).toEqual({
      kind: "review",
      requestId: "r1",
      sentences: [{ text: "Lets alpha reach example.org.", label: "w0", untrusted: true }],
      words: "Taking these changes in widens access in 1 way(s); read each before you confirm.",
      sourceIdsToType: [],
    });
  });

  it("with no token arriving, nothing can be confirmed and it says so", async () => {
    const { api: a } = api({ ok: true, status: 202, data: { requestId: "r2", words: "w", preview: null } });
    const out = await reloadOutside(a, new TokenWaiter(), 10);
    expect(out.kind).toBe("refused");
    if (out.kind === "refused") expect(out.message).toContain("did not reach this window");
  });

  it("a refusal keeps the server's words and fix", async () => {
    const { api: a } = api({
      ok: false,
      error: { code: "config-invalid", message: "Refused: the config on disk has errors.", fix: "Fix each file the words name, then Reload again." } as never,
    });
    const out = await reloadOutside(a, new TokenWaiter(), 10);
    expect(out).toEqual({
      kind: "refused",
      message: "Refused: the config on disk has errors.",
      fix: "Fix each file the words name, then Reload again.",
    });
  });
});
