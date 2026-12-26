// @vitest-environment happy-dom
// Story 5.5a (EXPERIENCE "Account card"): Models & Costs › Accounts against a
// fake API: each card's state, words and button, the Add dialog's key field
// and its refusals, and the Remove dialog's id and yes. The whole path on a
// real server is web/e2e/accounts.spec.ts. Written first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import { UNREACHABLE } from "../api/session";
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
  baseUrl: null,
  canChange: false,
  builtIn: false,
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
  /** Story 5.24: a keyless server's card, by the path it is asked at. */
  health?: (path: string) => Promise<Answer<unknown>>;
  /** When the answer to the `nth` read of the page lands; at once without it. */
  lands?: (nth: number) => Promise<void> | undefined;
}) {
  const waiter = new TokenWaiter();
  const posts: Array<{ path: string; body: Body }> = [];
  const state = { cards: options.cards ?? [card({})], reads: 0, problem: null as string | null };
  let asked = 0;
  const api: Api = {
    get: async <T,>(path: string) => {
      if (path !== "/api/v1/accounts") return (await options.health!(path)) as Answer<T>;
      state.reads += 1;
      const data: AccountsDto = { cards: state.cards, defaultModel: null, pricesUpdated: null, problem: state.problem, migrate: null, ...options.page };
      await options.lands?.(state.reads);
      return { ok: true, status: 200, data } as Answer<T>;
    },
    post: async <T,>(path: string, sent: unknown) => {
      const body = sent as Body;
      posts.push({ path, body: { ...body } });
      if (body.confirmToken !== undefined) return (await options.confirmed!(body)) as Answer<T>;
      asked += 1;
      const requestId = `r${asked}`;
      const answer = (await options.first?.(body, asked)) ?? {};
      if ("ok" in answer) return answer as Answer<T>;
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
  const page = (revision: string) => (
    <>
      <AccountsPage api={api} waiter={waiter} revision={revision} />
      <DialogRoot />
    </>
  );
  const { rerender } = render(page("0"));
  return { posts, state, waiter, moveConfig: (revision: string) => act(async () => rerender(page(revision))) };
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
    const local = card({ id: "local-lmstudio", name: "LM Studio", onThisMac: true, key: null, state: "no-model", words: "No model is loaded.", action: "Check again", builtIn: true });
    const { state } = rig({ cards: [local] });
    const again = await screen.findByRole("button", { name: "Check again" });
    expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
    expect(state.reads).toBe(1);
    fireEvent.click(again);
    await waitFor(() => expect(state.reads).toBe(2));
  });

  it("open the dialog that replaces a refused key, and name no command", async () => {
    rig({ cards: [card({ state: "key-refused", words: "Anthropic refused this key.", action: "Replace key…" })] });
    fireEvent.click(await screen.findByRole("button", { name: "Replace key…" }));
    expect(await screen.findByRole("dialog", { name: "Replace the key of cloud" })).toBeTruthy();
    expect(document.body.textContent).not.toContain("agentic accounts change");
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

// Story 5.24 (DR-433).
describe("a keyless Account's server", () => {
  const listed = (id: string, over: Partial<AccountCardDto> = {}) =>
    card({ id, name: id, provider: "openai-compatible", onThisMac: true, host: "127.0.0.1:8080", key: null, state: "checking", action: "Check again", baseUrl: "http://127.0.0.1:8080/v1", ...over });
  const ELSEWHERE = { host: "127.0.0.1:9090", baseUrl: "http://127.0.0.1:9090/v1" };
  const NOT_ASKED = "Whether the server is running is not known. Check again asks it.";
  const ready = (id: string): Answer<unknown> => ({ ok: true, status: 200, data: { ...listed(id), state: "ready" } });
  const stopped = (id: string): Answer<unknown> => ({
    ok: true,
    status: 200,
    data: { ...listed(id), state: "not-running", words: "Start it, then Check again." },
  });

  /** The page, with every question to a server held until the test answers it. */
  function held(cards: AccountCardDto[], options: Parameters<typeof rig>[0] = {}) {
    const asks: Array<{ path: string; answer(answer: Answer<unknown>): Promise<void> }> = [];
    const page = rig({
      ...options,
      cards,
      health: (path) =>
        new Promise((resolve) => asks.push({ path, answer: (answer) => act(async () => resolve(answer)) })),
    });
    return { ...page, asks };
  }
  const item = async (id: string) => (await screen.findByText(id, { selector: ".account-name" })).closest("li")!;
  const again = (li: HTMLElement) => within(li).getByRole("button", { name: "Check again" });
  const press = (li: HTMLElement) => act(async () => void fireEvent.click(again(li)));

  it("reads Checking… until its own answer, and each is asked once", async () => {
    const { asks, state } = held([listed("bench"), listed("a/b"), card({})]);
    const bench = await item("bench");
    const other = await item("a/b");
    expect(asks.map((ask) => ask.path)).toEqual(["/api/v1/accounts/bench/health", "/api/v1/accounts/a%2Fb/health"]);
    for (const li of [bench, other]) {
      expect(li.textContent).toContain("Checking…");
      expect(li.textContent).not.toContain("Ready");
      expect(within(li).getByRole("button", { name: "Remove" })).toBeTruthy();
    }
    expect((await item("cloud")).textContent, "it waits for nobody").toContain("Ready");

    await asks[1]!.answer(ready("a/b"));
    expect(other.textContent).toContain("Ready");
    expect(bench.textContent).toContain("Checking…");
    await asks[0]!.answer(stopped("bench"));
    expect(bench.textContent).toContain("Not running");
    expect(bench.textContent).toContain("Start it, then Check again.");
    expect(within(bench).getByRole("button", { name: "Remove" })).toBeTruthy();
    expect(asks).toHaveLength(2);
    expect(state.reads).toBe(1);
  });

  it("is asked alone by Check again, once however often it is pressed", async () => {
    const { asks, state } = held([listed("bench"), listed("other")]);
    const bench = await item("bench");
    await press(bench);
    expect(asks, "the page's own question is under way").toHaveLength(2);
    await asks[0]!.answer(stopped("bench"));
    await asks[1]!.answer(stopped("other"));

    const button = again(bench);
    button.focus();
    await press(bench);
    await press(bench);
    expect(asks).toHaveLength(3);
    expect(asks[2]!.path).toBe("/api/v1/accounts/bench/health");
    expect(bench.textContent).toContain("Checking…");
    expect(bench.textContent, "the last answer's words are gone").not.toContain("Start it");
    expect((await item("other")).textContent).toContain("Not running");
    await asks[2]!.answer(ready("bench"));
    expect(bench.textContent).toContain("Ready");
    expect(again(bench)).toBe(button);
    expect(document.activeElement).toBe(button);
    expect(state.reads, "the page is not read again").toBe(1);
  });

  /** Confirms a new key for `cloud`, in its dialog. */
  async function replaceKey() {
    fireEvent.click(await screen.findByRole("button", { name: "Replace key…" }));
    const dialog = await screen.findByRole("dialog", { name: "Replace the key of cloud" });
    await waitFor(() => expect(dialog.textContent).toContain("Add cloud."));
    fireEvent.change(within(dialog).getByLabelText("New key"), { target: { value: CANARY } });
    typeId(dialog);
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Type yes to replace it" }), { target: { value: "yes" } });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Replace key" }));
    });
  }
  const keyed = card({ action: "Replace key…" });

  it("is not asked when only the configuration moved, and its question under way still counts", async () => {
    const { asks, state, moveConfig } = held([listed("bench")]);
    const bench = await item("bench");
    await moveConfig("1");
    expect(state.reads).toBe(2);
    expect(asks, "nobody pressed anything").toHaveLength(1);
    expect(bench.textContent).toContain("Checking…");
    await press(bench);
    expect(asks, "the question is still under way").toHaveLength(1);
    await asks[0]!.answer(stopped("bench"));
    expect(bench.textContent).toContain("Not running");
    await moveConfig("2");
    expect(asks).toHaveLength(1);
    expect(bench.textContent, "the answer is kept").toContain("Not running");
    expect(bench.textContent).toContain("Start it, then Check again.");
  });

  it("reads Not known after a move of the configuration that left it without an answer of its own", async () => {
    const { asks, state, moveConfig } = held([listed("moved"), listed("swapped"), listed("lost"), listed("same")]);
    const [moved, swapped, lost, same] = await Promise.all(["moved", "swapped", "lost", "same"].map(item));
    await asks[0]!.answer(ready("moved"));
    await asks[1]!.answer(ready("swapped"));
    await asks[2]!.answer({ ok: false, error: UNREACHABLE });
    await asks[3]!.answer(ready("same"));
    state.cards = [listed("moved", ELSEWHERE), listed("swapped", { provider: "ollama" }), listed("lost"), listed("same"), listed("new")];
    await moveConfig("1");
    expect(asks).toHaveLength(4);
    for (const li of [moved!, swapped!, lost!, await item("new")]) {
      expect(li.textContent).toContain("Not known");
      expect(li.textContent).toContain(NOT_ASKED);
    }
    expect(same!.textContent).toContain("Ready");
    await press(moved!);
    expect(asks).toHaveLength(5);
    expect(moved!.textContent).not.toContain(NOT_ASKED);
    await asks[4]!.answer({ ok: true, status: 200, data: listed("moved", { ...ELSEWHERE, state: "ready" }) });
    expect(moved!.textContent).toContain("Ready");
  });

  it("has a late answer dropped for another address, and for a card that is no longer to be asked", async () => {
    const { asks, state, moveConfig } = held([listed("moved"), listed("held")]);
    const moved = await item("moved");
    const other = await item("held");
    state.cards = [listed("moved", ELSEWHERE), listed("held", { state: "not-confirmed", action: "Confirm…" })];
    await moveConfig("1");
    await press(moved);
    expect(asks, "the old question does not stand in for the new address").toHaveLength(3);
    await asks[0]!.answer(ready("moved"));
    await asks[1]!.answer(ready("held"));
    expect(moved.textContent).toContain("Checking…");
    expect(other.textContent).toContain("Not confirmed");
    await asks[2]!.answer({ ok: true, status: 200, data: listed("moved", { ...ELSEWHERE, state: "ready" }) });
    expect(moved.textContent).toContain("Ready");
  });

  it.each([
    ["a change", () => done("Replaced the key of cloud.")],
    ["a refused change", () => refusal("account-failed", "The file is locked.")],
  ])("is asked again after %s made here, but not while its question is under way", async (_name, confirmed) => {
    const { asks, state } = held([listed("bench"), listed("slow"), keyed], { confirmed });
    const bench = await item("bench");
    await asks[0]!.answer(ready("bench"));
    await replaceKey();
    await waitFor(() => expect(state.reads).toBe(2));
    expect(asks.map((ask) => ask.path)).toEqual(["bench", "slow", "bench"].map((id) => `/api/v1/accounts/${id}/health`));
    expect(bench.textContent).toContain("Checking…");
    await asks[1]!.answer(stopped("slow"));
    expect((await item("slow")).textContent, "its one answer counts").toContain("Not running");
    await asks[2]!.answer(stopped("bench"));
    expect(bench.textContent).toContain("Not running");
  });

  it("is still asked when a move of the configuration overtakes the read that owed it", async () => {
    let land = () => {};
    const first = new Promise<void>((resolve) => (land = resolve));
    let landChange = () => {};
    const third = new Promise<void>((resolve) => (landChange = resolve));
    const { asks, moveConfig } = held([listed("bench"), keyed], {
      confirmed: () => done("Replaced the key of cloud."),
      lands: (nth) => (nth === 1 ? first : nth === 3 ? third : undefined),
    });
    await moveConfig("1");
    expect(asks, "the page opened").toHaveLength(1);
    await act(async () => land());
    expect(asks, "the overtaken read is dropped").toHaveLength(1);
    await asks[0]!.answer(ready("bench"));
    await replaceKey();
    expect(asks).toHaveLength(1);
    await moveConfig("2");
    expect(asks, "a change was made here").toHaveLength(2);
    await act(async () => landChange());
    await asks[1]!.answer(ready("bench"));
    await moveConfig("3");
    expect(asks, "nothing is owed any more").toHaveLength(2);
  });

  it("is not asked by Check again on a built-in card, which reads the page again", async () => {
    const studio = card({ id: "local-lmstudio", name: "LM Studio", key: null, state: "not-running", action: "Check again", builtIn: true });
    const { asks, state } = held([studio, listed("bench")]);
    const bench = await item("bench");
    await asks[0]!.answer(ready("bench"));
    await press(await item("LM Studio"));
    expect(state.reads).toBe(2);
    expect(asks).toHaveLength(1);
    expect(bench.textContent).toContain("Ready");
  });

  it("keeps its answer, and what is owed, while this Mac's Accounts cannot be read", async () => {
    const { asks, state, moveConfig } = held([listed("bench"), keyed], { confirmed: () => done("Replaced the key of cloud.") });
    await item("bench");
    await asks[0]!.answer(ready("bench"));
    const { cards } = state;
    const unreadable = () => Object.assign(state, { cards: [], problem: "accounts.yaml cannot be read." });
    const readable = () => Object.assign(state, { cards, problem: null });
    unreadable();
    await moveConfig("1");
    expect(screen.getByRole("alert").textContent).toContain("cannot be read");
    readable();
    await moveConfig("2");
    expect(asks).toHaveLength(1);
    expect((await item("bench")).textContent).toContain("Ready");

    unreadable();
    await replaceKey();
    await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("cannot be read"));
    readable();
    await moveConfig("3");
    expect(asks, "the change still owed it").toHaveLength(2);
  });

  it("keeps an answer that came from an address changed elsewhere", async () => {
    const { asks, state, moveConfig } = held([listed("bench")]);
    const bench = await item("bench");
    await asks[0]!.answer({ ok: true, status: 200, data: listed("bench", { ...ELSEWHERE, state: "ready" }) });
    expect(bench.textContent).toContain("Ready");
    state.cards = [listed("bench", ELSEWHERE)];
    await moveConfig("1");
    expect(bench.textContent).toContain("Ready");
    expect(asks).toHaveLength(1);
  });

  it("is not Ready when it could not be asked, and can be asked again", async () => {
    const { asks } = held([listed("bench")]);
    const bench = await item("bench");
    await asks[0]!.answer({ ok: false, error: UNREACHABLE });
    expect(bench.textContent).toContain("Not known");
    expect(bench.textContent).toContain(UNREACHABLE.message);
    expect(bench.textContent).not.toContain("Ready");
    await press(bench);
    await asks[1]!.answer(ready("bench"));
    expect(bench.textContent).toContain("Ready");
    expect(bench.textContent).not.toContain(UNREACHABLE.message);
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

// Story 5.21: the key of a card's Account, replaced in one dialog.
describe("replacing a key", () => {
  type Rig = Parameters<typeof rig>[0];
  const replaceRig = (options: Rig = {}) =>
    rig({
      cards: [card({ action: "Replace key…" })],
      first: () => ({ sentence: "Replacing the key of cloud.", key: undefined }),
      ...options,
    });
  const cutShort = card({ state: "unknown", key: null, words: "A replacement of its key did not finish.", action: "Replace key…" });
  const button = (dialog: HTMLElement) => within(dialog).getByRole("button", { name: "Replace key" }) as HTMLButtonElement;
  const keyOf = (dialog: HTMLElement) => within(dialog).getByLabelText("New key") as HTMLInputElement;
  const checkOf = (dialog: HTMLElement) =>
    within(dialog).getByRole("checkbox", { name: "Check the key with the provider" }) as HTMLInputElement;
  const yesOf = (dialog: HTMLElement) => within(dialog).getByRole("textbox", { name: "Type yes to replace it" }) as HTMLInputElement;
  const typeYes = (dialog: HTMLElement, value = "yes") => fireEvent.change(yesOf(dialog), { target: { value } });

  async function openReplace() {
    fireEvent.click(await screen.findByRole("button", { name: "Replace key…" }));
    const dialog = await screen.findByRole("dialog", { name: "Replace the key of cloud" });
    await waitFor(() => expect(dialog.textContent).toContain("Replacing the key of cloud."));
    return dialog;
  }

  async function sendNew(dialog: HTMLElement) {
    fireEvent.change(keyOf(dialog), { target: { value: CANARY } });
    typeId(dialog);
    typeYes(dialog);
    await waitFor(() => expect(button(dialog).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(button(dialog));
    });
  }

  it("says what is done, needs the id and a yes, and gives the focus back to the card's button", async () => {
    const { posts, waiter } = replaceRig({ confirmed: () => done("Replaced the key of cloud.") });
    const opener = await screen.findByRole("button", { name: "Replace key…" });
    opener.focus();
    const dialog = await openReplace();
    expect(dialog.textContent).toContain("Calls will go to api.anthropic.com");
    expect(posts.map((p) => [p.path, p.body])).toEqual([["/api/v1/accounts/replace-key", { id: "cloud", checkKey: true }]]);
    expect([keyOf(dialog).type, checkOf(dialog).checked]).toEqual(["password", true]);

    fireEvent.change(keyOf(dialog), { target: { value: CANARY } });
    typeId(dialog);
    expect(button(dialog).disabled, "no yes").toBe(true);
    typeYes(dialog);
    typeId(dialog, "clout");
    expect(button(dialog).disabled, "another id").toBe(true);
    fireEvent.submit(button(dialog).closest("form")!);
    expect(posts).toHaveLength(1);
    await sendNew(dialog);
    expect(posts[1]!.body).toEqual({ id: "cloud", checkKey: true, confirmToken: TOKEN, typedId: "cloud", yes: true, key: CANARY });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByRole("status").textContent).toContain("Replaced the key of cloud.");
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Replace key…" }));
    expect(waiter.size).toBe(0);
  });

  it("says plainly that a confirmation begun in the terminal is finished here, and only Replace key finishes it", async () => {
    const says = "Finish the confirmation you started in the terminal for cloud → https://api.anthropic.com.";
    const { posts } = replaceRig({
      cards: [card({ state: "unknown", key: null, words: `${says} No key is used.`, action: "Replace key…" })],
      first: () => ({ sentence: `${says} Replacing the key of cloud.`, key: undefined }),
      confirmed: () => done("Replaced the key of cloud."),
    });
    await screen.findByText(new RegExp("^Finish the confirmation you started in the terminal for cloud → "));
    expect(posts, "nothing on its own").toEqual([]);
    const dialog = await openReplace();
    expect(dialog.textContent).toContain(says);
    fireEvent.change(keyOf(dialog), { target: { value: CANARY } });
    typeId(dialog);
    typeYes(dialog);
    await waitFor(() => expect(button(dialog).disabled).toBe(false));
    expect(posts.filter((p) => p.body.confirmToken !== undefined), "not before the click").toEqual([]);
    await act(async () => {
      fireEvent.click(button(dialog));
    });
    expect(posts.filter((p) => p.body.confirmToken !== undefined)).toHaveLength(1);
  });

  it("empties the field on a refused key, asks for a new yes, and the check cannot be turned off", async () => {
    const { posts } = replaceRig({ confirmed: () => refusal("key-refused", "That key was refused by Anthropic.") });
    const dialog = await openReplace();
    await sendNew(dialog);
    expect((await within(dialog).findByRole("alert")).textContent).toContain("That key was refused by Anthropic.");
    await waitFor(() => expect(posts).toHaveLength(3));
    expect(posts[2]!.body).toEqual({ id: "cloud", checkKey: true });
    expect([keyOf(dialog).value, yesOf(dialog).value]).toEqual(["", ""]);
    expect([checkOf(dialog).checked, checkOf(dialog).disabled]).toEqual([true, true]);
    expect(document.body.innerHTML).not.toContain(CANARY);
    await waitFor(() => expect(document.activeElement).toBe(keyOf(dialog)));
  });

  it("asks again when the check is turned off, and keeps what was typed", async () => {
    const { posts } = replaceRig({ confirmed: () => done("Replaced the key of cloud.") });
    const dialog = await openReplace();
    fireEvent.change(keyOf(dialog), { target: { value: CANARY } });
    typeId(dialog);
    typeYes(dialog);
    fireEvent.click(checkOf(dialog));
    expect(button(dialog).disabled, "the token on hand is for a checked key").toBe(true);
    await waitFor(() => expect(button(dialog).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(button(dialog));
    });
    expect(posts.map((p) => p.body.checkKey)).toEqual([true, false, false]);
    expect(posts[2]!.body.key).toBe(CANARY);
  });

  it("takes an unusual-looking key only after a yes to it, and asks about the next one again", async () => {
    const { posts } = replaceRig({
      confirmed: (body) =>
        body.keyLooksWrongOk === true ? refusal("key-refused", "That key was refused.") : refusal("key-looks-wrong", "It does not look like a key."),
    });
    const dialog = await openReplace();
    expect(within(dialog).queryByRole("checkbox", { name: /looks unusual/ })).toBeNull();
    await sendNew(dialog);
    fireEvent.click(await within(dialog).findByRole("checkbox", { name: /looks unusual/ }));
    await sendNew(dialog);
    await waitFor(() => expect(posts).toHaveLength(5));
    await sendNew(dialog);
    const sent = posts.filter((p) => p.body.confirmToken !== undefined).map((p) => p.body.keyLooksWrongOk);
    expect(sent).toEqual([undefined, true, undefined]);
  });

  it("forgets a key that was typed and not sent when it is closed", async () => {
    const { posts, waiter } = replaceRig();
    const dialog = await openReplace();
    const field = keyOf(dialog);
    fireEvent.change(field, { target: { value: CANARY } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(field.value).toBe("");
    expect(waiter.size).toBe(0);
    expect(keyOf(await openReplace()).value).toBe("");
    expect(JSON.stringify(posts)).not.toContain(CANARY);
  });

  it("shows a changed sentence instead of confirming it, and asks for the id and the yes again", async () => {
    const { posts } = replaceRig({
      first: (_, nth) =>
        nth === 1
          ? { sentence: "Replacing the key of cloud.", expiresAt: new Date(Date.now() - 1000).toISOString() }
          : { sentence: "Another sentence." },
    });
    const dialog = await openReplace();
    await sendNew(dialog);
    await waitFor(() => expect(dialog.textContent).toContain("Another sentence."));
    expect(within(dialog).getByRole("alert").textContent).toContain("changed");
    expect(posts.filter((p) => p.body.confirmToken !== undefined)).toEqual([]);
    const id = within(dialog).getByRole("textbox", { name: "Type cloud to confirm" }) as HTMLInputElement;
    expect([id.value, yesOf(dialog).value, keyOf(dialog).value]).toEqual(["", "", ""]);
  });

  it("shows the card as it is now when a replacement cut short is closed", async () => {
    const { state } = replaceRig({
      confirmed: () => {
        state.cards = [cutShort];
        return refusal("account-failed", "The old key was deleted; the new one was not stored.");
      },
    });
    const dialog = await openReplace();
    await sendNew(dialog);
    expect((await within(dialog).findByRole("alert")).textContent).toContain("The old key was deleted");
    expect(screen.getByRole("status").textContent, "the dialog says it").toBe("");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    const list = screen.getByRole("list", { name: "Accounts" });
    await waitFor(() => expect(list.textContent).toContain("did not finish"));
    expect(list.textContent).not.toContain("••••••••QRST");
  });

  it("says on the page why it was refused after the dialog was closed, and leaves another dialog alone", async () => {
    let answer: (refused: Answer<unknown>) => void = () => {};
    const { state } = replaceRig({ confirmed: () => new Promise<Answer<unknown>>((resolve) => (answer = resolve)) });
    const dialog = await openReplace();
    await sendNew(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    const other = await openRemove();
    await waitFor(() => expect(other.textContent).toContain("Replacing the key of cloud."));
    typeId(other);
    fireEvent.change(within(other).getByRole("textbox", { name: "Type yes to remove it" }), { target: { value: "yes" } });
    state.cards = [cutShort];
    await act(async () => answer(refusal("account-failed", "The old key was deleted; the new one was not stored.")));
    expect(screen.getByRole("status").textContent).toContain("The old key was deleted");
    const list = screen.getByRole("list", { name: "Accounts" });
    await waitFor(() => expect(list.textContent).toContain("did not finish"));
    expect(list.textContent).not.toContain("••••••••QRST");
    expect(screen.getByRole("dialog", { name: "Remove cloud" })).toBe(other);
    expect((within(other).getByRole("button", { name: "Remove" }) as HTMLButtonElement).disabled).toBe(false);
  });

  it("says also why it cannot be tried again, when the next first call is refused", async () => {
    replaceRig({
      first: (_, nth) =>
        nth === 1
          ? { sentence: "Replacing the key of cloud.", key: undefined }
          : refusal("account-invalid", "The key of 'cloud' is not replaced: it moved."),
      confirmed: () => refusal("account-changed", "This Mac's Accounts changed."),
    });
    const dialog = await openReplace();
    await sendNew(dialog);
    const alert = within(dialog).getByRole("alert");
    await waitFor(() => expect(alert.textContent).toBe("This Mac's Accounts changed. The key of 'cloud' is not replaced: it moved."));
    expect(button(dialog).disabled).toBe(true);
  });

  it("says on the page that something changed, only when the dialog was closed meanwhile", async () => {
    let answer: (issued: object) => void = () => {};
    const { posts } = replaceRig({
      first: (_, nth) =>
        nth === 1
          ? { sentence: "Replacing the key of cloud.", expiresAt: new Date(Date.now() - 1000).toISOString() }
          : new Promise<object>((resolve) => (answer = resolve)),
    });
    const dialog = await openReplace();
    await sendNew(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await act(async () => answer({ sentence: "Another sentence." }));
    await waitFor(() => expect(screen.getByRole("status").textContent).toContain("Something changed since this was shown."));
    expect(posts.filter((p) => p.body.confirmToken !== undefined)).toEqual([]);
  });

  it("says the key may be replaced all the same when the connection is lost, in the dialog and on the page", async () => {
    const lost = "may already have been replaced";
    let answer: (refused: Answer<unknown>) => void = () => {};
    replaceRig({ confirmed: () => new Promise<Answer<unknown>>((resolve) => (answer = resolve)) });
    const dialog = await openReplace();
    await sendNew(dialog);
    await act(async () => answer({ ok: false, error: UNREACHABLE }));
    expect((await within(dialog).findByRole("alert")).textContent).toContain(lost);
    expect(screen.getByRole("status").textContent, "the dialog says it").toBe("");
    await sendNew(dialog);
    await act(async () => answer(refusal("account-changed", "This Mac's Accounts changed.")));
    expect(within(dialog).getByRole("alert").textContent, "only for a lost connection").not.toContain(lost);
    await sendNew(dialog);
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await act(async () => answer({ ok: false, error: UNREACHABLE }));
    expect(screen.getByRole("status").textContent).toContain(lost);
  });

  it("reads nothing again when it is cancelled with nothing sent", async () => {
    const { state } = replaceRig();
    const dialog = await openReplace();
    expect(state.reads).toBe(1);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(state.reads).toBe(1);
  });

  it("says why a key cannot be replaced here, and replaces nothing", async () => {
    const { posts } = replaceRig({ first: () => refusal("account-invalid", "The key of 'cloud' is not replaced: it moved.") });
    fireEvent.click(await screen.findByRole("button", { name: "Replace key…" }));
    const dialog = await screen.findByRole("dialog", { name: "Replace the key of cloud" });
    expect((await within(dialog).findByRole("alert")).textContent).toContain("it moved");
    typeId(dialog);
    typeYes(dialog);
    expect(button(dialog).disabled).toBe(true);
    expect(posts).toHaveLength(1);
  });
});

// Story 5.5b. The whole paths are web/e2e/{change-account,migrate-accounts}.spec.ts.
describe("changing and confirming an Account", () => {
  const router = (over: Partial<AccountCardDto> = {}) =>
    card({ id: "router", name: "router", provider: "openai-compatible", baseUrl: "https://a.example/v1", canChange: true, ...over });
  const field = (dialog: HTMLElement, name: string) => within(dialog).getByRole("textbox", { name }) as HTMLInputElement;
  const fill = (dialog: HTMLElement, name: string, value: string) =>
    fireEvent.change(field(dialog, name), { target: { value } });
  const press = (dialog: HTMLElement, name: string) =>
    act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name }));
    });
  const disabled = (dialog: HTMLElement, name: string) =>
    (within(dialog).getByRole("button", { name }) as HTMLButtonElement).disabled;

  it("offers Change… only where the server says so, and Confirm… beside an unfinished removal it may replace", async () => {
    rig({ cards: [card({}), card({ id: "u", name: "u", state: "unfinished", action: "Finish removing", canChange: true })] });
    await screen.findByRole("button", { name: "Confirm…" });
    expect(screen.queryByRole("button", { name: "Change…" })).toBeNull();
  });

  it("shows both addresses and asks for no key when the address changes", async () => {
    const { posts } = rig({
      cards: [router()],
      first: () => ({ sentence: "Changing router.", key: "kept", from: "a.example", to: "b.example" }),
      confirmed: () => done("Changed router."),
    });
    const opener = await screen.findByRole("button", { name: "Change…" });
    opener.focus();
    fireEvent.click(opener);
    const dialog = await screen.findByRole("dialog", { name: "Change router" });
    expect(field(dialog, "Server URL").value).toBe("https://a.example/v1");
    fill(dialog, "Server URL", "https://b.example/v1");
    await press(dialog, "Continue");
    expect(dialog.textContent).toContain("a.example");
    expect(dialog.textContent).toContain("b.example");
    expect(within(dialog).queryByLabelText("New key")).toBeNull();
    fill(dialog, "Type router to confirm", "router");
    expect(disabled(dialog, "Change"), "no yes").toBe(true);
    fill(dialog, "Type yes to change it", "yes");
    await press(dialog, "Change");
    const body = { id: "router", provider: "openai-compatible", baseUrl: "https://b.example/v1", noKey: false, checkKey: true };
    expect(posts.map((p) => [p.path, p.body])).toEqual([
      ["/api/v1/accounts/change", body],
      ["/api/v1/accounts/change", { ...body, confirmToken: TOKEN, typedId: "router", yes: true }],
    ]);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Change…" }));
  });

  it("takes a new key for another provider, empties it on a refusal and then keeps the check", async () => {
    const { posts } = rig({
      cards: [router()],
      confirmed: () => refusal("key-refused", "That key was refused by Anthropic."),
    });
    fireEvent.click(await screen.findByRole("button", { name: "Change…" }));
    const dialog = await screen.findByRole("dialog", { name: "Change router" });
    fireEvent.change(within(dialog).getByRole("combobox", { name: "Provider" }), { target: { value: "anthropic" } });
    expect(within(dialog).queryByRole("textbox", { name: "Server URL" })).toBeNull();
    await press(dialog, "Continue");
    const key = within(dialog).getByLabelText("New key") as HTMLInputElement;
    expect(key.type).toBe("password");
    fireEvent.change(key, { target: { value: CANARY } });
    fill(dialog, "Type router to confirm", "router");
    fill(dialog, "Type yes to change it", "yes");
    await press(dialog, "Change");
    expect(posts[0]!.body).toEqual({ id: "router", provider: "anthropic", noKey: false, checkKey: true });
    expect(posts[1]!.body.key).toBe(CANARY);
    expect(within(dialog).getByRole("alert").textContent).toContain("That key was refused by Anthropic.");
    expect((within(dialog).getByLabelText("New key") as HTMLInputElement).value).toBe("");
    const check = within(dialog).getByRole("checkbox", { name: "Check the key with the provider" }) as HTMLInputElement;
    expect([check.checked, check.disabled]).toEqual([true, true]);
    expect(field(dialog, "Type yes to change it").value, "a new yes").toBe("");
    expect(document.body.innerHTML).not.toContain(CANARY);
  });

  it("goes back to the first step, saying why, when the first call is refused", async () => {
    rig({ cards: [router()], first: () => refusal("account-invalid", "Nothing would change.") });
    fireEvent.click(await screen.findByRole("button", { name: "Change…" }));
    const dialog = await screen.findByRole("dialog", { name: "Change router" });
    await press(dialog, "Continue");
    expect(within(dialog).getByRole("alert").textContent).toBe("Nothing would change.");
    expect(within(dialog).getByRole("button", { name: "Continue" })).toBeTruthy();
  });

  it("opens Confirm… at the sentence, and asks again for a server that needs no key", async () => {
    const { posts } = rig({
      cards: [router({ state: "not-confirmed", action: "Confirm…", canChange: false, onThisMac: true, key: null })],
      first: (body) => ({ sentence: body.noKey === true ? "With no key." : "With a new key.", key: body.noKey === true ? "none" : "new" }),
      confirmed: () => done("Confirmed router."),
    });
    expect((await screen.findByRole("list", { name: "Accounts" })).textContent).toContain("Not confirmed");
    fireEvent.click(screen.getByRole("button", { name: "Confirm…" }));
    const dialog = await screen.findByRole("dialog", { name: "Confirm router" });
    await waitFor(() => expect(dialog.textContent).toContain("With a new key."));
    expect(within(dialog).getByLabelText("New key")).toBeTruthy();
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("checkbox", { name: "This server needs no key" }));
    });
    expect(dialog.textContent).toContain("With no key.");
    expect(within(dialog).queryByLabelText("New key")).toBeNull();
    fill(dialog, "Type router to confirm", "router");
    fill(dialog, "Type yes to confirm it", "yes");
    await press(dialog, "Confirm");
    expect(posts.at(-1)!.body).toEqual({ id: "router", noKey: true, checkKey: true, confirmToken: TOKEN, typedId: "router", yes: true });
  });
});

describe("moving the project's old Accounts file", () => {
  const offer = (rollback: boolean) => ({ page: { migrate: { words: "The old file models/accounts.yaml waits.", rollback } } });
  const entry = (id: string, newId: string | null) => ({ id, newId, destination: "api.anthropic.com", outcome: "unconfirmed", words: "Unconfirmed." });
  const fill = (dialog: HTMLElement, name: string, value: string) =>
    fireEvent.change(within(dialog).getByRole("textbox", { name }), { target: { value } });
  const button = (dialog: HTMLElement, name: string) => within(dialog).getByRole("button", { name }) as HTMLButtonElement;

  it("offers nothing when there is no old file and no backup", async () => {
    rig({});
    await screen.findByRole("list", { name: "Accounts" });
    expect(screen.queryByRole("button", { name: "Migrate…" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Put the old file back…" })).toBeNull();
  });

  it("needs every id and a yes", async () => {
    const { posts } = rig({
      ...offer(false),
      first: () => ({ sentence: "Moving two.", key: undefined, entries: [entry("a", null), entry("b", null)], typed: ["a", "b"] }),
      confirmed: () => done("Moved."),
    });
    fireEvent.click(await screen.findByRole("button", { name: "Migrate…" }));
    const dialog = await screen.findByRole("dialog");
    await waitFor(() => expect(dialog.textContent).toContain("Moving two."));
    fill(dialog, "Type a to confirm", "a");
    fill(dialog, "Type yes to move it", "yes");
    expect(button(dialog, "Migrate").disabled).toBe(true);
    fill(dialog, "Type b to confirm", "b");
    await act(async () => {
      fireEvent.click(button(dialog, "Migrate"));
    });
    expect(posts.map((p) => [p.path, p.body])).toEqual([
      ["/api/v1/accounts/migrate", { renames: [], rollback: false }],
      ["/api/v1/accounts/migrate", { renames: [], rollback: false, confirmToken: TOKEN, typedIds: ["a", "b"], yes: true }],
    ]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("asks for a new id on a clash, showing both destinations, and keeps it when it is refused", async () => {
    const clash = refusal("account-clash", "Choose a new id.", { clashes: [{ id: "a", ours: "127.0.0.1:8080", theirs: "api.anthropic.com" }] });
    const { posts } = rig({
      ...offer(false),
      first: (_, nth) =>
        nth === 1
          ? clash
          : nth === 2
            ? refusal("account-invalid", "That id is reserved.")
            : { sentence: "Moving a.", key: undefined, entries: [entry("a", "a2")], typed: ["a2"] },
    });
    fireEvent.click(await screen.findByRole("button", { name: "Migrate…" }));
    const dialog = await screen.findByRole("dialog");
    await waitFor(() => expect(dialog.textContent).toContain("127.0.0.1:8080"));
    expect(dialog.textContent).toContain("api.anthropic.com");
    expect(button(dialog, "Continue").disabled).toBe(true);
    for (const id of ["ollama", "a2"]) {
      fill(dialog, "New id for a", id);
      await act(async () => {
        fireEvent.click(button(dialog, "Continue"));
      });
      if (id === "ollama") expect(within(dialog).getByRole("alert").textContent).toBe("That id is reserved.");
    }
    expect(posts.at(-1)!.body).toEqual({ renames: [{ old: "a", new: "a2" }], rollback: false });
    expect(within(dialog).getByRole("textbox", { name: "Type a2 to confirm" })).toBeTruthy();
  });

  it("goes on without a new id once the server says there is no clash any more", async () => {
    const clash = refusal("account-clash", "Choose a new id.", { clashes: [{ id: "a", ours: "127.0.0.1:8080", theirs: "api.anthropic.com" }] });
    const { posts } = rig({
      ...offer(false),
      first: (_, nth) =>
        nth === 1
          ? clash
          : nth === 2
            ? refusal("account-invalid", "'a' does not clash.")
            : { sentence: "Moving a.", key: undefined, entries: [entry("a", null)], typed: ["a"] },
    });
    fireEvent.click(await screen.findByRole("button", { name: "Migrate…" }));
    const dialog = await screen.findByRole("dialog");
    await waitFor(() => expect(dialog.textContent).toContain("127.0.0.1:8080"));
    for (const id of ["a2", ""]) {
      fill(dialog, "New id for a", id);
      await act(async () => {
        fireEvent.click(button(dialog, "Continue"));
      });
    }
    expect(posts.at(-1)!.body).toEqual({ renames: [], rollback: false });
    expect(dialog.textContent).toContain("Moving a.");
  });

  it("puts the old file back after the word and a yes", async () => {
    const { posts } = rig({
      ...offer(true),
      first: () => ({ sentence: "Putting it back.", key: undefined, entries: [], typed: ["rollback"] }),
      confirmed: () => done("Put back."),
    });
    fireEvent.click(await screen.findByRole("button", { name: "Put the old file back…" }));
    const dialog = await screen.findByRole("dialog");
    await waitFor(() => expect(dialog.textContent).toContain("Putting it back."));
    fill(dialog, "Type rollback to confirm", "rollback");
    fill(dialog, "Type yes to put it back", "yes");
    await act(async () => {
      fireEvent.click(button(dialog, "Put it back"));
    });
    expect(posts.at(-1)!.body).toEqual({ renames: [], rollback: true, confirmToken: TOKEN, typedIds: ["rollback"], yes: true });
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
