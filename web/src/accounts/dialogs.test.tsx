// @vitest-environment happy-dom
// Story 5.27 (DR-443; AD-15, AD-16): each Account dialog, on the Accounts page,
// closed while its first call or the renewal of its token is under way. The
// confirmed call is then never sent, and a dialog opened since keeps its own
// token. Every answer is held back until the test gives it, its token comes
// apart from it, and the clock is the test's. Written first.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import { DialogRoot } from "../app/DialogRoot";
import { TokenWaiter } from "../confirm/confirm";
import { AccountsPage } from "../pages/AccountsPage";

const CANARY = "sk-ant-canary-dialogs-5a27-QRST";
/** A token lives two minutes; with four seconds left it is asked for again. */
const TO_NEARLY_OVER_MS = 116_000;
const tokenOf = (n: number) => String(n).padStart(64, "0");

const CARD: AccountCardDto = {
  id: "cloud",
  provider: "anthropic",
  name: "cloud",
  onThisMac: false,
  host: "api.anthropic.com",
  key: "••••••••QRST",
  state: "ready",
  words: null,
  models: [],
  usedBy: [],
  action: "Replace key…",
  baseUrl: null,
  canChange: true,
  builtIn: false,
};
/** Story 5.5b: the project has its old Accounts file, so Migrate… is there. */
const OFFER = { words: "The old Accounts file is still here.", rollback: false };

type Body = Record<string, unknown>;

function rig() {
  const waiter = new TokenWaiter();
  const calls: Array<{ path: string; body: Body; answer(answer: Answer<unknown>): void }> = [];
  const api: Api = {
    get: async <T,>() =>
      ({
        ok: true,
        status: 200,
        data: { cards: [CARD], defaultModel: null, pricesUpdated: null, problem: null, migrate: OFFER },
      }) as Answer<T>,
    post: <T,>(path: string, body: unknown) =>
      new Promise<Answer<T>>((resolve) =>
        calls.push({ path, body: { ...(body as Body) }, answer: resolve as (answer: Answer<unknown>) => void }),
      ),
  };
  render(
    <>
      <AccountsPage api={api} waiter={waiter} />
      <DialogRoot />
    </>,
  );
  return {
    waiter,
    calls,
    /** The answer to call `n`, a first call or a renewal. */
    issue: (n: number, over: object = {}) =>
      act(async () => {
        const data = {
          requestId: `r${n}`,
          expiresAt: new Date(Date.now() + 120_000).toISOString(),
          sentence: "What is confirmed.",
          hostWords: "Calls will go to api.anthropic.com",
          key: "new",
          ...over,
        };
        calls[n]!.answer({ ok: true, status: 202, data });
      }),
    /** Its token, on the socket. */
    token: (n: number) => act(async () => waiter.receive({ requestId: `r${n}`, token: tokenOf(n) })),
    answer: (n: number, answer: Answer<unknown>) => act(async () => calls[n]!.answer(answer)),
  };
}

const type = (dialog: HTMLElement, label: string, value: string) =>
  fireEvent.change(within(dialog).getByLabelText(label), { target: { value } });
const press = (dialog: HTMLElement, name: string) =>
  act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name }));
  });
const close = (dialog: HTMLElement) => press(dialog, "Cancel");

interface Kind {
  name: string;
  /** Opens it, up to its first call. */
  open(): Promise<HTMLElement>;
  /** Types what it asks for and presses its button. */
  confirm(dialog: HTMLElement): Promise<void>;
}

async function opened(button: string, title: string): Promise<HTMLElement> {
  fireEvent.click(await screen.findByRole("button", { name: button }));
  return screen.findByRole("dialog", { name: title });
}

const KINDS: Kind[] = [
  {
    name: "Add",
    open: async () => {
      const dialog = await opened("Add Account", "Add an Account");
      type(dialog, "Provider", "anthropic");
      type(dialog, "Id", "cloud");
      await press(dialog, "Continue");
      return dialog;
    },
    confirm: async (dialog) => {
      type(dialog, "Key", CANARY);
      type(dialog, "Type cloud to confirm", "cloud");
      await press(dialog, "Add");
    },
  },
  {
    name: "Remove",
    open: () => opened("Remove", "Remove cloud"),
    confirm: async (dialog) => {
      type(dialog, "Type cloud to confirm", "cloud");
      type(dialog, "Type yes to remove it", "yes");
      await press(dialog, "Remove");
    },
  },
  {
    name: "Replace key",
    open: () => opened("Replace key…", "Replace the key of cloud"),
    confirm: async (dialog) => {
      type(dialog, "New key", CANARY);
      type(dialog, "Type cloud to confirm", "cloud");
      type(dialog, "Type yes to replace it", "yes");
      await press(dialog, "Replace key");
    },
  },
  {
    name: "Change",
    open: async () => {
      const dialog = await opened("Change…", "Change cloud");
      await press(dialog, "Continue");
      return dialog;
    },
    confirm: async (dialog) => {
      type(dialog, "New key", CANARY);
      type(dialog, "Type cloud to confirm", "cloud");
      type(dialog, "Type yes to change it", "yes");
      await press(dialog, "Change");
    },
  },
  {
    name: "Migrate",
    open: () => opened("Migrate…", "Move the old Accounts file to this Mac"),
    confirm: async (dialog) => {
      type(dialog, "Type yes to move it", "yes");
      await press(dialog, "Migrate");
    },
  },
];
const PAIRS = KINDS.flatMap((first) => KINDS.map((second) => ({ name: `${second.name} after ${first.name}`, first, second })));

beforeEach(() => {
  // Only the date: Testing Library waits on real timers.
  vi.useFakeTimers({ toFake: ["Date"] });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

/** `kind` confirmed with its token nearly over: call 1 is the renewal, held back. */
async function renewing(kind: Kind) {
  const r = rig();
  const dialog = await kind.open();
  await r.issue(0);
  await r.token(0);
  vi.setSystemTime(Date.now() + TO_NEARLY_OVER_MS);
  await kind.confirm(dialog);
  expect(r.calls, "the renewal").toHaveLength(2);
  expect(r.calls[1]!.body).toEqual(r.calls[0]!.body);
  return { ...r, dialog };
}

describe.each(KINDS)("$name, closed while its token is renewed", (kind) => {
  const nothingMore = ({ calls, waiter }: ReturnType<typeof rig>) => {
    expect(calls, "no confirmed call").toHaveLength(2);
    expect(JSON.stringify(calls)).not.toContain(CANARY);
    expect(waiter.size, "no token is left").toBe(0);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("status").textContent).toBe("");
  };

  it("sends nothing when the answer and its token come after it closed", async () => {
    const r = await renewing(kind);
    await close(r.dialog);
    await r.issue(1);
    await r.token(1);
    nothingMore(r);
  });

  it("sends nothing when only the token comes after it closed", async () => {
    const r = await renewing(kind);
    await r.issue(1);
    await close(r.dialog);
    await r.token(1);
    nothingMore(r);
  });
});

describe.each(KINDS)("$name, left open while its token is renewed", (kind) => {
  it("confirms once, with the new token, and closing it then sends nothing more", async () => {
    const r = await renewing(kind);
    await r.issue(1);
    await r.token(1);
    expect(r.calls).toHaveLength(3);
    expect(r.calls[2]!.body.confirmToken).toBe(tokenOf(1));
    await close(r.dialog);
    await r.answer(2, { ok: true, status: 200, data: { id: "cloud", words: "Done.", entryId: "e1", models: [] } });
    expect(r.calls).toHaveLength(3);
    expect(screen.getByRole("status").textContent, "it was sent, so the page says so").toBe("Done.");
  });

  it("shows a sentence that changed, and does not confirm it", async () => {
    const r = await renewing(kind);
    await r.issue(1, { sentence: "Another sentence." });
    await r.token(1);
    expect(r.calls).toHaveLength(2);
    expect(r.dialog.textContent).toContain("Another sentence.");
    expect(within(r.dialog).getByRole("alert").textContent).toContain("changed");
  });
});

describe.each(PAIRS)("$name was closed", ({ first, second }) => {
  /** The newer dialog has its token (call `mine`); then the closed one's call `late` is answered. */
  async function lateAnswer(r: ReturnType<typeof rig>, mine: number, answerLate: () => Promise<void>) {
    const dialog = await second.open();
    expect(r.calls).toHaveLength(mine + 1);
    await r.issue(mine);
    await r.token(mine);
    const before = dialog.textContent;
    await answerLate();
    expect(r.calls, "the closed one sends nothing").toHaveLength(mine + 1);
    expect(dialog.textContent).toBe(before);
    expect(within(dialog).queryByRole("alert")).toBeNull();
    expect(r.waiter.size, "the newer one's token alone").toBe(1);
    await second.confirm(dialog);
    expect(r.calls).toHaveLength(mine + 2);
    expect(r.calls.at(-1)!.body.confirmToken).toBe(tokenOf(mine));
  }

  it("keeps its token through the first one's late renewal", async () => {
    const r = await renewing(first);
    await close(r.dialog);
    await lateAnswer(r, 2, async () => {
      await r.issue(1);
      await r.token(1);
    });
  });

  it("keeps its token through a late renewal whose sentence changed", async () => {
    const r = await renewing(first);
    await close(r.dialog);
    await lateAnswer(r, 2, async () => {
      await r.issue(1, { sentence: "Another sentence." });
      await r.token(1);
    });
  });

  it("keeps its token when the first one's confirmed call is refused late", async () => {
    const r = await renewing(first);
    await r.issue(1);
    await r.token(1);
    await close(r.dialog);
    await lateAnswer(r, 3, () =>
      r.answer(2, { ok: false, error: { code: "account-failed", message: "The file is locked." } as never }),
    );
  });

  it("keeps its token through the first one's late first call", async () => {
    const r = rig();
    await close(await first.open());
    await lateAnswer(r, 1, async () => {
      await r.issue(0);
      await r.token(0);
    });
  });
});
