// Story 5.27 (DR-443; AD-15, AD-16): a dialog closed before its confirmed call
// is sent never sends it, and its late answers leave a newer dialog's token
// alone. Here on `calls.ts` with every answer held back and a fake clock; on
// each dialog in dialogs.test.tsx. Written first.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import type { AccountIssuedDto } from "../api/generated/AccountIssuedDto";
import { TOKEN_WAIT_MS, TokenWaiter } from "../confirm/confirm";
import { ask, confirm, REPLACE_PATH } from "./calls";

const CANARY = "sk-ant-canary-calls-5a27-QRST";
const BODY = { id: "cloud", checkKey: true };
const EXTRA = { typedId: "cloud", yes: true, key: CANARY };
const LIFE_MS = 120_000;
const tokenOf = (n: number) => String(n).padStart(64, "0");

const issued = (n: number, over: Partial<AccountIssuedDto> = {}) =>
  ({
    requestId: `r${n}`,
    expiresAt: new Date(Date.now() + LIFE_MS).toISOString(),
    sentence: "Replacing the key of cloud.",
    hostWords: "Calls will go to api.anthropic.com",
    ...over,
  }) as AccountIssuedDto;

/** Every call waits until the test answers it. */
function rig() {
  const waiter = new TokenWaiter();
  const calls: Array<{ body: Record<string, unknown>; answer(answer: Answer<unknown>): void }> = [];
  const api = {
    post: (_: string, body: unknown) =>
      new Promise((resolve) => calls.push({ body: body as Record<string, unknown>, answer: resolve })),
  } as unknown as Api;
  const issue = (at: number, n: number, over: Partial<AccountIssuedDto> = {}) =>
    calls[at]!.answer({ ok: true, status: 202, data: issued(n, over) });
  const receive = (n: number) => waiter.receive({ requestId: `r${n}`, token: tokenOf(n) });
  const confirmed = () => calls.filter((call) => call.body.confirmToken !== undefined);
  return { waiter, api, calls, issue, receive, confirmed };
}

/** Lets everything that can go on without the clock go on. */
const settle = () => vi.advanceTimersByTimeAsync(0);

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

describe("a confirmation whose dialog was closed during the renewal", () => {
  function nearlyOver() {
    const r = rig();
    const closed = new AbortController();
    const shown = issued(1);
    r.receive(1);
    vi.setSystemTime(Date.now() + LIFE_MS - 4_000);
    const extra: Partial<typeof EXTRA> = { ...EXTRA };
    const sent = confirm(r.api, r.waiter, REPLACE_PATH, BODY, shown, extra, closed.signal);
    return { ...r, closed, sent, extra };
  }

  it("lets go of the typed key at once, however long the answer takes", () => {
    const { closed, extra } = nearlyOver();
    expect(extra.key, "still open").toBe(CANARY);
    closed.abort();
    expect(JSON.stringify(extra)).not.toContain(CANARY);
  });

  it("sends nothing when it was closed before the answer", async () => {
    const { calls, closed, sent, issue, receive, waiter } = nearlyOver();
    closed.abort();
    issue(0, 2);
    receive(2);
    await settle();
    expect(calls.map((call) => call.body)).toEqual([BODY]);
    expect(await sent).toEqual({ kind: "closed" });
    expect(waiter.size, "its token is forgotten").toBe(0);
  });

  it("sends nothing when it was closed between the answer and the token", async () => {
    const { calls, closed, sent, issue, receive, waiter } = nearlyOver();
    issue(0, 2);
    await settle();
    closed.abort();
    receive(2);
    await settle();
    expect(calls.map((call) => call.body)).toEqual([BODY]);
    expect(await sent).toEqual({ kind: "closed" });
    expect(waiter.size, "its token is forgotten").toBe(0);
  });

  it("has nothing to say when its token never comes, or the connection was lost", async () => {
    const late = nearlyOver();
    late.closed.abort();
    late.issue(0, 2);
    await vi.advanceTimersByTimeAsync(TOKEN_WAIT_MS);
    expect(await late.sent).toEqual({ kind: "closed" });

    const lost = nearlyOver();
    lost.closed.abort();
    lost.calls[0]!.answer({ ok: false, error: { code: "unreachable", message: "Lost." } as never });
    expect(await lost.sent).toEqual({ kind: "closed" });
  });

  it("leaves a newer dialog's token in place, for the newer dialog to use", async () => {
    const { api, calls, closed, issue, receive, waiter } = nearlyOver();
    closed.abort();
    const open = new AbortController().signal;
    const asked = ask(api, waiter, REPLACE_PATH, BODY, open);
    issue(1, 3);
    receive(3);
    const newer = await asked;
    issue(0, 2);
    receive(2);
    await settle();
    expect(calls, "the closed one sends nothing").toHaveLength(2);
    expect(waiter.size, "the newer one's alone").toBe(1);
    if (newer.kind !== "asked") throw new Error(newer.kind);
    void confirm(api, waiter, REPLACE_PATH, BODY, newer.issued, EXTRA, open);
    expect(calls).toHaveLength(3);
    expect(calls[2]!.body.confirmToken).toBe(tokenOf(3));
  });
});

describe("a first call whose dialog was closed", () => {
  it("forgets its own late token and no other", async () => {
    const { api, issue, receive, waiter } = rig();
    const closed = new AbortController();
    void ask(api, waiter, REPLACE_PATH, BODY, closed.signal);
    closed.abort();
    void ask(api, waiter, REPLACE_PATH, BODY, new AbortController().signal);
    issue(1, 2);
    receive(2);
    issue(0, 1);
    receive(1);
    await settle();
    expect(waiter.size).toBe(1);
    expect(waiter.take("r2")).toBe(tokenOf(2));
  });
});

describe("a confirmation whose dialog stays open", () => {
  it("renews a token that is nearly over, and confirms once with the new one", async () => {
    const { api, calls, issue, receive, waiter, confirmed } = rig();
    const shown = issued(1);
    receive(1);
    vi.setSystemTime(Date.now() + LIFE_MS - 4_000);
    const sent = confirm(api, waiter, REPLACE_PATH, BODY, shown, EXTRA, new AbortController().signal);
    issue(0, 2);
    receive(2);
    await settle();
    expect(confirmed().map((call) => call.body)).toEqual([{ ...BODY, ...EXTRA, confirmToken: tokenOf(2) }]);
    calls[1]!.answer({ ok: true, status: 200, data: {} });
    expect((await sent).kind).toBe("done");
    expect(calls).toHaveLength(2);
    expect(waiter.size).toBe(0);
  });

  it("keeps no hold on the typed key after the renewal, through the dialog's signal", async () => {
    const { api, issue, receive, waiter } = rig();
    const closed = new AbortController();
    const extra = { ...EXTRA };
    const shown = issued(1);
    vi.setSystemTime(Date.now() + LIFE_MS - 4_000);
    const sent = confirm(api, waiter, REPLACE_PATH, BODY, shown, extra, closed.signal);
    issue(0, 2, { sentence: "Another sentence." });
    receive(2);
    await sent;
    closed.abort();
    // Nothing the signal still holds reaches `extra`: it is as it was given.
    expect(extra).toEqual(EXTRA);
  });

  it("does not confirm a sentence that changed", async () => {
    const { api, issue, receive, waiter, confirmed } = rig();
    const shown = issued(1);
    vi.setSystemTime(Date.now() + LIFE_MS - 4_000);
    const sent = confirm(api, waiter, REPLACE_PATH, BODY, shown, EXTRA, new AbortController().signal);
    issue(0, 2, { sentence: "Another sentence." });
    receive(2);
    expect((await sent).kind).toBe("changed");
    expect(confirmed()).toEqual([]);
  });
});
