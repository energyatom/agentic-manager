// @vitest-environment happy-dom
// Story 5.31 (DR-464, DR-471; RULE-20): only the wizard's "+ OpenAI-compatible
// URL" opens the Add Account dialog with a provider chosen, at the address.
// Opening it sends nothing, and the key field is emptied however the dialog
// closes, as Replace key does. Written first.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import { UNREACHABLE } from "../api/session";
import { DialogRoot } from "../app/DialogRoot";
import { TokenWaiter } from "../confirm/confirm";
import { AccountsPage } from "../pages/AccountsPage";
import { ModelsStep } from "../wizard/ModelsStep";

const CANARY = "sk-ant-canary-add-5a31-WXYZ";
const COMPATIBLE = "+ OpenAI-compatible URL";

function rig(where: "accounts" | "wizard") {
  const waiter = new TokenWaiter();
  const gets: string[] = [];
  const calls: Array<(answer: Answer<unknown>) => void> = [];
  const api: Api = {
    get: async <T,>(path: string) => {
      gets.push(path);
      const data = { cards: [], defaultModel: null, pricesUpdated: null, problem: null, migrate: null };
      return { ok: true, status: 200, data } as Answer<T>;
    },
    post: <T,>() => new Promise<Answer<T>>((resolve) => calls.push(resolve as (answer: Answer<unknown>) => void)),
  };
  render(
    <>
      {where === "accounts" ? (
        <AccountsPage api={api} waiter={waiter} />
      ) : (
        <ModelsStep api={api} waiter={waiter} builtIn={[]} onStatus={() => {}} />
      )}
      <DialogRoot />
    </>,
  );
  const answer = (n: number, given: Answer<unknown>) => act(async () => calls[n]!(given));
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
    await act(async () => waiter.receive({ requestId: `r${n}`, token: String(n).padStart(64, "0") }));
  };
  return { gets, calls, answer, issue };
}

const press = (scope: HTMLElement, name: string | RegExp) =>
  act(async () => {
    fireEvent.click(within(scope).getByRole("button", { name }));
  });
const type = (dialog: HTMLElement, label: string, value: string) =>
  fireEvent.change(within(dialog).getByLabelText(label), { target: { value } });
const provider = (dialog: HTMLElement) => within(dialog).getByLabelText<HTMLSelectElement>("Provider");
const address = (dialog: HTMLElement) => within(dialog).queryByLabelText<HTMLInputElement>("Server URL");

async function open(button: string): Promise<HTMLElement> {
  await press(document.body, button);
  return screen.getByRole("dialog", { name: "Add an Account" });
}

/** Step 2 of the wizard, its key row open. */
async function wizard() {
  const r = rig("wizard");
  await act(async () => {});
  await press(document.body, /Add a key later/);
  return r;
}

/** The Accounts page. */
async function accounts() {
  const r = rig("accounts");
  await act(async () => {});
  return r;
}

afterEach(cleanup);

describe("which provider is chosen", () => {
  it("is OpenAI-compatible from its own button, with the focus in the address and nothing sent", async () => {
    const { gets, calls } = await wizard();
    const before = gets.length;
    const dialog = await open(COMPATIBLE);
    expect(provider(dialog).value).toBe("openai-compatible");
    expect(address(dialog)).not.toBeNull();
    expect(document.activeElement).toBe(address(dialog));
    expect(calls).toEqual([]);
    expect(gets).toHaveLength(before);
  });

  it("can still be changed there, and the focus stays with the choice", async () => {
    await wizard();
    const dialog = await open(COMPATIBLE);
    expect(provider(dialog).value).toBe("openai-compatible");
    provider(dialog).focus();
    type(dialog, "Provider", "anthropic");
    expect(provider(dialog).value).toBe("anthropic");
    expect(address(dialog)).toBeNull();
    type(dialog, "Provider", "openai-compatible");
    expect(address(dialog)).not.toBeNull();
    expect(document.activeElement).toBe(provider(dialog));
  });

  it("is none from Add API key, also after the other button was used", async () => {
    const { calls } = await wizard();
    expect(provider(await open("Add API key")).value).toBe("");
    await press(document.body, "Cancel");
    await open(COMPATIBLE);
    await press(document.body, "Cancel");
    const dialog = await open("Add API key");
    expect(provider(dialog).value).toBe("");
    expect(address(dialog)).toBeNull();
    expect(calls).toEqual([]);
  });

  it("is none from the Accounts page", async () => {
    const { calls } = await accounts();
    const dialog = await open("Add Account");
    expect(provider(dialog).value).toBe("");
    expect(address(dialog)).toBeNull();
    expect(calls).toEqual([]);
  });
});

describe("the typed key", () => {
  /** The dialog opened and taken to its second step by call `n`. */
  async function toKey(issue: (n: number) => Promise<void>, n: number) {
    const dialog = await open("Add Account");
    type(dialog, "Provider", "anthropic");
    type(dialog, "Id", "cloud");
    await press(dialog, "Continue");
    await issue(n);
    return dialog;
  }

  /** The same, with the canary typed as its key. */
  async function withKey() {
    const r = await accounts();
    const dialog = await toKey(r.issue, 0);
    const field = within(dialog).getByLabelText<HTMLInputElement>("Key");
    type(dialog, "Key", CANARY);
    expect(field.value).toBe(CANARY);
    return { ...r, dialog, field };
  }

  it.each<[string, (dialog: HTMLElement) => void]>([
    ["Cancel", (dialog) => fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }))],
    ["Escape", (dialog) => fireEvent(dialog, new Event("cancel", { cancelable: true }))],
  ])("is emptied when %s closes the dialog, and is not there when it opens again", async (_, close) => {
    const { issue, dialog, field } = await withKey();
    await act(async () => close(dialog));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(field.value).toBe("");
    const again = await toKey(issue, 1);
    expect(within(again).getByLabelText<HTMLInputElement>("Key").value).toBe("");
    expect([...document.querySelectorAll("input")].map((input) => input.value).join()).not.toContain(CANARY);
  });

  it("is emptied when a refused call takes the dialog back to its first step", async () => {
    const { answer, dialog, field } = await withKey();
    await act(async () => {
      fireEvent.click(within(dialog).getByLabelText("Check the key with the provider"));
    });
    expect(field.value, "asking again keeps it").toBe(CANARY);
    await answer(1, { ok: false, error: UNREACHABLE });
    expect(within(dialog).queryByLabelText("Key")).toBeNull();
    expect(field.value).toBe("");
  });
});
