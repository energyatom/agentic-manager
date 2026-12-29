// @vitest-environment happy-dom
// Story 5.9: the sheet's Tools & connectors, Budget and touch panel with a
// scripted API. The browser spec seat-access.spec.ts covers them end to end;
// here are the words, the amounts and the answers a real server gives rarely.
import { cleanup, createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import type { SeatAccessDto } from "../api/generated/SeatAccessDto";
import { TokenWaiter } from "../confirm/confirm";
import { amountText, changeKey, moneyWords, newLines, parseAmount, raises } from "./access";
import { AccessSection } from "./AccessSection";
import { EditsStore } from "./edits";

const PATH = "/api/v1/seats/alpha/access";
const TOKEN = "cd".repeat(32);

const ACCESS: SeatAccessDto = {
  seat: "alpha",
  seatName: "Alpha",
  human: false,
  beforeSha256: "a1",
  groups: [
    {
      id: "built-in",
      name: "Built-in",
      chips: [
        {
          id: "remember",
          name: "Remember",
          class: "local-write",
          hosts: [],
          note: "Comes with Memory.",
          remove: { kind: "capability", capability: "memory", on: false },
        },
        {
          id: "read_skill_file",
          name: "Read skill file",
          class: "read",
          hosts: [],
          note: "Comes with the seat's skills.",
          remove: null,
        },
      ],
    },
    { id: "connectors", name: "Connectors", chips: [] },
    { id: "readers", name: "Readers", chips: [] },
  ],
  library: [
    {
      id: "tables",
      group: "built-in",
      name: "Tables",
      words: "Reads its team's tables.",
      class: "local-write",
      price: null,
      action: "Switch on Tables",
      change: { kind: "capability", capability: "tables", on: true },
    },
    {
      id: "web_search",
      group: "built-in",
      name: "Web search",
      words: "Search words go to search engines.",
      class: "read",
      price: null,
      action: "Switch on Web search",
      change: { kind: "capability", capability: "web_search", on: true },
    },
    {
      id: "web_search:paid",
      group: "built-in",
      name: "Web search, by paid",
      words: "Search words go to the Account paid.",
      class: "read",
      price: "≈ 0.70 EUR per search",
      action: "Use paid for Web search",
      change: { kind: "capability", capability: "web_search", on: true, provider: "paid" },
    },
  ],
  hosts: ["site-a.example"],
  budget: {
    currency: "EUR",
    perRun: null,
    scheduledPerRun: null,
    perWeek: 40_000_000,
    perMonth: null,
    stopOnBreach: true,
  },
  touch: {
    reads: ["What its steps are given"],
    writes: ["Its memory"],
    sendsOut: [],
    leaves: [],
    never: ["email"],
    note: "Counted as staying on this Mac: models of here.",
    summary: "Can touch",
  },
};

const ok = (data: unknown, status = 200): Answer<unknown> => ({ ok: true, status, data });
const no = (code: string, message: string): Answer<unknown> => ({ ok: false, error: { code, message } as never });
const SAVED = ok({ file: "seats/alpha.md", sha256: "a2", label: "Tools" });

function rig(
  opts: {
    read?: () => Answer<unknown>;
    post?: (body: Record<string, unknown>, waiter: TokenWaiter) => Answer<unknown>;
  } = {},
) {
  const posts: Array<Record<string, unknown>> = [];
  const waiter = new TokenWaiter();
  const api: Api = {
    get: async <T,>(path: string) => {
      expect(path).toBe(PATH);
      return (opts.read?.() ?? ok(ACCESS)) as Answer<T>;
    },
    post: async <T,>(path: string, body: unknown) => {
      expect(path).toBe(PATH);
      posts.push(body as Record<string, unknown>);
      return (opts.post?.(body as Record<string, unknown>, waiter) ?? SAVED) as Answer<T>;
    },
  };
  const edits = new EditsStore(api);
  let sha = "a1";
  const view = render(
    <AccessSection
      api={api}
      seatId="alpha"
      edits={edits}
      waiter={waiter}
      change={async (work) => {
        const done = await work(sha);
        if (done.sha !== undefined) sha = done.sha;
        return done.value;
      }}
    />,
  );
  return { posts, edits, view };
}

const region = (name: string) => screen.findByRole("region", { name });
const add = async (name: RegExp) => {
  fireEvent.click(within(await region("Tools & connectors")).getByRole("button", { name: "Add tool" }));
  fireEvent.click(screen.getByRole("option", { name }));
};
/** A server that widens every change: call 1 asks, call 2 saves. */
const asks = (body: Record<string, unknown>, waiter: TokenWaiter): Answer<unknown> => {
  if (body["confirmToken"] !== undefined) return SAVED;
  waiter.receive({ requestId: "r1", token: TOKEN });
  const sentences = (body["changes"] as unknown[]).map((_, i) => ({
    text: `Effect ${i}`,
    label: `effect-${i}`,
    untrusted: true,
  }));
  return ok({ requestId: "r1", words: "", preview: { diff: sentences[0], words: "", widenings: sentences } }, 202);
};

afterEach(cleanup);

describe("amounts", () => {
  it("are read and written to the last digit", () => {
    for (const [text, micro] of [
      ["40", 40_000_000],
      ["52.5", 52_500_000],
      ["0.000001", 1],
      ["0", 0],
    ] as const) {
      expect(parseAmount(text)).toBe(micro);
      expect(amountText(micro)).toBe(text);
    }
    expect(parseAmount("  ")).toBeNull();
    for (const wrong of ["-1", "1,5", "1e3", "0.0000001", "x"]) expect(parseAmount(wrong)).toBeUndefined();
    expect(moneyWords(22_500_000, "EUR")).toBe("22.50 EUR");
  });

  it("know what lets a seat spend more", () => {
    expect(raises(1, 2)).toBe(true);
    expect(raises(1, null)).toBe(true);
    expect(raises(2, 1)).toBe(false);
    expect(raises(null, 5)).toBe(false);
  });
});

it("names what a change is about, and the lines that are new", () => {
  expect(changeKey({ kind: "capability", capability: "web_search", on: true, provider: "paid" })).toBe(
    changeKey({ kind: "capability", capability: "web_search", on: false }),
  );
  const after = { ...ACCESS.touch, sendsOut: [{ host: "a.example", what: "words" }] };
  expect([...newLines(ACCESS.touch, after)]).toEqual(["sendsOut a.example: words"]);
});

describe("the access sections", () => {
  it("sends a removal at once, and leaves what something else gives", async () => {
    const { posts } = rig();
    const tools = await region("Tools & connectors");
    fireEvent.keyDown(within(tools).getByRole("button", { name: "Read skill file" }), { key: "Backspace" });
    expect(posts).toEqual([]);
    expect(tools.textContent).toContain("Comes with the seat's skills.");
    fireEvent.keyDown(within(tools).getByRole("button", { name: "Remember" }), { key: "Backspace" });
    await waitFor(() =>
      expect(posts).toEqual([
        { changes: [{ kind: "capability", capability: "memory", on: false }], beforeSha256: "a1" },
      ]),
    );
  });

  it("keeps one choice of provider, and confirms everything by one token", async () => {
    const { posts } = rig({ post: asks });
    await add(/^Web search Search/);
    await add(/^Web search, by paid/);
    await add(/^Tables/);
    fireEvent.click(screen.getByRole("button", { name: "Review 2 changes…" }));
    // One of a list may give nothing more, so no claim is made of each.
    const lead = "Taken together, these changes widen what this seat can touch. They apply together, or not at all.";
    expect(await screen.findByText(lead)).toBeTruthy();
    expect(screen.queryByText(/Each one widens/)).toBeNull();
    fireEvent.click(await screen.findByRole("button", { name: "Make these 2 changes" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    const changes = [ACCESS.library[2]?.change, ACCESS.library[0]?.change];
    expect(posts).toEqual([
      { changes, beforeSha256: "a1" },
      { changes, beforeSha256: "a1", confirmToken: TOKEN },
    ]);
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Review/ })).toBeNull());
  });

  // The HTML standard asks a drop target to cancel both `dragenter` and
  // `dragover`. A drag of anything else is not taken.
  it("takes a row dragged from the library, and no other drag", async () => {
    rig();
    const tools = await region("Tools & connectors");
    const heading = within(tools).getByRole("heading", { name: "Tools & connectors" });
    expect(fireEvent.dragEnter(heading), "not a row").toBe(true);
    expect(fireEvent.dragOver(heading), "not a row").toBe(true);
    fireEvent.click(within(tools).getByRole("button", { name: "Add tool" }));
    const given: string[] = [];
    const row = screen.getByRole("option", { name: /^Tables/ });
    const start = createEvent.dragStart(row, {
      dataTransfer: { setData: (type: string) => given.push(type), effectAllowed: "" },
    }) as DragEvent;
    fireEvent(row, start);
    expect(given, "Firefox starts no drag without data").toEqual(["text/plain"]);
    // The row allows a copy only, so the section must ask for a copy: a
    // browser refuses a drop whose two sides disagree.
    expect(start.dataTransfer?.effectAllowed).toBe("copy");
    for (const make of [createEvent.dragEnter, createEvent.dragOver]) {
      const event = make(heading, { dataTransfer: { dropEffect: "move" } }) as DragEvent;
      expect(fireEvent(heading, event), event.type).toBe(false);
      expect(event.dataTransfer?.dropEffect, event.type).toBe("copy");
    }
    fireEvent.drop(heading);
    expect(await screen.findByRole("button", { name: "Review 1 change…" })).toBeTruthy();
  });

  it("says a refusal in the dialog and keeps the change waiting", async () => {
    rig({
      post: (body, waiter) =>
        body["confirmToken"] === undefined ? asks(body, waiter) : no("confirm-token-invalid", "Not valid."),
    });
    await add(/^Tables/);
    fireEvent.click(screen.getByRole("button", { name: "Review 1 change…" }));
    fireEvent.click(await screen.findByRole("button", { name: "Switch on Tables" }));
    expect((await screen.findByRole("alert")).textContent).toContain("Not valid.");
    fireEvent.click(screen.getByRole("button", { name: "Keep current access" }));
    expect(screen.getByRole("button", { name: "Review 1 change…" })).toBeTruthy();
  });

  it("saves a lower cap, holds a higher one, and refuses what is not an amount", async () => {
    const { posts } = rig();
    const week = within(await region("Budget")).getByRole("textbox", { name: "Per week" });
    const type = (value: string) => {
      fireEvent.change(week, { target: { value } });
      fireEvent.blur(week);
    };
    type("many");
    expect((await region("Budget")).textContent).toContain("Write an amount");
    type("41");
    expect(await screen.findByRole("button", { name: "Review 1 change…" })).toBeTruthy();
    expect((await region("Budget")).textContent).toContain("1.00 EUR more");
    type("");
    await waitFor(async () => expect((await region("Budget")).textContent).toContain("No cap; it is 40.00 EUR now"));
    expect(posts).toEqual([]);
    type("39");
    await waitFor(() =>
      expect(posts).toEqual([{ changes: [{ kind: "cap", cap: "per_week", micro: 39_000_000 }], beforeSha256: "a1" }]),
    );
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Review/ })).toBeNull());
  });

  it("drops a raise that waits once its field says something else", async () => {
    const { posts } = rig();
    const week = within(await region("Budget")).getByRole("textbox", { name: "Per week" });
    fireEvent.change(week, { target: { value: "41" } });
    fireEvent.blur(week);
    expect(await screen.findByRole("button", { name: "Review 1 change…" })).toBeTruthy();
    fireEvent.change(week, { target: { value: "41x" } });
    fireEvent.blur(week);
    expect(screen.queryByRole("button", { name: /^Review/ })).toBeNull();
    expect((await region("Budget")).textContent).toContain("Write an amount");
    expect(posts).toEqual([]);
  });

  it("keeps a raise typed while the one before it is confirmed", async () => {
    const { posts } = rig({ post: asks });
    const week = within(await region("Budget")).getByRole("textbox", { name: "Per week" });
    fireEvent.change(week, { target: { value: "41" } });
    fireEvent.blur(week);
    fireEvent.click(await screen.findByRole("button", { name: "Review 1 change…" }));
    fireEvent.change(week, { target: { value: "42" } });
    fireEvent.blur(week);
    fireEvent.click(await screen.findByRole("button", { name: "Raise the cap" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]?.["changes"]).toEqual([{ kind: "cap", cap: "per_week", micro: 41_000_000 }]);
    await waitFor(() => expect(screen.queryByRole("button", { name: "Raise the cap" })).toBeNull());
    expect(screen.getByRole("button", { name: "Review 1 change…" })).toBeTruthy();
  });

  it("names the change in review on its button, and forgets the same one typed again", async () => {
    rig({ post: asks });
    const week = within(await region("Budget")).getByRole("textbox", { name: "Per week" });
    fireEvent.change(week, { target: { value: "41" } });
    fireEvent.blur(week);
    fireEvent.click(await screen.findByRole("button", { name: "Review 1 change…" }));
    fireEvent.change(week, { target: { value: "" } });
    fireEvent.blur(week);
    expect(await screen.findByRole("button", { name: "Raise the cap" })).toBeTruthy();
    fireEvent.change(week, { target: { value: "41" } });
    fireEvent.blur(week);
    fireEvent.click(screen.getByRole("button", { name: "Raise the cap" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Review|^Raise/ })).toBeNull());
  });

  it("says what the panel cannot see", async () => {
    rig();
    expect((await region("What this seat can touch")).textContent).toContain("Counted as staying on this Mac");
  });

  it("saves a lower cap still in its field when the sheet goes away, once", async () => {
    const { posts, view } = rig();
    const week = within(await region("Budget")).getByRole("textbox", { name: "Per week" });
    fireEvent.change(week, { target: { value: "10" } });
    view.unmount();
    await waitFor(() => expect(posts).toHaveLength(1));
  });

  it("holds an ask in the place of a stop", async () => {
    const { posts } = rig();
    const breach = within(await region("Budget")).getByRole("combobox", { name: "On breach" });
    expect((breach as HTMLSelectElement).value).toBe("stop");
    fireEvent.change(breach, { target: { value: "ask" } });
    expect(screen.getByRole("button", { name: "Review 1 change…" })).toBeTruthy();
    fireEvent.change(breach, { target: { value: "stop" } });
    expect(screen.queryByRole("button", { name: /^Review/ })).toBeNull();
    expect(posts).toEqual([]);
  });

  it("draws names and sentences as text", async () => {
    const bad = "<img src=x onerror=alert(1)>";
    rig({ read: () => ok({ ...ACCESS, touch: { ...ACCESS.touch, reads: [bad] } }) });
    const touch = await region("What this seat can touch");
    expect(touch.textContent).toContain(bad);
    expect(touch.querySelector("img")).toBeNull();
  });

  it("shows a person's seat no tools, and says a failed read", async () => {
    rig({ read: () => ok({ ...ACCESS, human: true, groups: [], library: [] }) });
    await region("What this seat can touch");
    expect(screen.queryByRole("region", { name: "Budget" })).toBeNull();
    cleanup();
    rig({ read: () => no("config-unreadable", "The config cannot be read.") });
    expect((await region("Tools & connectors")).textContent).toContain("The config cannot be read.");
  });
});
