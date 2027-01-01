// @vitest-environment happy-dom
// Story 5.4 (EXPERIENCE "Account › Model picker", "Test this model"): the
// Brain section with a scripted API. The browser spec model-picker.spec.ts
// covers it end to end; here are the paths a real server gives rarely: a
// cloud model's cost and refusals, a kept access, a late answer. Written
// before the section.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import type { ModelPickerDto } from "../api/generated/ModelPickerDto";
import type { ModelRowDto } from "../api/generated/ModelRowDto";
import { TokenWaiter } from "../confirm/confirm";
import { EditsStore } from "./edits";
import { ModelSection } from "./ModelSection";

const READ = "/api/v1/seats/alpha/models";
const SET = "/api/v1/seats/alpha/model";
const TEST = "/api/v1/seats/alpha/test-model";
const TOKEN = "ab".repeat(32);

const row = (account: string, model: string, more: Partial<ModelRowDto> = {}): ModelRowDto => ({
  account,
  model,
  recommended: null,
  cost: "Free (local)",
  chips: [],
  files: null,
  warnings: [],
  testCost: "Free (local)",
  testBlocked: null,
  ...more,
});

const SMALL = row("local-lmstudio", "small-one", {
  chips: [{ kind: "tools", words: "Tools", mark: "known", source: "Known from the shipped model list" }],
});
const CLOUD = row("cloud", "big-one", { cost: "$1 in, $2 out", testCost: "Up to 0.04 EUR" });

const picker = (more: Partial<ModelPickerDto> = {}): ModelPickerDto => ({
  seat: "alpha",
  seatName: "Alpha",
  role: "Analyst",
  human: false,
  beforeSha256: "a1",
  current: SMALL,
  currentLabel: "LM Studio › small-one",
  source: "seat",
  fallback: [],
  warnings: [],
  notes: [],
  review: null,
  groups: [
    { account: "local-lmstudio", label: "LM Studio", onThisMac: true, words: null, typed: false, rows: [SMALL] },
    { account: "cloud", label: "Cloud", onThisMac: false, words: null, typed: false, rows: [CLOUD] },
  ],
  ...more,
});

const ok = (data: unknown, status = 200): Answer<unknown> => ({ ok: true, status, data });
const no = (code: string, message: string): Answer<unknown> => ({ ok: false, error: { code, message } as never });

function rig(
  opts: {
    read?: () => Answer<unknown> | Promise<Answer<unknown>>;
    post?: (path: string, body: Record<string, unknown>) => Answer<unknown> | Promise<Answer<unknown>>;
    review?: () => Promise<string | null>;
  } = {},
) {
  const posts: Array<{ path: string; body: Record<string, unknown> }> = [];
  let reads = 0;
  const api: Api = {
    get: async <T,>(path: string) => {
      expect(path).toBe(READ);
      reads += 1;
      return (await (opts.read?.() ?? ok(picker()))) as Answer<T>;
    },
    post: async <T,>(path: string, body: unknown) => {
      posts.push({ path, body: body as Record<string, unknown> });
      return (await (opts.post?.(path, body as Record<string, unknown>) ??
        no("unexpected", "nothing answers this"))) as Answer<T>;
    },
  };
  const edits = new EditsStore(api);
  const waiter = new TokenWaiter();
  const shas = ["sha-now"];
  const onReview = vi.fn(opts.review ?? (async () => null));
  render(
    <ModelSection
      api={api}
      seatId="alpha"
      edits={edits}
      waiter={waiter}
      change={async (work) => {
        const { value, sha } = await work(shas.at(-1) as string);
        if (sha !== undefined) shas.push(sha);
        return value;
      }}
      onReview={onReview}
      onManageAccounts={() => {}}
    />,
  );
  return { posts, edits, waiter, shas, onReview, reads: () => reads };
}

const brain = () => screen.findByRole("region", { name: "Brain" });
const pickModel = async (name: RegExp) => {
  fireEvent.click(within(await brain()).getByRole("button", { name: /^Model: / }));
  fireEvent.click(screen.getByRole("option", { name }));
};

afterEach(cleanup);

describe("the Brain section", () => {
  it("says the source of a chip and the cost of a test before it runs", async () => {
    rig({ read: () => ok(picker({ current: CLOUD, currentLabel: "Cloud › big-one" })) });
    const el = await brain();
    expect(el.textContent).toContain("Up to 0.04 EUR");
    cleanup();
    rig();
    expect(within(await brain()).getByRole("img", { name: "Known from the shipped model list" }).textContent).toBe("○");
  });

  // Story 5.17: three of them pushed the capabilities off the first screen.
  it("lists several warnings in one short list the keyboard reaches, and counts them", async () => {
    rig({ read: () => ok(picker({ warnings: ["No Account.", "Not running."], current: row("a", "b", { warnings: ["May struggle."] }) })) });
    const el = await brain();
    const list = within(el).getByRole("group", { name: "3 warnings" });
    expect([...list.querySelectorAll("p")].map((p) => p.textContent)).toEqual(["No Account.", "Not running.", "May struggle."]);
    expect(list.tabIndex).toBe(0);
    expect(within(el).getByText("3 warnings")).toBeTruthy();
    cleanup();
    rig({ read: () => ok(picker({ warnings: ["No Account."] })) });
    const one = await brain();
    expect(within(one).getByText("No Account.")).toBeTruthy();
    expect(within(one).queryByRole("group")).toBeNull();
  });

  it("sends the cost it showed with the test, and only once while it runs", async () => {
    let answer: (a: Answer<unknown>) => void = () => {};
    const { posts, reads } = rig({
      read: () => ok(picker({ current: CLOUD, currentLabel: "Cloud › big-one" })),
      post: () => new Promise((done) => (answer = done)),
    });
    const button = within(await brain()).getByRole("button", { name: "Test this model" });
    fireEvent.click(button);
    fireEvent.click(button);
    expect(posts).toEqual([{ path: TEST, body: { account: "cloud", model: "big-one", cost: "Up to 0.04 EUR" } }]);
    await act(async () =>
      answer(ok({ passed: true, lines: ["Tool call passed", "Schema output passed"], sentence: "Passed.", notes: [] })),
    );
    expect((await brain()).textContent).toContain("Tool call passed");
    await waitFor(() => expect(reads()).toBe(2));
  });

  it("says why a test was refused and reads the cost again", async () => {
    const { reads } = rig({ post: () => no("cost-changed", "It costs more now. Nothing was sent.") });
    fireEvent.click(within(await brain()).getByRole("button", { name: "Test this model" }));
    expect(await within(await brain()).findByText(/It costs more now/)).toBeTruthy();
    await waitFor(() => expect(reads()).toBe(2));
  });

  it("does not test a model that cannot be priced, and says why", async () => {
    const blocked = { ...CLOUD, testCost: null, testBlocked: "No price is known for this model." };
    rig({ read: () => ok(picker({ current: blocked })) });
    const el = await brain();
    expect((within(el).getByRole("button", { name: "Test this model" }) as HTMLButtonElement).disabled).toBe(true);
    expect(el.textContent).toContain("No price is known for this model.");
  });

  it("writes with the hash of the last save, and hands the new one on", async () => {
    const { posts, shas } = rig({
      post: () => ok({ edited: { entry: { id: "e" }, sha256: "sha-new", label: "Model" }, review: null }),
    });
    await pickModel(/big-one/);
    await waitFor(() => expect(shas).toEqual(["sha-now", "sha-new"]));
    expect(posts[0]).toEqual({
      path: SET,
      body: { slot: "model", choice: { account: "cloud", model: "big-one" }, beforeSha256: "sha-now" },
    });
  });

  it("sends the token only after the yes, for the same request", async () => {
    const issued = {
      requestId: "r1",
      itemId: "i",
      expiresAt: "2099-01-01T00:00:00.000Z",
      words: "Read it first.",
      preview: {
        diff: { text: "", label: "d", untrusted: true },
        words: "",
        widenings: [{ text: "Lets seat alpha call the Account cloud.", label: "w", untrusted: true }],
      },
    };
    const { posts, waiter } = rig({
      post: (_path, body) => {
        if (body.confirmToken !== undefined)
          return ok({ edited: { entry: { id: "e" }, sha256: "sha-new", label: "Model" }, review: "Review it." });
        waiterOf().receive({ requestId: "r1", token: TOKEN });
        return ok(issued, 202);
      },
    });
    const waiterOf = () => waiter;
    await pickModel(/big-one/);
    const dialog = await screen.findByRole("dialog", { name: "Review 1 change" });
    expect(dialog.textContent).toContain("Lets seat alpha call the Account cloud.");
    expect(posts).toHaveLength(1);
    fireEvent.click(within(dialog).getByRole("button", { name: "Yes, allow this access" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]?.body).toEqual({ ...posts[0]?.body, confirmToken: TOKEN });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Review 1 change" })).toBeNull());
    expect(waiter.size).toBe(0);
  });

  it("shows a refused pick in the server's words", async () => {
    rig({ post: () => no("config-changed", "The file changed. Nothing was written.") });
    await pickModel(/big-one/);
    expect((await within(await brain()).findByRole("alert")).textContent).toContain("Nothing was written.");
  });

  it("says why Reload had nothing to review", async () => {
    const { onReview } = rig({
      read: () => ok(picker({ review: "Nobody has reviewed where cloud sends its calls." })),
      review: async () => "The project is what you approved.",
    });
    fireEvent.click(within(await brain()).getByRole("button", { name: "Review where its calls go…" }));
    expect(onReview).toHaveBeenCalledOnce();
    expect((await within(await brain()).findByRole("alert")).textContent).toContain("what you approved");
  });

  it("keeps the newer of two reads that answer out of order", async () => {
    const answers: Array<(a: Answer<unknown>) => void> = [];
    const { edits } = rig({ read: () => new Promise((done) => answers.push(done)) });
    act(() => edits.bump());
    await waitFor(() => expect(answers).toHaveLength(2));
    await act(async () => answers[1]?.(ok(picker({ current: CLOUD, currentLabel: "Cloud › big-one" }))));
    await act(async () => answers[0]?.(ok(picker())));
    expect(within(await brain()).getByRole("button", { name: "Model: Cloud › big-one" })).toBeTruthy();
  });

  it("offers to read again when the models cannot be read", async () => {
    let up = false;
    rig({ read: () => (up ? ok(picker()) : no("config-unreadable", "The config cannot be read.")) });
    const el = await brain();
    expect(el.textContent).toContain("The config cannot be read.");
    up = true;
    fireEvent.click(within(el).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: /^Model: / })).toBeTruthy();
  });

  it("says so when a later read fails, and keeps what it showed", async () => {
    let up = true;
    const { edits } = rig({ read: () => (up ? ok(picker()) : no("config-unreadable", "The config cannot be read.")) });
    await brain();
    up = false;
    act(() => edits.bump());
    expect(await screen.findByText(/The config cannot be read\./)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Model: LM Studio › small-one" })).toBeTruthy();
    up = true;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByText(/The config cannot be read\./)).toBeNull());
  });

  // Story 12.67: the server gives the marker for a name shaped as a key.
  it("shows a hidden model as the current one, and sends nothing when it is chosen again", async () => {
    const hidden = row("local-lmstudio", "[redacted]");
    const group = { account: "local-lmstudio", label: "LM Studio", onThisMac: true, words: null, typed: false };
    const { posts } = rig({
      read: () =>
        ok(
          picker({
            current: hidden,
            currentLabel: "LM Studio › [redacted]",
            groups: [{ ...group, rows: [SMALL, hidden] }],
          }),
        ),
    });
    fireEvent.click(within(await brain()).getByRole("button", { name: "Model: LM Studio › [redacted]" }));
    const option = screen.getByRole("option", { name: /\[redacted\].*✓ current/ });
    expect(option.getAttribute("aria-selected")).toBe("true");
    fireEvent.click(option);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a model" })).toBeNull());
    expect(posts).toEqual([]);
  });

  it("keeps the focus on the test's button while the test runs", async () => {
    rig({ post: () => new Promise(() => {}) });
    const button = within(await brain()).getByRole("button", { name: "Test this model" }) as HTMLButtonElement;
    button.focus();
    fireEvent.click(button);
    expect(button.getAttribute("aria-disabled")).toBe("true");
    // A disabled button would drop the focus, and Escape would miss the sheet.
    expect(button.disabled).toBe(false);
  });

  it("draws two file chips without a key clash", async () => {
    const warned = vi.spyOn(console, "error").mockImplementation(() => {});
    const file = (words: string) => ({ kind: "files", words, mark: "known", source: "Known" });
    rig({ read: () => ok(picker({ current: { ...CLOUD, chips: [file("Reads PDF"), file("Reads images")] } })) });
    expect((await brain()).textContent).toContain("Reads images");
    expect(warned).not.toHaveBeenCalled();
    warned.mockRestore();
  });

  it("takes a second pick while the list is read again after the first", async () => {
    let first = true;
    const { posts } = rig({
      read: () => {
        if (!first) return new Promise(() => {});
        first = false;
        return ok(picker());
      },
      post: () => ok({ edited: { entry: { id: "e" }, sha256: "sha-new", label: "Model" }, review: null }),
    });
    await pickModel(/big-one/);
    await waitFor(() => expect(posts).toHaveLength(1));
    fireEvent.click(within(await brain()).getByRole("button", { name: /^Fallback: / }));
    fireEvent.click(screen.getByRole("option", { name: /big-one/ }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]?.body).toMatchObject({ slot: "fallback", beforeSha256: "sha-new" });
    // Back to the model the old list still calls current: a pick like any other.
    await pickModel(/small-one/);
    await waitFor(() => expect(posts).toHaveLength(3));
  });

  it("says so when a pick meets one that is still being saved", async () => {
    const { posts } = rig({ post: () => new Promise(() => {}) });
    await pickModel(/big-one/);
    fireEvent.click(within(await brain()).getByRole("button", { name: /^Fallback: / }));
    fireEvent.click(screen.getByRole("option", { name: /big-one/ }));
    expect((await within(await brain()).findByRole("alert")).textContent).toContain("still being saved");
    expect(posts).toHaveLength(1);
  });

  it("says once why a test failed", async () => {
    const why = "Tool call failed: the model answered in prose.";
    rig({
      post: () =>
        ok({
          passed: false,
          lines: [why, "Schema output passed"],
          sentence: `${why} Its Tools chip does not read tested.`,
          notes: [],
        }),
    });
    fireEvent.click(within(await brain()).getByRole("button", { name: "Test this model" }));
    await screen.findByText("Schema output passed");
    expect((await brain()).textContent?.split(why)).toHaveLength(2);
  });

  it("filters by model and by Account, and walks the options with the arrows", async () => {
    rig();
    fireEvent.click(within(await brain()).getByRole("button", { name: /^Model: / }));
    const filter = screen.getByRole("combobox", { name: "Filter models" });
    const active = () => document.getElementById(filter.getAttribute("aria-activedescendant") ?? "")?.textContent;
    expect(active()).toContain("small-one");
    fireEvent.keyDown(filter, { key: "ArrowDown" });
    expect(active()).toContain("big-one");
    fireEvent.keyDown(filter, { key: "ArrowDown" });
    expect(active()).toContain("small-one");
    fireEvent.change(filter, { target: { value: "cloud" } });
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(active()).toContain("big-one");
    fireEvent.change(filter, { target: { value: "nothing like it" } });
    expect(screen.queryAllByRole("option")).toHaveLength(0);
    expect(screen.getByText("No model matches.")).toBeTruthy();
  });
});
