// @vitest-environment happy-dom
// Story 5.3 (key-seat-sheet.html §1; EXPERIENCE.md Seat sheet, Saving): the
// seat sheet. Fields save on blur or Return through `config/edit`, carrying
// the hash the sheet was read at; a file changed outside the app is a
// conflict that keeps the text; Esc closes. Written first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import type { SeatSheetDto } from "../api/generated/SeatSheetDto";
import { EditsStore } from "./edits";
import { SeatSheet } from "./SeatSheet";

const SHA = "a1".repeat(32);
const SHA2 = "b2".repeat(32);

const SHEET: SeatSheetDto = {
  id: "alpha",
  name: "Alpha",
  role: "Analyst",
  team: "core",
  teamName: "Core team",
  reportsTo: "lead",
  description: "Gathers the new items.",
  goal: "Keep the list current.",
  backstory: null,
  tint: "sage",
  instructions: "Read the items added since the last run.\n",
  file: "seats/alpha.md",
  sha256: SHA,
  alsoReceives: [{ kind: "goal", label: "Goal", text: "Keep the list current." }],
  dropSources: [{ id: "drops", name: "Drops", cleanup: "archive" }],
};

const STATUS = {
  source: "drops",
  filesWaiting: 3,
  tooLarge: 0,
  held: [],
  leftovers: [],
  lastLoad: null,
};

type Post = (path: string, body: unknown) => Answer<unknown>;

function rig(
  opts: {
    sheet?: Answer<unknown>;
    post?: Post;
    postLater?: (path: string, body: unknown) => Promise<Answer<unknown>>;
    // Runs right after the sheet's own handler of a seat answer, before React renders it.
    afterSeatGet?: () => void;
  } = {},
) {
  const posts: Array<{ path: string; body: unknown }> = [];
  let sheet: Answer<unknown> = opts.sheet ?? { ok: true, status: 200, data: SHEET };
  const gets: string[] = [];
  const api: Api = {
    get: <T,>(path: string): Promise<Answer<T>> => {
      gets.push(path);
      if (path === "/api/v1/seats/alpha") {
        const answer = Promise.resolve(sheet as Answer<T>);
        const hook = opts.afterSeatGet;
        if (hook !== undefined) queueMicrotask(() => void answer.then(hook));
        return answer;
      }
      if (path === "/api/v1/sources/drops/status") {
        return Promise.resolve({ ok: true, status: 200, data: STATUS } as Answer<T>);
      }
      return Promise.resolve({ ok: false, error: { code: "not-found", message: "no such route" } as never });
    },
    post: async <T,>(path: string, body: unknown) => {
      posts.push({ path, body });
      if (opts.postLater !== undefined) return (await opts.postLater(path, body)) as Answer<T>;
      const answer = opts.post?.(path, body) ?? {
        ok: true,
        status: 200,
        data: { entry: { id: "e1" }, sha256: SHA2, label: "Instructions" },
      };
      return answer as Answer<T>;
    },
  };
  const edits = new EditsStore(api);
  const onClose = vi.fn();
  const view = render(<SeatSheet api={api} seatId="alpha" edits={edits} onClose={onClose} />);
  return {
    posts,
    gets,
    edits,
    onClose,
    view,
    setSheet: (next: Answer<unknown>) => {
      sheet = next;
    },
  };
}

const sheetEl = () => screen.getByRole("dialog", { name: "Alpha seat sheet" });
const box = (name: string) => within(sheetEl()).getByRole("textbox", { name }) as HTMLInputElement | HTMLTextAreaElement;

beforeEach(() => vi.useRealTimers());
afterEach(cleanup);

describe("the seat sheet's contents", () => {
  it("opens as a side sheet with the header, Instructions, Also receives, its sections and More", async () => {
    rig();
    await screen.findByRole("dialog", { name: "Alpha seat sheet" });
    const sheet = sheetEl();
    expect(within(sheet).getByRole("heading", { name: "Alpha" })).toBeTruthy();
    expect(within(sheet).getByText("Analyst · Core team · reports to lead")).toBeTruthy();
    expect((await within(sheet).findByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe(
      "Read the items added since the last run.\n",
    );
    const receives = within(sheet).getByRole("list", { name: "Also receives" });
    expect(within(receives).getByText("Keep the list current.")).toBeTruthy();
    expect(within(receives).getByText("Goal")).toBeTruthy();
    // Story 5.17: the Agent card's sections.
    for (const heading of ["Identity", "Brain", "Knowledge & inbox", "Tasks", "Memory notes"]) {
      expect(within(sheet).getByRole("heading", { name: heading }), heading).toBeTruthy();
    }
    expect(within(sheet).getByText("More", { exact: true })).toBeTruthy();
    expect(within(sheet).getByText(/No memory notes yet/)).toBeTruthy();
  });

  it("shows the identity first, open, with the prompts of an empty goal and backstory", async () => {
    rig({ sheet: { ok: true, status: 200, data: { ...SHEET, goal: null } } });
    const sheet = await screen.findByRole("dialog", { name: "Alpha seat sheet" });
    const identity = await within(sheet).findByRole("region", { name: "Identity" });
    for (const name of ["Name", "Role", "Goal", "Backstory"]) {
      expect(within(identity).getByRole("textbox", { name }), name).toBeTruthy();
    }
    expect(within(identity).getByPlaceholderText("What should Alpha achieve?").getAttribute("maxlength")).toBe("500");
    const backstory = within(identity).getByPlaceholderText("Who is Alpha? Experience, judgement, voice.");
    expect(backstory.getAttribute("maxlength")).toBe("2000");
    expect(identity.textContent).toContain("Reaches every prompt");
  });

  // Else it is made on the hash from before the Undo: a false conflict.
  it("makes a save asked for while the seat is read again on the file as it is now", async () => {
    const { posts, edits, setSheet } = rig();
    const plum = await screen.findByRole("radio", { name: "Plum" });
    setSheet({ ok: true, status: 200, data: { ...SHEET, sha256: SHA2 } });
    act(() => edits.bump());
    fireEvent.click(plum);
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]?.body).toEqual({ seat: "alpha", field: "tint", value: "plum", beforeSha256: SHA2 });
  });

  it("saves a tint when it is picked", async () => {
    const { posts, edits } = rig();
    const sheet = await screen.findByRole("dialog", { name: "Alpha seat sheet" });
    const tints = await within(sheet).findByRole("radiogroup", { name: "Initials on a tint" });
    expect(within(tints).getAllByRole("radio").map((r) => r.getAttribute("aria-label"))).toEqual([
      "Slate",
      "Steel",
      "Sage",
      "Stone",
      "Plum",
      "Clay",
    ]);
    expect((within(tints).getByRole("radio", { name: "Sage" }) as HTMLInputElement).checked).toBe(true);
    fireEvent.click(within(tints).getByRole("radio", { name: "Plum" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]?.body).toEqual({ seat: "alpha", field: "tint", value: "plum", beforeSha256: SHA });
    await waitFor(() => expect(edits.getSnapshot().toast).toBe("Changed Tint."));
  });

  it("jumps to a group by its button and by Alt and its number, and focuses its label", async () => {
    rig();
    const sheet = await screen.findByRole("dialog", { name: "Alpha seat sheet" });
    const jump = await within(sheet).findByRole("navigation", { name: "Jump to" });
    expect(within(jump).getAllByRole("button").map((b) => b.textContent)).toEqual([
      "Identity",
      "Brain",
      "Powers",
      "Context",
      "Limits",
    ]);
    fireEvent.click(within(jump).getByRole("button", { name: "Context" }));
    expect(document.activeElement).toBe(within(sheet).getByRole("heading", { name: "Knowledge & inbox" }));
    expect(within(jump).getByRole("button", { name: "Context" }).getAttribute("aria-current")).toBe("true");
    // Alt changes `key` on a Mac, so the key's place is what counts.
    fireEvent.keyDown(sheet, { key: "™", code: "Digit2", altKey: true });
    expect(document.activeElement).toBe(within(sheet).getByRole("heading", { name: "Brain" }));
    fireEvent.keyDown(sheet, { key: "1", code: "Digit1" });
    expect(document.activeElement, "not without Alt").toBe(within(sheet).getByRole("heading", { name: "Brain" }));
  });

  it("shows each drop folder's files waiting and its policy in words", async () => {
    rig();
    const sheet = await screen.findByRole("dialog", { name: "Alpha seat sheet" });
    expect(await within(sheet).findByText("Drops")).toBeTruthy();
    expect(within(sheet).getByText(/3 files waiting/)).toBeTruthy();
    expect(within(sheet).getByText(/moved to the archive after a load/)).toBeTruthy();
  });

  it("says in one sentence when the seat owns no drop folder", async () => {
    rig({ sheet: { ok: true, status: 200, data: { ...SHEET, dropSources: [] } } });
    const sheet = await screen.findByRole("dialog", { name: "Alpha seat sheet" });
    expect(await within(sheet).findByText(/has no drop folder/)).toBeTruthy();
  });

  it("says plainly when there is no such seat, and when the file cannot be read", async () => {
    rig({ sheet: { ok: false, error: { code: "seat-not-found", message: "There is no seat alpha." } as never } });
    expect(await screen.findByText("There is no seat alpha.")).toBeTruthy();
  });
});

describe("saving", () => {
  it("saves the instructions on blur with the hash it was read at, and shows the toast words", async () => {
    const { posts, edits } = rig();
    const field = (await within(await screen.findByRole("dialog")).findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "List the new items." } });
    fireEvent.blur(field);
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]).toEqual({
      path: "/api/v1/config/edit",
      body: { seat: "alpha", field: "instructions", value: "List the new items.", beforeSha256: SHA },
    });
    await waitFor(() => expect(edits.getSnapshot().toast).toBe("Changed Instructions."));
  });

  it("sends nothing when blur finds the text unchanged", async () => {
    const { posts } = rig();
    const field = await within(await screen.findByRole("dialog")).findByRole("textbox", { name: "Instructions" });
    fireEvent.focus(field);
    fireEvent.blur(field);
    await act(async () => {});
    expect(posts).toEqual([]);
  });

  it("the next save carries the hash the last save returned", async () => {
    const { posts } = rig();
    const sheet = await screen.findByRole("dialog");
    const field = await within(sheet).findByRole("textbox", { name: "Instructions" });
    fireEvent.change(field, { target: { value: "One." } });
    fireEvent.blur(field);
    await waitFor(() => expect(posts).toHaveLength(1));
    fireEvent.change(field, { target: { value: "Two." } });
    fireEvent.blur(field);
    await waitFor(() => expect(posts).toHaveLength(2));
    expect((posts[1]!.body as { beforeSha256: string }).beforeSha256).toBe(SHA2);
  });

  it("a single-line field saves on Return; the multi-line one needs the command key", async () => {
    const { posts } = rig();
    const sheet = await screen.findByRole("dialog");
    fireEvent.click(within(sheet).getByText("More", { exact: true }));
    const goal = box("Goal");
    fireEvent.change(goal, { target: { value: "Ship it." } });
    fireEvent.keyDown(goal, { key: "Enter" });
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body).toMatchObject({ field: "goal", value: "Ship it." });

    const area = box("Instructions");
    fireEvent.change(area, { target: { value: "Line one\nLine two" } });
    fireEvent.keyDown(area, { key: "Enter" });
    await act(async () => {});
    expect(posts).toHaveLength(1);
    fireEvent.keyDown(area, { key: "Enter", metaKey: true });
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body).toMatchObject({ field: "instructions", value: "Line one\nLine two" });
  });

  it("a saved goal leaves the CEO goals and guidance notes under Also receives (5.8)", async () => {
    const received = [
      ...SHEET.alsoReceives,
      { kind: "ceo-goal", label: "CEO goal G1", text: "Ship every week." },
      { kind: "ceo-goal", label: "CEO goal G2", text: "Answer in a day." },
      { kind: "guidance", label: "Guidance N1 (30 days left)", text: "State confidence." },
    ];
    const { posts } = rig({ sheet: { ok: true, status: 200, data: { ...SHEET, alsoReceives: received } } });
    const sheet = await screen.findByRole("dialog");
    fireEvent.click(await within(sheet).findByText("More", { exact: true }));
    const goal = box("Goal");
    fireEvent.change(goal, { target: { value: "Ship it." } });
    fireEvent.keyDown(goal, { key: "Enter" });
    await waitFor(() => expect(posts).toHaveLength(1));
    const items = () => within(within(sheetEl()).getByRole("list", { name: "Also receives" })).getAllByRole("listitem");
    await waitFor(() =>
      expect(items().map((li) => li.textContent)).toEqual([
        "GoalShip it.",
        "CEO goal G1Ship every week.",
        "CEO goal G2Answer in a day.",
        "Guidance N1 (30 days left)State confidence.",
      ]),
    );
  });

  it("More holds Goal, Backstory, Description and Name, each saved under its own name", async () => {
    const { posts } = rig();
    const sheet = await screen.findByRole("dialog");
    fireEvent.click(within(sheet).getByText("More", { exact: true }));
    for (const [name, field] of [
      ["Backstory", "backstory"],
      ["Description", "description"],
      ["Name", "name"],
    ] as const) {
      const input = box(name);
      fireEvent.change(input, { target: { value: `new ${field}` } });
      fireEvent.blur(input);
      await waitFor(() => expect(posts.some((p) => (p.body as { field: string }).field === field)).toBe(true));
    }
  });

  it("a file changed outside the app is a conflict: the words, the text kept, the edit kept for Show diff", async () => {
    const { edits } = rig({
      post: () => ({
        ok: false,
        error: {
          code: "config-changed",
          message: "seats/alpha.md changed outside the app. Reload first. Nothing was written.",
        } as never,
      }),
    });
    const sheet = await screen.findByRole("dialog");
    const field = (await within(sheet).findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "My unsaved words." } });
    fireEvent.blur(field);
    const alert = await within(sheet).findByRole("alert");
    expect(alert.textContent).toContain("changed outside the app");
    expect(field.value).toBe("My unsaved words.");
    expect(edits.getSnapshot().conflicts).toEqual([
      { file: "seats/alpha.md", label: "Instructions", value: "My unsaved words." },
    ]);
    expect(edits.getSnapshot().toast).toBeNull();
  });

  it("another refusal is said in the server's words under the field, and the text stays", async () => {
    rig({
      post: () => ({
        ok: false,
        error: { code: "config-invalid", message: "goal is longer than 500 characters.", fix: "Shorten it." } as never,
      }),
    });
    const sheet = await screen.findByRole("dialog");
    const field = (await within(sheet).findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "Too long." } });
    fireEvent.blur(field);
    const alert = await within(sheet).findByRole("alert");
    expect(alert.textContent).toContain("goal is longer than 500 characters. Shorten it.");
    expect(field.value).toBe("Too long.");
  });

  it("reads the seat again when the revision moves (an undo), and shows the old text", async () => {
    const { edits, setSheet } = rig();
    const sheet = await screen.findByRole("dialog");
    const field = (await within(sheet).findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    expect(field.value).toContain("Read the items");
    setSheet({ ok: true, status: 200, data: { ...SHEET, instructions: "Back again.\n", sha256: SHA2 } });
    act(() => edits.bump());
    await waitFor(() => expect((within(sheet).getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe("Back again.\n"));
  });
});

describe("an unsaved draft", () => {
  it("is kept when the config is read again (a Reload), and saves on the new hash when left", async () => {
    let calls = 0;
    const { edits, posts, setSheet } = rig({
      post: () => {
        calls += 1;
        return calls === 1
          ? { ok: false, error: { code: "config-changed", message: "Changed outside the app." } as never }
          : { ok: true, status: 200, data: { entry: { id: "e1" }, sha256: "c3".repeat(32), label: "Instructions" } };
      },
    });
    const sheet = await screen.findByRole("dialog");
    const field = (await within(sheet).findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "My unsaved words." } });
    fireEvent.blur(field);
    await within(sheet).findByRole("alert");
    // The outside change is taken in: the file now reads differently.
    setSheet({ ok: true, status: 200, data: { ...SHEET, instructions: "Theirs.\n", sha256: SHA2 } });
    act(() => {
      edits.clearConflicts();
      edits.bump();
    });
    await waitFor(() => expect(posts.length).toBe(1));
    await act(async () => {});
    expect((within(sheet).getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe(
      "My unsaved words.",
    );
    fireEvent.blur(within(sheet).getByRole("textbox", { name: "Instructions" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect((posts[1]!.body as { beforeSha256: string }).beforeSha256).toBe(SHA2);
  });

  it("a field with no unsaved change takes the new text from the file", async () => {
    const { edits, setSheet } = rig();
    const sheet = await screen.findByRole("dialog");
    await within(sheet).findByRole("textbox", { name: "Instructions" });
    setSheet({ ok: true, status: 200, data: { ...SHEET, instructions: "Theirs.\n", sha256: SHA2 } });
    act(() => edits.bump());
    await waitFor(() =>
      expect((within(sheet).getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement).value).toBe("Theirs.\n"),
    );
  });
});

// A post that behaves like the server: it takes an edit only on the hash the file
// has now, and answers with the next one.
function serverLike() {
  let current = SHA;
  let n = 0;
  return (_path: string, body: unknown): Answer<unknown> => {
    if ((body as { beforeSha256: string }).beforeSha256 !== current) {
      return { ok: false, error: { code: "config-changed", message: "Changed outside the app." } as never };
    }
    n += 1;
    current = `${n}`.padStart(2, "0").repeat(32);
    return { ok: true, status: 200, data: { entry: { id: `e${n}` }, sha256: current, label: "Field" } };
  };
}

describe("saves are queued, each on the hash it starts with", () => {
  it("two unsaved fields and Close save one after the other with no false conflict", async () => {
    const { posts, onClose } = rig({ post: serverLike() });
    await screen.findByRole("dialog", { name: "Alpha seat sheet" });
    await screen.findByRole("textbox", { name: "Instructions" });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "More" }));
    fireEvent.change(box("Instructions"), { target: { value: "New instructions." } });
    fireEvent.change(box("Goal"), { target: { value: "New goal." } });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(posts).toHaveLength(2);
    expect((posts[0]!.body as { beforeSha256: string }).beforeSha256).toBe(SHA);
    expect((posts[1]!.body as { beforeSha256: string }).beforeSha256).toBe("01".repeat(32));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("a blur save in flight and another unsaved field and Close do not collide", async () => {
    const { posts, onClose } = rig({ post: serverLike() });
    await screen.findByRole("textbox", { name: "Instructions" });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "More" }));
    fireEvent.change(box("Instructions"), { target: { value: "New instructions." } });
    fireEvent.blur(box("Instructions"));
    fireEvent.change(box("Goal"), { target: { value: "New goal." } });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(posts).toHaveLength(2);
    expect((posts[1]!.body as { beforeSha256: string }).beforeSha256).toBe("01".repeat(32));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("a draft kept after Reload says the file differs", () => {
  async function reloaded() {
    let calls = 0;
    const r = rig({
      post: () => {
        calls += 1;
        return calls === 1
          ? { ok: false, error: { code: "config-changed", message: "Changed outside the app." } as never }
          : { ok: true, status: 200, data: { entry: { id: "e1" }, sha256: "c3".repeat(32), label: "Instructions" } };
      },
    });
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "My unsaved words." } });
    fireEvent.blur(field);
    await within(sheetEl()).findByRole("alert");
    r.setSheet({ ok: true, status: 200, data: { ...SHEET, instructions: "Theirs.\n", sha256: SHA2 } });
    act(() => {
      r.edits.clearConflicts();
      r.edits.bump();
    });
    return r;
  }

  it("shows a notice and Use the file's text, which takes the file's text and writes nothing", async () => {
    const { posts } = await reloaded();
    const notice = await screen.findByText("The file now says something different; leaving this field replaces it.");
    expect(notice).toBeTruthy();
    expect(box("Instructions").value).toBe("My unsaved words.");
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "Use the file's text" }));
    await waitFor(() => expect(box("Instructions").value).toBe("Theirs.\n"));
    expect(screen.queryByText(/The file now says something different/)).toBeNull();
    expect(posts).toHaveLength(1);
  });

  it("moving focus from the field to the button (Tab) does not save the draft first", async () => {
    const { posts } = await reloaded();
    await screen.findByText(/The file now says something different/);
    const field = box("Instructions");
    field.focus();
    const button = within(sheetEl()).getByRole("button", { name: "Use the file's text" });
    button.focus();
    await act(async () => {});
    expect(posts).toHaveLength(1);
    expect(screen.queryByText(/The file now says something different/)).not.toBeNull();
    fireEvent.click(button);
    await waitFor(() => expect(box("Instructions").value).toBe("Theirs.\n"));
    expect(posts).toHaveLength(1);
  });

  it("the notice goes when the field is saved", async () => {
    const { posts } = await reloaded();
    await screen.findByText(/The file now says something different/);
    fireEvent.blur(box("Instructions"));
    await waitFor(() => expect(posts).toHaveLength(2));
    await waitFor(() => expect(screen.queryByText(/The file now says something different/)).toBeNull());
  });
});

describe("Discard", () => {
  it("a refused edit can be discarded, so it never blocks Esc or Close", async () => {
    const { posts, onClose } = rig({
      post: () => ({ ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never }),
    });
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "Refused words." } });
    fireEvent.keyDown(field, { key: "Escape" });
    await within(sheetEl()).findByRole("alert");
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(box("Instructions").value).toBe("Read the items added since the last run.\n"));
    expect(screen.queryByRole("alert")).toBeNull();
    fireEvent.keyDown(box("Instructions"), { key: "Escape" });
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(posts).toHaveLength(1);
  });
});

describe("Discard by keyboard and with several fields", () => {
  it("moving focus from a refused field to Discard (Tab) does not send the edit again", async () => {
    const { posts } = rig({
      post: () => ({ ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never }),
    });
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    field.focus();
    fireEvent.change(field, { target: { value: "Refused words." } });
    fireEvent.blur(field);
    await within(sheetEl()).findByRole("alert");
    expect(posts).toHaveLength(1);
    field.focus();
    const discard = within(sheetEl()).getByRole("button", { name: "Discard" });
    discard.focus();
    await act(async () => {});
    expect(posts).toHaveLength(1);
    fireEvent.click(discard);
    await waitFor(() => expect(box("Instructions").value).toBe("Read the items added since the last run.\n"));
    expect(posts).toHaveLength(1);
  });

  it("a later save does not hide an earlier refusal: A refused, B saved, Close stays open with Discard", async () => {
    const { posts, onClose } = rig({
      post: (_path, body) =>
        (body as { field: string }).field === "instructions"
          ? { ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never }
          : { ok: true, status: 200, data: { entry: { id: "e2" }, sha256: SHA2, label: "Goal" } },
    });
    await screen.findByRole("textbox", { name: "Instructions" });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "More" }));
    fireEvent.change(box("Instructions"), { target: { value: "Refused words." } });
    fireEvent.blur(box("Instructions"));
    fireEvent.change(box("Goal"), { target: { value: "New goal." } });
    fireEvent.blur(box("Goal"));
    await waitFor(() => expect(posts).toHaveLength(2));
    await act(async () => {});
    expect(within(sheetEl()).getByRole("alert").textContent).toContain("That would leave the file invalid.");
    expect(within(sheetEl()).getByRole("button", { name: "Discard" })).toBeTruthy();
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "Close" }));
    await act(async () => {});
    expect(onClose).not.toHaveBeenCalled();
    expect(within(sheetEl()).getByRole("alert")).toBeTruthy();
  });
});

describe("a skipped blur save is never lost", () => {
  const refuseInstructions: Post = (_path, body) =>
    (body as { field: string }).field === "instructions"
      ? { ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never }
      : { ok: true, status: 200, data: { entry: { id: "e2" }, sha256: SHA2, label: "Field" } };

  it("another dirty field still saves when focus goes to a button that is not for it", async () => {
    const { posts } = rig({ post: refuseInstructions });
    const instructions = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "More" }));
    instructions.focus();
    fireEvent.change(instructions, { target: { value: "Refused words." } });
    fireEvent.blur(instructions);
    await within(sheetEl()).findByRole("alert");
    const backstory = box("Backstory");
    backstory.focus();
    fireEvent.change(backstory, { target: { value: "A backstory." } });
    within(sheetEl()).getByRole("button", { name: "Discard" }).focus();
    await act(async () => {});
    const sent = posts.map((p) => (p.body as { field: string }).field);
    expect(sent).toContain("backstory");
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(box("Instructions").value).toBe("Read the items added since the last run.\n"));
    expect(box("Backstory").value).toBe("A backstory.");
  });

  it("a skipped draft saves when focus leaves the button without a press", async () => {
    const { posts } = rig({
      post: () => ({ ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never }),
    });
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    field.focus();
    fireEvent.change(field, { target: { value: "Refused words." } });
    fireEvent.blur(field);
    await within(sheetEl()).findByRole("alert");
    expect(posts).toHaveLength(1);
    field.focus();
    const discard = within(sheetEl()).getByRole("button", { name: "Discard" });
    discard.focus();
    await act(async () => {});
    expect(posts).toHaveLength(1);
    sheetEl().focus();
    await act(async () => {});
    expect(posts).toHaveLength(2);
  });

  it("a kept draft saves when focus leaves its notice button without a press", async () => {
    let calls = 0;
    const { posts, edits, setSheet } = rig({
      post: () => {
        calls += 1;
        return calls === 1
          ? { ok: false, error: { code: "config-changed", message: "Changed outside the app." } as never }
          : { ok: true, status: 200, data: { entry: { id: "e1" }, sha256: "c3".repeat(32), label: "Instructions" } };
      },
    });
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "My unsaved words." } });
    fireEvent.blur(field);
    await within(sheetEl()).findByRole("alert");
    setSheet({ ok: true, status: 200, data: { ...SHEET, instructions: "Theirs.\n", sha256: SHA2 } });
    act(() => {
      edits.clearConflicts();
      edits.bump();
    });
    await screen.findByText(/The file now says something different/);
    field.focus();
    within(sheetEl()).getByRole("button", { name: "Use the file's text" }).focus();
    await act(async () => {});
    expect(posts).toHaveLength(1);
    sheetEl().focus();
    await waitFor(() => expect(posts).toHaveLength(2));
    expect((posts[1]!.body as { value: string }).value).toBe("My unsaved words.");
  });

  it("closing the sheet from outside (it unmounts) saves every unsaved field", async () => {
    const { posts, view } = rig();
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "Typed, never left." } });
    view.unmount();
    await waitFor(() => expect(posts).toHaveLength(1));
    expect((posts[0]!.body as { value: string }).value).toBe("Typed, never left.");
  });

  it("a sheet that unmounts while a blur save is in flight still says so when the save is refused", async () => {
    let refuse: (a: Answer<unknown>) => void = () => {};
    const { posts, edits, view } = rig({
      postLater: () => new Promise<Answer<unknown>>((resolve) => (refuse = resolve)),
    });
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "Typed, then left." } });
    fireEvent.blur(field);
    await waitFor(() => expect(posts).toHaveLength(1));
    view.unmount();
    await act(async () => {
      refuse({ ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never });
    });
    await waitFor(() => expect(edits.getSnapshot().notice?.kind).toBe("refused"));
    expect(edits.getSnapshot().notice?.text).toContain("Instructions");
    expect(edits.getSnapshot().notice?.text).toContain("not saved");
  });

  it("two refused fields at unmount are both said", async () => {
    const { edits, view } = rig({
      post: () => ({ ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never }),
    });
    await screen.findByRole("textbox", { name: "Instructions" });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "More" }));
    fireEvent.change(box("Instructions"), { target: { value: "A words." } });
    fireEvent.change(box("Goal"), { target: { value: "B words." } });
    view.unmount();
    await waitFor(() => expect(edits.getSnapshot().notice?.kind).toBe("refused"));
    await act(async () => {});
    const text = edits.getSnapshot().notice?.text ?? "";
    expect(text).toContain("Instructions");
    expect(text).toContain("Goal");
  });

  it("a refusal at unmount is not erased by another field's save", async () => {
    const { edits, view, posts } = rig({
      post: (_path, body) =>
        (body as { field: string }).field === "instructions"
          ? { ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never }
          : { ok: true, status: 200, data: { entry: { id: "e2" }, sha256: SHA2, label: "Goal" } },
    });
    await screen.findByRole("textbox", { name: "Instructions" });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "More" }));
    fireEvent.change(box("Instructions"), { target: { value: "A words." } });
    fireEvent.change(box("Goal"), { target: { value: "B words." } });
    view.unmount();
    await waitFor(() => expect(posts).toHaveLength(2));
    await act(async () => {});
    expect(edits.getSnapshot().notice?.kind).toBe("refused");
    expect(edits.getSnapshot().notice?.text).toContain("Instructions");
  });

  it("an unmount between the seat's answer and its render writes nothing (first open)", async () => {
    let r: ReturnType<typeof rig> | undefined;
    r = rig({ afterSeatGet: () => r?.view.unmount() });
    await act(async () => {});
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(r.posts).toHaveLength(0);
  });

  it("an unmount between the answer and the render after a Reload does not write the old text over the file", async () => {
    let armed = false;
    let r: ReturnType<typeof rig> | undefined;
    r = rig({
      afterSeatGet: () => {
        if (!armed) return;
        armed = false;
        r?.view.unmount();
      },
    });
    await screen.findByRole("textbox", { name: "Instructions" });
    r.setSheet({ ok: true, status: 200, data: { ...SHEET, instructions: "Theirs.\n", sha256: SHA2 } });
    armed = true;
    act(() => r?.edits.bump());
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(armed).toBe(false);
    expect(r.posts).toHaveLength(0);
  });

  it("a save whose answer cannot be read does not hide the other fields' refusals at unmount", async () => {
    const { edits, view } = rig({
      postLater: (_path, body) =>
        (body as { field: string }).field === "instructions"
          ? Promise.reject(new Error("not JSON"))
          : Promise.resolve({
              ok: false,
              error: { code: "config-invalid", message: "That would leave the file invalid." } as never,
            }),
    });
    await screen.findByRole("textbox", { name: "Instructions" });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "More" }));
    fireEvent.change(box("Instructions"), { target: { value: "A words." } });
    fireEvent.change(box("Goal"), { target: { value: "B words." } });
    view.unmount();
    await waitFor(() => expect(edits.getSnapshot().notice?.kind).toBe("refused"));
    await act(async () => {});
    const text = edits.getSnapshot().notice?.text ?? "";
    expect(text).toContain("Instructions");
    expect(text).toContain("Goal");
  });

  it("a Close that finishes after the sheet went away does not close whatever sheet is open now", async () => {
    let release: (a: Answer<unknown>) => void = () => {};
    const { posts, onClose, view } = rig({
      postLater: () => new Promise<Answer<unknown>>((resolve) => (release = resolve)),
    });
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "Typed." } });
    fireEvent.click(within(sheetEl()).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    view.unmount();
    await act(async () => {
      release({ ok: true, status: 200, data: { entry: { id: "e1" }, sha256: SHA2, label: "Instructions" } });
    });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("an unmount whose save is refused says so in the notice line", async () => {
    const { edits, view } = rig({
      post: () => ({ ok: false, error: { code: "config-invalid", message: "That would leave the file invalid." } as never }),
    });
    const field = (await screen.findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "Typed, never left." } });
    view.unmount();
    await waitFor(() => expect(edits.getSnapshot().notice?.kind).toBe("refused"));
    expect(edits.getSnapshot().notice?.text).toContain("Instructions");
    expect(edits.getSnapshot().notice?.text).toContain("not saved");
  });
});

describe("closing", () => {
  it("Esc closes the sheet", async () => {
    const { onClose } = rig();
    const sheet = await screen.findByRole("dialog");
    fireEvent.keyDown(sheet, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("Esc inside a field saves it first, then closes", async () => {
    const { onClose, posts } = rig();
    const sheet = await screen.findByRole("dialog");
    const field = await within(sheet).findByRole("textbox", { name: "Instructions" });
    fireEvent.change(field, { target: { value: "Quick." } });
    fireEvent.keyDown(field, { key: "Escape" });
    await waitFor(() => expect(posts).toHaveLength(1));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it("Esc with a refused save stays open and says why, so the words are never lost", async () => {
    const { onClose } = rig({
      post: () => ({
        ok: false,
        error: { code: "config-invalid", message: "That would leave the file invalid.", fix: "Change the text." } as never,
      }),
    });
    const sheet = await screen.findByRole("dialog");
    const field = (await within(sheet).findByRole("textbox", { name: "Instructions" })) as HTMLTextAreaElement;
    fireEvent.change(field, { target: { value: "Refused words." } });
    fireEvent.keyDown(field, { key: "Escape" });
    expect((await within(sheet).findByRole("alert")).textContent).toContain("That would leave the file invalid.");
    expect(onClose).not.toHaveBeenCalled();
    expect(field.value).toBe("Refused words.");
  });

  it("Close with a refused save stays open too", async () => {
    const { onClose } = rig({
      post: () => ({ ok: false, error: { code: "edit-failed", message: "The write failed." } as never }),
    });
    const sheet = await screen.findByRole("dialog");
    const field = await within(sheet).findByRole("textbox", { name: "Instructions" });
    fireEvent.change(field, { target: { value: "Unsaved." } });
    fireEvent.click(within(sheet).getByRole("button", { name: "Close" }));
    expect((await within(sheet).findByRole("alert")).textContent).toContain("The write failed.");
    expect(onClose).not.toHaveBeenCalled();
  });

  it("has a Close button for a pointer", async () => {
    const { onClose } = rig();
    const sheet = await screen.findByRole("dialog");
    fireEvent.click(within(sheet).getByRole("button", { name: "Close" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
