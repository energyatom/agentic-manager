// @vitest-environment happy-dom
// Story 5.9: the sheet's Tools & connectors, Budget and touch panel with a
// scripted API. The browser spec seat-access.spec.ts covers them end to end;
// here are the words, the amounts and the answers a real server gives rarely.
import { cleanup, createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import type { DropSourceDto } from "../api/generated/DropSourceDto";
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
  card: {
    capabilities: [
      {
        id: "web_search",
        name: "Web search",
        on: true,
        provider: "Paid",
        lets: "Lets Alpha search the web.",
        providers: [
          { account: null, name: "Built-in", price: "Free · no key", current: false },
          { account: "paid", name: "Paid", price: "≈ 0.70 EUR per search", current: true },
        ],
      },
      {
        id: "folder_access",
        name: "Folder access",
        on: true,
        provider: null,
        lets: "Lets Alpha read files in the folders you link.",
        providers: [],
      },
      {
        id: "tables",
        name: "Tables",
        on: false,
        provider: null,
        lets: "Lets Alpha read its team's tables.",
        providers: [],
      },
    ],
    folders: [
      {
        id: "inputs",
        path: "files/inputs",
        write: false,
        include: [],
        exclude: [],
        files: 3,
        badges: [
          { ext: "CSV", files: 2, reads: "text", reason: null },
          { ext: "XLSX", files: 1, reads: "no", reason: "Alpha's model small cannot read .xlsx files." },
        ],
        problem: null,
      },
    ],
    textFallback: true,
    leavesTo: ["api.cloud.example"],
    skills: [
      { id: "plain", name: "plain", description: "Says it plainly.", references: 1, asks: [], attached: true },
      {
        id: "asking",
        name: "asking",
        description: "Asks for a tool.",
        references: 0,
        asks: [{ tool: "read_pdf_url", granted: false }],
        attached: false,
      },
    ],
    references: [{ file: "guide.md", note: null, size: 2048 }],
    links: [
      { title: "Far", url: "https://far.example/a", group: "Read first", host: "far.example", allowed: false, canAllow: true },
      { title: "Near", url: "https://site-a.example/b", group: null, host: "site-a.example", allowed: true, canAllow: true },
    ],
    budgetIsTemplate: false,
  },
};

const ok = (data: unknown, status = 200): Answer<unknown> => ({ ok: true, status, data });
const no = (code: string, message: string): Answer<unknown> => ({ ok: false, error: { code, message } as never });
const SAVED = ok({ file: "seats/alpha.md", sha256: "a2", label: "Tools" });

function rig(
  opts: {
    read?: () => Answer<unknown>;
    post?: (body: Record<string, unknown>, waiter: TokenWaiter) => Answer<unknown>;
    /** The answer of any other route. */
    other?: (path: string, body: unknown) => Answer<unknown>;
    drops?: DropSourceDto[];
  } = {},
) {
  const posts: Array<Record<string, unknown>> = [];
  const others: Array<{ path: string; body: unknown }> = [];
  const dropped: string[] = [];
  const brain: number[] = [];
  const waiter = new TokenWaiter();
  const api: Api = {
    get: async <T,>(path: string) => {
      expect(path).toBe(PATH);
      return (opts.read?.() ?? ok(ACCESS)) as Answer<T>;
    },
    post: async <T,>(path: string, body: unknown) => {
      if (opts.other !== undefined && path !== PATH) {
        others.push({ path, body });
        return opts.other(path, body) as Answer<T>;
      }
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
      drops={opts.drops}
      onDropped={(source) => dropped.push(source)}
      onChooseModel={() => brain.push(1)}
    />,
  );
  return { posts, others, dropped, brain, edits, view };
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
    const lead =
      "Taken together, these changes give this seat more than it has now. They apply together, or not at all.";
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

  // Story 5.17 (DR-541): what the dialog says above one change, and a line
  // that the server marks as giving nothing more.
  it("leads a single change with the words for one", async () => {
    rig({ post: asks });
    await add(/^Tables/);
    fireEvent.click(screen.getByRole("button", { name: "Review 1 change…" }));
    expect(await screen.findByText("This widens what the project's seats can touch.")).toBeTruthy();
    expect(screen.queryByText(/Taken together/)).toBeNull();
  });

  it("lists a change that gives nothing more beside one that does", async () => {
    const said = ["Alpha gets Tables.", "Alpha keeps Web search. This gives nothing more."];
    rig({
      post: (_body, waiter) => {
        waiter.receive({ requestId: "r1", token: TOKEN });
        const widenings = said.map((text, i) => ({ text, label: `effect-${i}`, untrusted: true }));
        return ok({ requestId: "r1", words: "", preview: { diff: widenings[0], words: "", widenings } }, 202);
      },
    });
    await add(/^Tables/);
    await add(/^Web search Search/);
    fireEvent.click(screen.getByRole("button", { name: "Review 2 changes…" }));
    const list = await screen.findByRole("list", { name: "Changes" });
    expect(within(list).getAllByRole("listitem").map((li) => li.textContent)).toEqual(
      said.map((line) => expect.stringContaining(line)),
    );
    expect(screen.getByText(/^Taken together, these changes give this seat more than it has now/)).toBeTruthy();
  });
});

// Story 5.17: the Agent card's sections over the same read and changes.
describe("the card", () => {
  const change = (posts: Array<Record<string, unknown>>) => posts.flatMap((p) => p["changes"] as unknown[]);
  const chip = async (name: RegExp) => within(await region("Capabilities")).getByRole("button", { name });

  it("draws the sections in order, with the summary at the foot", async () => {
    const { view } = rig();
    await region("Capabilities");
    const names = [...view.container.querySelectorAll("section")].map((s) => s.getAttribute("aria-label"));
    expect(names).toEqual([
      "Capabilities",
      "Skills",
      "Tools & connectors",
      "Knowledge & inbox",
      "Tasks",
      "Memory notes",
      "Budget",
      "What this seat can touch",
    ]);
    expect(view.container.querySelector(".card-foot")?.textContent).toBe("Can touch");
  });

  it("switches a capability off at once, and holds one switched on, drawn off", async () => {
    const { posts } = rig();
    const capabilities = await region("Capabilities");
    expect(capabilities.textContent).toContain("2 of 3 on");
    const tables = await chip(/^Tables/);
    expect(tables.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(tables);
    expect(tables.getAttribute("aria-pressed"), "never half-on").toBe("false");
    expect(tables.getAttribute("data-waiting")).toBe("true");
    expect(capabilities.textContent).toContain("2 of 3 on");
    expect(posts).toEqual([]);
    expect(screen.getByRole("button", { name: "Review 1 change…" })).toBeTruthy();
    fireEvent.click(tables);
    expect(screen.queryByRole("button", { name: /^Review/ })).toBeNull();

    const search = await chip(/^Web search/);
    expect(search.textContent, "the provider only when it is not built in").toContain("Paid");
    expect((await chip(/^Folder access/)).textContent).toContain("1 folder");
    fireEvent.click(search);
    await waitFor(() => expect(change(posts)).toEqual([{ kind: "capability", capability: "web_search", on: false }]));
  });

  it("opens a chip's details by its arrow or Alt+Return, with the providers and their prices", async () => {
    const { posts } = rig();
    fireEvent.keyDown(await chip(/^Web search/), { key: "Enter", altKey: true });
    const details = screen.getByRole("dialog", { name: "Web search" });
    expect(details.textContent).toContain("Lets Alpha search the web.");
    const menu = within(details).getByRole("combobox", { name: "Provider" }) as HTMLSelectElement;
    expect([...menu.options].map((o) => o.text)).toEqual([
      "Built-in · Free · no key",
      "Paid · ≈ 0.70 EUR per search",
      "+ Add Account…",
    ]);
    expect(menu.selectedOptions[0]?.text).toContain("Paid");
    fireEvent.change(menu, { target: { value: "" } });
    expect(posts, "a provider is reviewed like a switch").toEqual([]);
    expect(screen.getByRole("button", { name: "Review 1 change…" })).toBeTruthy();
    fireEvent.keyDown(menu, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Web search" })).toBeNull();
    fireEvent.click(await chip(/^Details of Tables/));
    expect(screen.getByRole("dialog", { name: "Tables" }).textContent).toContain("Lets Alpha read its team's tables.");
  });

  it("shows a folder's files as its model gets them, and where they go", async () => {
    const { posts, brain } = rig();
    fireEvent.click(await chip(/^Details of Folder access/));
    const details = screen.getByRole("dialog", { name: "Folder access" });
    for (const part of [
      "files/inputs",
      "All files",
      "3 files",
      "CSV ✓ text",
      "XLSX ✗",
      "Alpha's model small cannot read .xlsx files.",
      "Leaves this Mac → api.cloud.example",
      "Office files and images are never converted.",
    ]) {
      expect(details.textContent, part).toContain(part);
    }
    fireEvent.click(within(details).getByRole("button", { name: "Choose a model…" }));
    expect(brain).toHaveLength(1);
    fireEvent.click(await chip(/^Details of Folder access/));
    const again = screen.getByRole("dialog", { name: "Folder access" });
    fireEvent.click(within(again).getByRole("button", { name: "Read only: let it write in files/inputs" }));
    await waitFor(() => expect(change(posts)).toEqual([{ kind: "folder-access", folder: "inputs", write: true }]));
    fireEvent.change(within(again).getByRole("textbox", { name: "Folder to link" }), { target: { value: " ~/notes " } });
    fireEvent.click(within(again).getByRole("button", { name: "Link folder…" }));
    await waitFor(() => expect(change(posts)[1]).toEqual({ kind: "link-folder", path: "~/notes" }));
    fireEvent.click(within(again).getByRole("switch", { name: "Text fallback for text-only models" }));
    await waitFor(() => expect(change(posts)[2]).toEqual({ kind: "text-fallback", on: false }));
    fireEvent.click(within(again).getByRole("button", { name: "Unlink files/inputs" }));
    await waitFor(() => expect(change(posts)[3]).toEqual({ kind: "unlink-folder", folder: "inputs" }));
  });

  it("names the button that confirms a folder", async () => {
    rig({ post: asks });
    fireEvent.click(await chip(/^Details of Folder access/));
    const details = screen.getByRole("dialog", { name: "Folder access" });
    fireEvent.change(within(details).getByRole("textbox", { name: "Folder to link" }), { target: { value: "~/notes" } });
    fireEvent.click(within(details).getByRole("button", { name: "Link folder…" }));
    expect(await screen.findByRole("button", { name: "Link folder" })).toBeTruthy();
  });

  it("attaches a skill by S, a filter and Return, and detaches with Delete", async () => {
    const { posts } = rig();
    const skills = await region("Skills");
    // Story 5.57: word for word as in EXPERIENCE.md (Skills), and the old words are gone.
    expect(
      within(skills).getByText(
        "A skill adds instructions. The first one also lets this seat read the skill's own files.",
      ),
    ).toBeTruthy();
    expect(skills.textContent).not.toContain("never access");
    expect(within(skills).getByText("1 reference file")).toBeTruthy();
    fireEvent.click(within(skills).getByRole("button", { name: "Attach skill…" }));
    const filter = screen.getByRole("combobox", { name: "Filter skills" });
    fireEvent.change(filter, { target: { value: "ask" } });
    expect(screen.getByRole("option", { name: /^asking/ }).textContent).toContain("Asks for read_pdf_url");
    fireEvent.keyDown(filter, { key: "Enter" });
    await waitFor(() => expect(change(posts)).toEqual([{ kind: "skill", skill: "asking", on: true }]));
    fireEvent.keyDown(within(skills).getByRole("listitem", { name: "plain" }), { key: "Backspace" });
    await waitFor(() => expect(change(posts)[1]).toEqual({ kind: "skill", skill: "plain", on: false }));
  });

  it("marks a tool a skill asks for and the seat has not, and opens the library for it", async () => {
    const skills = ACCESS.card.skills.map((s) => ({ ...s, attached: true }));
    rig({ read: () => ok({ ...ACCESS, card: { ...ACCESS.card, skills } }) });
    const section = await region("Skills");
    expect(section.textContent).toContain("read_pdf_url not granted");
    fireEvent.click(within(section).getByRole("button", { name: "Add in Tools & connectors…" }));
    expect(screen.getByRole("dialog", { name: "Tools library" })).toBeTruthy();
  });

  it("collapses what is empty or as the template has it, and opens on a press", async () => {
    const card = { ...ACCESS.card, skills: [], references: [], links: [], budgetIsTemplate: true };
    rig({ read: () => ok({ ...ACCESS, card }) });
    const skills = await region("Skills");
    fireEvent.click(within(skills).getByRole("button", { name: "No skills · Attach…" }));
    expect(within(skills).getByRole("button", { name: "Attach skill…" })).toBeTruthy();
    const budget = await region("Budget");
    expect(within(budget).queryByRole("textbox")).toBeNull();
    const line = within(budget).getByRole("button");
    expect(line.textContent).toBe("Budget · no cap per run · 40.00 EUR a week · template default");
    fireEvent.click(line);
    expect(within(budget).getByRole("textbox", { name: "Per week" })).toBeTruthy();
    const knowledge = await region("Knowledge & inbox");
    expect(within(knowledge).getByRole("button").textContent).toContain("No reference files");
  });

  it("allows a saved link's host through the same confirmation, and takes a link off", async () => {
    const { posts } = rig({ post: asks });
    const knowledge = await region("Knowledge & inbox");
    expect(knowledge.textContent).toContain("Read first");
    const far = within(knowledge).getByRole("listitem", { name: "Far" });
    expect(far.textContent).toContain("far.example");
    expect(far.textContent).toContain("Host not allowed");
    expect(within(knowledge).getByRole("listitem", { name: "Near" }).textContent).not.toContain("not allowed");
    expect(knowledge.querySelector("a"), "an address is text, never a link out").toBeNull();
    fireEvent.click(within(far).getByRole("button", { name: "Allow far.example…" }));
    fireEvent.click(await screen.findByRole("button", { name: "Keep current access" }));
    expect(change(posts)).toEqual([{ kind: "host", host: "far.example", on: true }]);
    fireEvent.click(within(far).getByRole("button", { name: "Allow far.example…" }));
    fireEvent.click(await screen.findByRole("button", { name: "Allow far.example" }));
    await waitFor(() => expect(posts.at(-1)?.["confirmToken"]).toBe(TOKEN));
  });

  it("saves a link with its title and group", async () => {
    const { posts } = rig();
    const knowledge = await region("Knowledge & inbox");
    fireEvent.click(within(knowledge).getByRole("button", { name: "Add link…" }));
    const type = (name: string, value: string) =>
      fireEvent.change(within(knowledge).getByRole("textbox", { name }), { target: { value } });
    type("Title", "One");
    type("Address", "https://one.example/");
    type("Group", " ");
    fireEvent.click(within(knowledge).getByRole("button", { name: "Save link" }));
    await waitFor(() =>
      expect(change(posts)).toEqual([{ kind: "add-link", title: "One", url: "https://one.example/" }]),
    );
    await waitFor(() => expect(within(knowledge).queryByRole("textbox", { name: "Title" })).toBeNull());
  });

  it("copies a picked file, then lists it, and asks before it takes one off", async () => {
    const { posts, others } = rig({ other: () => ok({ file: "a b.md", size: 4 }) });
    const knowledge = await region("Knowledge & inbox");
    expect(knowledge.textContent).toContain("guide.md");
    expect(knowledge.textContent).toContain("2 KB");
    expect(knowledge.textContent).toContain("Kept");
    const file = new File(["text"], "a b.md");
    fireEvent.change(within(knowledge).getByLabelText("Add file…"), { target: { files: [file] } });
    await waitFor(() => expect(change(posts)).toEqual([{ kind: "reference", file: "a b.md", on: true }]));
    expect(others).toEqual([{ path: "/api/v1/seats/alpha/reference/a%20b.md", body: file }]);
    fireEvent.click(within(knowledge).getByRole("button", { name: "Remove guide.md" }));
    expect(knowledge.textContent).toContain("The app keeps its copy");
    expect(change(posts)).toHaveLength(1);
    fireEvent.click(within(knowledge).getByRole("button", { name: "Take it off the list" }));
    await waitFor(() => expect(change(posts)[1]).toEqual({ kind: "reference", file: "guide.md", on: false }));
  });

  it("pastes links into the inbox, and names the hosts the seat may not open", async () => {
    const { others, dropped } = rig({
      drops: [{ id: "drops", name: "Drops", cleanup: "archive" }],
      other: () => ok({ file: "links-1.txt", links: 3, notAllowed: ["a.example", "b.example"], cannotOpen: ["10.0.0.1"] }),
    });
    const knowledge = await region("Knowledge & inbox");
    fireEvent.click(within(knowledge).getByRole("button", { name: "Paste links…" }));
    fireEvent.change(within(knowledge).getByRole("textbox", { name: "Links, one a line" }), {
      target: { value: "https://a.example/\n" },
    });
    fireEvent.click(within(knowledge).getByRole("button", { name: "Put in Drops" }));
    expect(await within(knowledge).findByText(/3 links saved as links-1.txt/)).toBeTruthy();
    expect(knowledge.textContent).toContain("Host not allowed: a.example, b.example");
    expect(knowledge.textContent).toMatch(/Cannot be opened [^:]*: 10\.0\.0\.1/);
    expect(within(knowledge).queryByRole("button", { name: "Allow 10.0.0.1…" })).toBeNull();
    expect(within(knowledge).getByRole("button", { name: "Allow a.example…" })).toBeTruthy();
    expect(others).toEqual([
      { path: "/api/v1/seats/alpha/links", body: { source: "drops", text: "https://a.example/\n" } },
    ]);
    expect(dropped).toEqual(["drops"]);
  });

  // The dialog in view is the one that is confirmed: a second request made
  // before its answer came waits until it is closed.
  it("never swaps an open confirmation for another", async () => {
    const { posts } = rig({ post: asks });
    fireEvent.click(await chip(/^Details of Folder access/));
    const details = screen.getByRole("dialog", { name: "Folder access" });
    fireEvent.change(within(details).getByRole("textbox", { name: "Folder to link" }), { target: { value: "~/notes" } });
    fireEvent.click(within(details).getByRole("button", { name: "Link folder…" }));
    fireEvent.click(within(details).getByRole("button", { name: "Read only: let it write in files/inputs" }));
    await screen.findByRole("button", { name: "Link folder" });
    await new Promise((done) => setTimeout(done, 20));
    expect(change(posts)).toEqual([{ kind: "link-folder", path: "~/notes" }]);
    fireEvent.click(screen.getByRole("button", { name: "Link folder" }));
    expect(await screen.findByRole("button", { name: "Let it write in files/inputs" })).toBeTruthy();
    expect(posts[1]?.["confirmToken"]).toBe(TOKEN);
    expect(change(posts)[2]).toEqual({ kind: "folder-access", folder: "inputs", write: true });
  });

  it("keeps the words of a refusal when the next request is saved", async () => {
    let first = true;
    const { posts } = rig({
      post: () => {
        if (!first) return SAVED;
        first = false;
        return no("invalid", "The folder is in use.");
      },
    });
    const next = await chip(/^(?!Details).*Folder access/);
    fireEvent.click(await chip(/^Details of Folder access/));
    const details = screen.getByRole("dialog", { name: "Folder access" });
    fireEvent.click(within(details).getByRole("button", { name: "Unlink files/inputs" }));
    fireEvent.click(next);
    await waitFor(() => expect(posts).toHaveLength(2));
    await new Promise((done) => setTimeout(done, 20));
    expect(screen.getByRole("alert").textContent).toContain("The folder is in use.");
  });

  // On the page's body no key reaches the sheet, Escape neither.
  it("keeps the focus in the panel when the row that had it goes away", async () => {
    let card = ACCESS.card;
    rig({
      read: () => ok({ ...ACCESS, card }),
      post: () => {
        card = { ...card, folders: [] };
        return SAVED;
      },
    });
    fireEvent.click(await chip(/^Details of Folder access/));
    const details = screen.getByRole("dialog", { name: "Folder access" });
    const unlink = within(details).getByRole("button", { name: "Unlink files/inputs" });
    unlink.focus();
    fireEvent.click(unlink);
    await waitFor(() => expect(unlink.isConnected).toBe(false));
    await waitFor(() => expect(details.contains(document.activeElement)).toBe(true));
  });

  it("offers no host to allow when that would open nothing, and says why", async () => {
    const odd = { title: "Odd", url: "https://odd.example:8443/", group: null, host: "odd.example" };
    const links = [{ ...odd, allowed: false, canAllow: false }];
    rig({ read: () => ok({ ...ACCESS, card: { ...ACCESS.card, links } }) });
    const row = within(await region("Knowledge & inbox")).getByRole("listitem", { name: "Odd" });
    expect(row.textContent).toContain("Cannot be opened");
    expect(within(row).queryByRole("button", { name: /^Allow/ })).toBeNull();
  });

  it("says what a link still needs", async () => {
    const { posts } = rig();
    const knowledge = await region("Knowledge & inbox");
    fireEvent.click(within(knowledge).getByRole("button", { name: "Add link…" }));
    fireEvent.click(within(knowledge).getByRole("button", { name: "Save link" }));
    expect(within(knowledge).getByRole("alert").textContent).toBe("A link needs a title and an address.");
    expect(posts).toEqual([]);
  });

  it("gives every kind of change its own key", () => {
    const keys = [
      changeKey({ kind: "folder-access", folder: "a", write: true }),
      changeKey({ kind: "folder-access", folder: "b", write: true }),
      changeKey({ kind: "link-folder", path: "a" }),
      changeKey({ kind: "skill", skill: "a", on: true }),
      changeKey({ kind: "add-link", title: "t", url: "a" }),
      changeKey({ kind: "reference", file: "a", on: true }),
      changeKey({ kind: "text-fallback", on: true }),
    ];
    expect(new Set(keys).size).toBe(keys.length);
    expect(changeKey({ kind: "unlink-folder", folder: "a" })).toBe(keys[0]);
  });
});
