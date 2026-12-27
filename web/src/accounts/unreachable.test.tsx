// @vitest-environment happy-dom
// Story 5.30 (DR-468; AD-14): when the app stops answering while the Add
// Account dialog is open, the dialog says so in plain words and names no
// terminal, command or tool. The words are the Account dialogs' own; the
// shared `UNREACHABLE` text stays as the sign-in page and the cards show it.
// Written first.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import { UNREACHABLE } from "../api/session";
import { DialogRoot } from "../app/DialogRoot";
import { TokenWaiter } from "../confirm/confirm";
import { AccountsPage } from "../pages/AccountsPage";

const CANARY = "sk-ant-canary-unreach-5a30-WXYZ";
const CARD: AccountCardDto = {
  id: "cloud",
  provider: "anthropic",
  name: "cloud",
  onThisMac: false,
  host: "api.anthropic.com",
  key: "••••••••WXYZ",
  state: "ready",
  words: null,
  models: [],
  usedBy: [],
  action: "Replace key…",
  baseUrl: null,
  canChange: true,
  builtIn: false,
};
const LOST: Answer<unknown> = { ok: false, error: UNREACHABLE };
const NEVER_SAID = ["agentic ", "terminal", "command"];

function rig() {
  const waiter = new TokenWaiter();
  const calls: Array<{ path: string; body: Record<string, unknown>; answer(answer: Answer<unknown>): void }> = [];
  const api: Api = {
    get: async <T,>() =>
      ({
        ok: true,
        status: 200,
        data: { cards: [CARD], defaultModel: null, pricesUpdated: null, problem: null, migrate: null },
      }) as Answer<T>,
    post: <T,>(path: string, body: unknown) =>
      new Promise<Answer<T>>((resolve) =>
        calls.push({
          path,
          body: { ...(body as Record<string, unknown>) },
          answer: resolve as (answer: Answer<unknown>) => void,
        }),
      ),
  };
  render(
    <>
      <AccountsPage api={api} waiter={waiter} />
      <DialogRoot />
    </>,
  );
  const answer = (n: number, over: Answer<unknown>) => act(async () => calls[n]!.answer(over));
  const token = (n: number) => act(async () => waiter.receive({ requestId: `r${n}`, token: String(n).padStart(64, "0") }));
  const issue = async (n: number) => {
    await answer(n, {
      ok: true,
      status: 202,
      data: {
        requestId: `r${n}`,
        expiresAt: new Date(Date.now() + 120_000).toISOString(),
        sentence: "What is confirmed.",
        hostWords: "Calls will go to api.anthropic.com",
        key: "new",
      },
    });
    await token(n);
  };
  return { calls, answer, issue, waiter };
}

const type = (dialog: HTMLElement, label: string, value: string) =>
  fireEvent.change(within(dialog).getByLabelText(label), { target: { value } });
const press = (dialog: HTMLElement, name: string) =>
  act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name }));
  });

async function openAdd(): Promise<HTMLElement> {
  fireEvent.click(await screen.findByRole("button", { name: "Add Account" }));
  const dialog = await screen.findByRole("dialog", { name: "Add an Account" });
  type(dialog, "Provider", "anthropic");
  type(dialog, "Id", "cloud");
  await press(dialog, "Continue");
  return dialog;
}

/** What the dialog's error says, once it is there. */
async function said(dialog: HTMLElement): Promise<string> {
  const text = (await within(dialog).findByRole("alert")).textContent;
  expect(text).toMatch(/not answering/i);
  expect(text).toMatch(/open the app again/i);
  expect(text).toMatch(/reload this page/i);
  for (const word of NEVER_SAID) expect(dialog.textContent.toLowerCase()).not.toContain(word);
  return text;
}

beforeEach(() => void vi.useFakeTimers({ toFake: ["Date"] }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("the Add Account dialog when the app stops answering", () => {
  it("says it plainly at its first call, and keeps what was typed", async () => {
    const { answer } = rig();
    const dialog = await openAdd();
    await answer(0, LOST);
    await said(dialog);
    expect(within(dialog).getByLabelText<HTMLInputElement>("Id").value).toBe("cloud");
    expect(within(dialog).getByLabelText<HTMLSelectElement>("Provider").value).toBe("anthropic");
  });

  it("says it plainly at the new-key check", async () => {
    const { answer, issue } = rig();
    const dialog = await openAdd();
    await issue(0);
    await act(async () => {
      fireEvent.click(within(dialog).getByLabelText("Check the key with the provider"));
    });
    await answer(1, LOST);
    await said(dialog);
  });

  it("says it plainly at the confirmed call, and loses only the key", async () => {
    const { answer, issue, calls } = rig();
    const dialog = await openAdd();
    await issue(0);
    type(dialog, "Key", CANARY);
    type(dialog, "Type cloud to confirm", "cloud");
    await press(dialog, "Add");
    expect(calls[1]!.body.typedId).toBe("cloud");
    await answer(1, LOST);
    await said(dialog);
    expect(within(dialog).getByLabelText<HTMLInputElement>("Type cloud to confirm").value).toBe("cloud");
    expect(within(dialog).getByLabelText<HTMLInputElement>("Key").value).toBe("");
    expect(dialog.innerHTML).not.toContain(CANARY);
  });

  it("leaves the shared words alone, for the sign-in page and its code", () => {
    expect(UNREACHABLE.code).toBe("unreachable");
    expect(UNREACHABLE.message).toBe("Could not reach the local server.");
    expect(UNREACHABLE.fix).toBe("Check that `agentic serve` is still running, then reload this page.");
  });
});

describe("Replace key when the app stops answering", () => {
  it("still tells a lost answer from a refusal, in the same plain words", async () => {
    const { calls, answer, issue } = rig();
    fireEvent.click(await screen.findByRole("button", { name: "Replace key…" }));
    const dialog = await screen.findByRole("dialog", { name: "Replace the key of cloud" });
    await issue(0);
    type(dialog, "New key", CANARY);
    type(dialog, "Type cloud to confirm", "cloud");
    type(dialog, "Type yes to replace it", "yes");
    await press(dialog, "Replace key");
    await answer(1, LOST);
    const text = await said(dialog);
    expect(text).toContain("may already have been replaced");
    expect(calls.every((c) => c.path === "/api/v1/accounts/replace-key")).toBe(true);
  });
});
