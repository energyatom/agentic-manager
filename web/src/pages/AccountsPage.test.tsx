// @vitest-environment happy-dom
// Story 5.5a (EXPERIENCE "Account card"): Models & Costs › Accounts against a
// fake API: each card's state, words and button, the Add dialog's key field
// and its refusals, and the Remove dialog's id and yes. The whole path on a
// real server is web/e2e/accounts.spec.ts. Written first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import type { AccountsDto } from "../api/generated/AccountsDto";
import { DialogRoot } from "../app/DialogRoot";
import { TokenWaiter } from "../confirm/confirm";
import { AccountsPage } from "./AccountsPage";

const CANARY = "sk-ant-canary-page-5a5a-QRST";
const TOKEN = "ab".repeat(32);

const card = (over: Partial<AccountCardDto>): AccountCardDto => ({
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
  action: null,
  ...over,
});

const refusal = (code: string, message: string, details?: unknown): Answer<unknown> => ({
  ok: false,
  error: { code, message, ...(details === undefined ? {} : { details }) } as never,
});
const done = (words: string, models: string[] = []): Answer<unknown> => ({
  ok: true,
  status: 200,
  data: { id: "cloud", words, entryId: "e1", models, keyCheck: "200" },
});

type Body = Record<string, unknown>;

/** The page on a fake API: a first call is answered 202 and its token sent, a second as `confirmed` says. */
function rig(options: {
  cards?: AccountCardDto[];
  page?: Partial<AccountsDto>;
  first?: (body: Body, nth: number) => Answer<unknown> | object;
  confirmed?: (body: Body) => Answer<unknown> | Promise<Answer<unknown>>;
}) {
  const waiter = new TokenWaiter();
  const posts: Array<{ path: string; body: Body }> = [];
  const state = { cards: options.cards ?? [card({})], reads: 0 };
  let asked = 0;
  const api: Api = {
    get: async <T,>() => {
      state.reads += 1;
      const data: AccountsDto = { cards: state.cards, defaultModel: null, pricesUpdated: null, problem: null, ...options.page };
      return { ok: true, status: 200, data } as Answer<T>;
    },
    post: async <T,>(path: string, sent: unknown) => {
      const body = sent as Body;
      posts.push({ path, body: { ...body } });
      if (body.confirmToken !== undefined) return (await options.confirmed!(body)) as Answer<T>;
      asked += 1;
      const answer = options.first?.(body, asked) ?? {};
      if ("ok" in answer) return answer as Answer<T>;
      const requestId = `r${asked}`;
      waiter.receive({ requestId, token: TOKEN });
      const data = {
        requestId,
        expiresAt: new Date(Date.now() + 120_000).toISOString(),
        sentence: "Add cloud.",
        hostWords: "Calls will go to api.anthropic.com",
        key: "new",
        ...answer,
      };
      return { ok: true, status: 202, data } as Answer<T>;
    },
  };
  render(
    <>
      <AccountsPage api={api} waiter={waiter} />
      <DialogRoot />
    </>,
  );
  return { posts, state, waiter };
}

async function toKey() {
  fireEvent.click(await screen.findByRole("button", { name: "Add Account" }));
  const dialog = await screen.findByRole("dialog", { name: "Add an Account" });
  fireEvent.change(within(dialog).getByRole("combobox", { name: "Provider" }), { target: { value: "anthropic" } });
  fireEvent.change(within(dialog).getByRole("textbox", { name: "Id" }), { target: { value: "cloud" } });
  fireEvent.click(within(dialog).getByRole("button", { name: "Continue" }));
  const key = (await within(dialog).findByLabelText("Key")) as HTMLInputElement;
  return { dialog, key };
}

const typeId = (dialog: HTMLElement, id = "cloud") =>
  fireEvent.change(within(dialog).getByRole("textbox", { name: /^Type .* to confirm$/ }), { target: { value: id } });

async function send(dialog: HTMLElement, key: HTMLInputElement) {
  fireEvent.change(key, { target: { value: CANARY } });
  typeId(dialog);
  await act(async () => {
    fireEvent.click(within(dialog).getByRole("button", { name: "Add" }));
  });
}

async function openRemove(name = "Remove") {
  fireEvent.click(await screen.findByRole("button", { name }));
  return screen.findByRole("dialog", { name: "Remove cloud" });
}

afterEach(cleanup);

describe("the Account cards", () => {
  it("show the host, the masked key, the models and who uses the Account", async () => {
    rig({ cards: [card({ models: ["example-large"], usedBy: [{ place: "Lead (co)", fix: "Change Lead's model, then remove" }] })] });
    const list = await screen.findByRole("list", { name: "Accounts" });
    const text = within(list).getByRole("listitem").textContent;
    for (const words of ["api.anthropic.com", "••••••••QRST", "example-large", "Lead (co)"]) expect(text).toContain(words);
    expect(text).not.toContain("On this Mac");
  });

  it("come with the default model, the prices' day and a problem with the Accounts file", async () => {
    rig({ page: { defaultModel: "Work › example-large", pricesUpdated: "2026-11-03", problem: "accounts.yaml cannot be read." } });
    expect(await screen.findByText("Company default model: Work › example-large")).toBeTruthy();
    expect(screen.getByText("Prices from prices.yaml, updated 2026-11-03")).toBeTruthy();
    expect(screen.getByRole("alert").textContent).toBe("accounts.yaml cannot be read.");
    expect(within(screen.getByRole("list", { name: "Accounts" })).getAllByRole("listitem")).toHaveLength(1);
  });

  it("offer Check again and no Remove on a built-in local server, and ask only when pressed", async () => {
    const local = card({ id: "local-lmstudio", name: "LM Studio", onThisMac: true, key: null, state: "no-model", words: "No model is loaded.", action: "Check again" });
    const { state } = rig({ cards: [local] });
    const again = await screen.findByRole("button", { name: "Check again" });
    expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
    expect(state.reads).toBe(1);
    fireEvent.click(again);
    await waitFor(() => expect(state.reads).toBe(2));
  });

  it("say how a refused key is replaced", async () => {
    rig({ cards: [card({ state: "key-refused", words: "Anthropic refused this key.", action: "Replace key…" })] });
    fireEvent.click(await screen.findByRole("button", { name: "Replace key…" }));
    expect((await screen.findByRole("status")).textContent).toContain("agentic accounts change cloud --new-key");
  });

  it("finish an interrupted removal only when it is pressed in the dialog, with nothing to type", async () => {
    const { posts } = rig({
      cards: [card({ state: "unfinished", key: null, words: "Removal unfinished.", action: "Finish removing" })],
      first: () => ({ sentence: "Finishing the removal of cloud.", finish: true }),
      confirmed: () => done("Removed cloud."),
    });
    await screen.findByRole("button", { name: "Finish removing" });
    expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
    const dialog = await openRemove("Finish removing");
    await waitFor(() => expect(dialog.textContent).toContain("Finishing the removal of cloud."));
    expect(posts, "opening it is not the commit").toHaveLength(1);
    expect(posts[0]!.body).toEqual({ id: "cloud", keepKey: false });
    expect(within(dialog).queryByRole("textbox")).toBeNull();
    expect(within(dialog).queryByRole("switch")).toBeNull();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Finish removing" }));
    });
    expect(posts.at(-1)!.body).toEqual({ id: "cloud", keepKey: false, confirmToken: TOKEN });
    expect(posts).toHaveLength(2);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByRole("status").textContent).toContain("Removed cloud.");
  });

  it("ask for the id and a yes when the file still holds the Account whose removal is finished", async () => {
    rig({ cards: [card({ state: "unfinished", key: null, action: "Finish removing" })] });
    const dialog = await openRemove("Finish removing");
    expect(await within(dialog).findByRole("textbox", { name: "Type cloud to confirm" })).toBeTruthy();
    expect(within(dialog).getByRole("textbox", { name: "Type yes to remove it" })).toBeTruthy();
    expect((within(dialog).getByRole("button", { name: "Remove" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("offer Remove, in words, on an Account that only left the file", async () => {
    rig({ cards: [card({ state: "not-in-file", key: null, words: "It is no longer in accounts.yaml." })] });
    const item = within(await screen.findByRole("list", { name: "Accounts" })).getByRole("listitem");
    expect(item.textContent).toContain("Not in the Accounts file");
    const dialog = await openRemove();
    expect(within(dialog).getByRole("textbox", { name: "Type cloud to confirm" })).toBeTruthy();
  });
});

describe("adding an Account", () => {
  it("chooses no provider for the person, and sends no key with the first call", async () => {
    const { posts } = rig({ confirmed: () => done("Added cloud.", ["model-a", "model-b"]) });
    fireEvent.click(await screen.findByRole("button", { name: "Add Account" }));
    expect((screen.getByRole("combobox", { name: "Provider" }) as HTMLSelectElement).value).toBe("");
    expect((screen.getByRole("button", { name: "Continue" }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));

    const { dialog, key } = await toKey();
    expect(posts[0]!.body).toEqual({ id: "cloud", provider: "anthropic", noKey: false, checkKey: true });
    expect(key.type).toBe("password");
    await send(dialog, key);
    expect(posts[1]!.body).toEqual({ ...posts[0]!.body, confirmToken: TOKEN, typedId: "cloud", key: CANARY });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    const said = screen.getByRole("status").textContent;
    expect(said).toContain("Added cloud.");
    expect(said).toContain("model-a, model-b");
  });

  it("needs the id typed exactly", async () => {
    const { posts } = rig({ confirmed: () => done("Added cloud.") });
    const { dialog, key } = await toKey();
    fireEvent.change(key, { target: { value: CANARY } });
    const add = within(dialog).getByRole("button", { name: "Add" }) as HTMLButtonElement;
    expect(add.disabled).toBe(true);
    typeId(dialog, "clou");
    expect(add.disabled).toBe(true);
    fireEvent.submit(add.closest("form")!);
    expect(posts).toHaveLength(1);
    typeId(dialog);
    expect(add.disabled).toBe(false);
  });

  it("asks again when the check is turned off, and keeps what was typed", async () => {
    const { posts } = rig({ confirmed: () => done("Added cloud.") });
    const { dialog, key } = await toKey();
    fireEvent.change(key, { target: { value: CANARY } });
    typeId(dialog);
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Check the key with the provider" }));
    const add = within(dialog).getByRole("button", { name: "Add" }) as HTMLButtonElement;
    expect(add.disabled, "the token on hand is for a checked key").toBe(true);
    await waitFor(() => expect(add.disabled).toBe(false));
    expect(posts[1]!.body).toEqual({ id: "cloud", provider: "anthropic", noKey: false, checkKey: false });
    await act(async () => {
      fireEvent.click(add);
    });
    expect(posts[2]!.body).toEqual({ ...posts[1]!.body, confirmToken: TOKEN, typedId: "cloud", key: CANARY });
  });

  it("offers no check of a key the Keychain already holds", async () => {
    rig({ first: () => ({ key: "same-as-stored" }) });
    const { dialog } = await toKey();
    expect(within(dialog).queryByRole("checkbox")).toBeNull();
  });

  it("adds an Ollama server on another port by its URL, with no key asked for", async () => {
    const { posts } = rig({ first: () => ({ hostWords: "On this Mac · 127.0.0.1:11500", key: "none" }), confirmed: () => done("Added ollama-two.") });
    fireEvent.click(await screen.findByRole("button", { name: "Add Account" }));
    const dialog = await screen.findByRole("dialog", { name: "Add an Account" });
    fireEvent.change(within(dialog).getByRole("combobox", { name: "Provider" }), { target: { value: "ollama" } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Id" }), { target: { value: "ollama-two" } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Server URL" }), { target: { value: "http://127.0.0.1:11500" } });
    expect(within(dialog).queryByRole("checkbox")).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Continue" }));
    await waitFor(() => expect(dialog.textContent).toContain("On this Mac · 127.0.0.1:11500"));
    const asked = { id: "ollama-two", provider: "ollama", noKey: true, baseUrl: "http://127.0.0.1:11500", checkKey: true };
    expect(posts[0]!.body).toEqual(asked);
    expect(within(dialog).queryByLabelText("Key")).toBeNull();
    const id = within(dialog).getByRole("textbox", { name: "Type ollama-two to confirm" });
    expect(document.activeElement).toBe(id);
    typeId(dialog, "ollama-two");
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Add" }));
    });
    expect(posts[1]!.body).toEqual({ ...asked, confirmToken: TOKEN, typedId: "ollama-two" });
    expect(screen.getByRole("status").textContent).toContain("Added ollama-two.");
  });

  it("puts the focus back on Add when an add with no key to type is refused", async () => {
    rig({ first: () => ({ key: "reused" }), confirmed: () => refusal("account-failed", "The file is locked.") });
    fireEvent.click(await screen.findByRole("button", { name: "Add Account" }));
    const dialog = await screen.findByRole("dialog", { name: "Add an Account" });
    fireEvent.change(within(dialog).getByRole("combobox", { name: "Provider" }), { target: { value: "anthropic" } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Id" }), { target: { value: "cloud" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Continue" }));
    const add = await within(dialog).findByRole("button", { name: "Add" });
    typeId(dialog);
    // A browser takes the focus from a button that turns disabled.
    add.blur();
    await act(async () => {
      fireEvent.click(add);
    });
    expect(within(dialog).getByRole("alert").textContent).toContain("The file is locked.");
    await waitFor(() => expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Add" })));
  });

  it("asks about each unusual-looking key again", async () => {
    const { posts } = rig({
      confirmed: (body) =>
        body.keyLooksWrongOk === true ? refusal("key-refused", "That key was refused.") : refusal("key-looks-wrong", "It does not look like a key."),
    });
    const { dialog, key } = await toKey();
    await send(dialog, key);
    fireEvent.click(await within(dialog).findByRole("checkbox", { name: /looks unusual/ }));
    await waitFor(() => expect(posts).toHaveLength(3));
    await send(dialog, within(dialog).getByLabelText("Key") as HTMLInputElement);
    await waitFor(() => expect(posts).toHaveLength(5));
    await send(dialog, within(dialog).getByLabelText("Key") as HTMLInputElement);
    const sent = posts.filter((p) => p.body.confirmToken !== undefined).map((p) => p.body.keyLooksWrongOk);
    expect(sent).toEqual([undefined, true, undefined]);
  });

  it("leaves the check a choice again when the first step comes back", async () => {
    let refused = false;
    rig({
      first: () => (refused ? refusal("account-invalid", "The id is taken.") : {}),
      confirmed: () => {
        refused = true;
        return refusal("key-refused", "That key was refused by Anthropic.");
      },
    });
    const { dialog, key } = await toKey();
    await send(dialog, key);
    refused = false;
    fireEvent.change(await within(dialog).findByRole("combobox", { name: "Provider" }), { target: { value: "openai" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Continue" }));
    const check = (await within(dialog).findByRole("checkbox", { name: "Check the key with the provider" })) as HTMLInputElement;
    expect(check.disabled).toBe(false);
  });

  it("empties the field on a refused key, asks again, and the check cannot be turned off", async () => {
    const { posts } = rig({ confirmed: () => refusal("key-refused", "That key was refused by Anthropic.") });
    const { dialog, key } = await toKey();
    await send(dialog, key);
    expect((await within(dialog).findByRole("alert")).textContent).toContain("That key was refused by Anthropic.");
    expect((within(dialog).getByLabelText("Key") as HTMLInputElement).value).toBe("");
    const check = within(dialog).getByRole("checkbox", { name: "Check the key with the provider" }) as HTMLInputElement;
    expect([check.checked, check.disabled]).toEqual([true, true]);
    expect(document.body.innerHTML).not.toContain(CANARY);
    // A token confirms once: a new first call was made for the next try.
    await waitFor(() => expect(posts).toHaveLength(3));
    expect(posts[2]!.body).toEqual({ id: "cloud", provider: "anthropic", noKey: false, checkKey: true });
  });

  it("asks for a checked key after a skipped one is refused because another was", async () => {
    const { posts } = rig({ confirmed: () => refusal("key-refused", "Anthropic refused a key typed here before.") });
    const { dialog, key } = await toKey();
    fireEvent.click(within(dialog).getByRole("checkbox", { name: "Check the key with the provider" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    await waitFor(() => expect((within(dialog).getByRole("button", { name: "Add" }) as HTMLButtonElement).disabled).toBe(true));
    await act(async () => {});
    await send(dialog, key);
    await waitFor(() => expect(posts).toHaveLength(4));
    expect(posts.map((p) => p.body.checkKey)).toEqual([true, false, false, true]);
  });

  it("takes an unusual-looking key only after a yes to it", async () => {
    const { posts } = rig({
      confirmed: (body) => (body.keyLooksWrongOk === true ? done("Added cloud.") : refusal("key-looks-wrong", "It does not look like a key.")),
    });
    const { dialog, key } = await toKey();
    expect(within(dialog).queryByRole("checkbox", { name: /looks unusual/ })).toBeNull();
    await send(dialog, key);
    fireEvent.click(await within(dialog).findByRole("checkbox", { name: /looks unusual/ }));
    await waitFor(() => expect(posts).toHaveLength(3));
    await send(dialog, within(dialog).getByLabelText("Key") as HTMLInputElement);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(posts.at(-1)!.body.keyLooksWrongOk).toBe(true);
  });

  it("shows a changed sentence instead of confirming it, when the first one ran out", async () => {
    const { posts } = rig({
      first: (_, nth) => (nth === 1 ? { expiresAt: new Date(Date.now() - 1000).toISOString() } : { hostWords: "Calls will go to elsewhere.example" }),
      confirmed: () => done("Added cloud."),
    });
    const { dialog, key } = await toKey();
    await send(dialog, key);
    await waitFor(() => expect(dialog.textContent).toContain("Calls will go to elsewhere.example"));
    expect(posts.filter((p) => p.body.confirmToken !== undefined)).toEqual([]);
    expect(within(dialog).getByRole("alert").textContent).toContain("changed");
    // The id was typed under what was shown before.
    expect((within(dialog).getByRole("textbox", { name: "Type cloud to confirm" }) as HTMLInputElement).value).toBe("");
  });
});

describe("removing an Account", () => {
  it("offers to keep a key also on a keyless Account, which an earlier setup may have left one", async () => {
    rig({ cards: [card({ key: null })] });
    const keep = within(await openRemove()).getByRole("switch", { name: "Keep the key in the Keychain" });
    expect((keep as HTMLInputElement).checked).toBe(false);
  });

  it("stays open when an add that was cancelled ends meanwhile", async () => {
    let answer: (done: Answer<unknown>) => void = () => {};
    rig({ confirmed: () => new Promise<Answer<unknown>>((resolve) => (answer = resolve)) });
    const { dialog, key } = await toKey();
    await send(dialog, key);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await openRemove();
    await act(async () => answer(done("Added cloud.")));
    expect(screen.getByRole("status").textContent).toContain("Added cloud.");
    expect(screen.getByRole("dialog", { name: "Remove cloud" })).toBeTruthy();
  });

  it("needs the id and a yes, and turning Keep on asks again with it", async () => {
    const { posts, waiter } = rig({
      first: (body) => ({ sentence: body.keepKey === true ? "The key stays." : "The key will be deleted." }),
      confirmed: () => done("Removed cloud."),
    });
    const dialog = await openRemove();
    await waitFor(() => expect(dialog.textContent).toContain("The key will be deleted."));
    fireEvent.click(within(dialog).getByRole("switch", { name: "Keep the key in the Keychain" }));
    await waitFor(() => expect(dialog.textContent).toContain("The key stays."));

    const remove = within(dialog).getByRole("button", { name: "Remove" }) as HTMLButtonElement;
    const type = (name: string, value: string) => fireEvent.change(within(dialog).getByRole("textbox", { name }), { target: { value } });
    type("Type cloud to confirm", "cloud");
    expect(remove.disabled).toBe(true);
    type("Type yes to remove it", "yes");
    type("Type cloud to confirm", "clout");
    expect(remove.disabled).toBe(true);
    type("Type cloud to confirm", "cloud");
    expect(remove.disabled).toBe(false);
    await act(async () => {
      fireEvent.click(remove);
    });
    expect(posts.at(-1)!.body).toEqual({ id: "cloud", keepKey: true, confirmToken: TOKEN, typedId: "cloud", yes: true });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Add Account" }));
    expect(waiter.size).toBe(0);
  });

  it("needs a new yes when what is confirmed changes", async () => {
    rig({ first: (body) => ({ sentence: body.keepKey === true ? "The key stays." : "The key will be deleted." }) });
    const dialog = await openRemove();
    const keep = within(dialog).getByRole("switch", { name: "Keep the key in the Keychain" });
    fireEvent.click(keep);
    await waitFor(() => expect(dialog.textContent).toContain("The key stays."));
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Type cloud to confirm" }), { target: { value: "cloud" } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Type yes to remove it" }), { target: { value: "yes" } });
    fireEvent.click(keep);
    // Typed before the new sentence is there: that is no yes to it either.
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Type yes to remove it" }), { target: { value: "yes" } });
    await waitFor(() => expect(dialog.textContent).toContain("The key will be deleted."));
    expect((within(dialog).getByRole("button", { name: "Remove" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("needs a new yes when the sentence changed on the way", async () => {
    const { posts } = rig({
      first: (_, nth) => (nth === 1 ? { expiresAt: new Date(Date.now() - 1000).toISOString() } : { sentence: "Another sentence." }),
    });
    const dialog = await openRemove();
    await waitFor(() => expect(dialog.textContent).toContain("Add cloud."));
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Type cloud to confirm" }), { target: { value: "cloud" } });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Type yes to remove it" }), { target: { value: "yes" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(dialog.textContent).toContain("Another sentence."));
    expect((within(dialog).getByRole("button", { name: "Remove" }) as HTMLButtonElement).disabled).toBe(true);
    expect(posts.filter((p) => p.body.confirmToken !== undefined)).toEqual([]);
  });

  it("says which project could not be checked, and removes nothing", async () => {
    const words = "These projects could not be checked: /Volumes/Work/co. Connect the disk that holds /Volumes/Work/co";
    rig({ first: () => refusal("projects-unreachable", words) });
    const dialog = await openRemove();
    expect((await within(dialog).findByRole("alert")).textContent).toContain(words);
    expect((within(dialog).getByRole("button", { name: "Remove" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("lists each place that names the Account with its fix, and offers no Remove", async () => {
    const usedBy = [
      { place: "Lead (co)", fix: "Change Lead's model, then remove" },
      { place: "Second (co)", fix: "Change Second's model, then remove" },
    ];
    rig({ first: () => refusal("account-in-use", "Two seats use cloud.", { usedBy }) });
    const dialog = await openRemove();
    await waitFor(() => expect(dialog.textContent).toContain("Change Lead's model, then remove"));
    expect(dialog.textContent).toContain("Change Second's model, then remove");
    expect(within(dialog).queryByRole("button", { name: "Remove" })).toBeNull();
  });
});
