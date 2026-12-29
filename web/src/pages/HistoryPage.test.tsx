// @vitest-environment happy-dom
// Story 5.3 (key-models-doctor-history.html History; EXPERIENCE History
// entry): Settings › History lists every config change newest first with who
// made it, when, the file and its diff; Undo on a file's latest entry and
// Restore on an older one (which writes a new entry). Written first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import type { AppStartDto } from "../api/generated/AppStartDto";
import type { HistoryDto } from "../api/generated/HistoryDto";
import type { HistoryEntryDto } from "../api/generated/HistoryEntryDto";
import { EditsStore } from "../sheet/edits";
import { HistoryPage } from "./HistoryPage";

const entry = (over: Partial<HistoryEntryDto>): HistoryEntryDto => ({
  id: "e1",
  seq: 1,
  at: "2026-12-24T10:15:00.000Z",
  who: "You",
  file: "seats/alpha.md",
  kind: "edit",
  refEntry: null,
  diff: { text: "-goal: A\n+goal: B", label: "config:history:diff", untrusted: true },
  canUndo: false,
  canRestore: false,
  ...over,
});

const NEWEST = entry({ id: "e3", seq: 3, canUndo: true });
const OLDER = entry({ id: "e2", seq: 2, at: "2026-12-24T09:00:00.000Z", who: "You", canRestore: true });
const OUTSIDE = entry({ id: "e1", seq: 1, who: "System (reload)", kind: "outside_edit", file: "company.yaml", canRestore: false });

function rig(entries: HistoryEntryDto[], post: (path: string, body: unknown) => Answer<unknown> = () => ({ ok: true, status: 200, data: { entry: { id: "n" }, label: "Goal" } }), starts: AppStartDto[] = []) {
  const posts: Array<{ path: string; body: unknown }> = [];
  let list = entries;
  const api: Api = {
    get: async <T,>(path: string) => {
      if (path === "/api/v1/config/history") return { ok: true, status: 200, data: { entries: list, starts } satisfies HistoryDto } as Answer<T>;
      return { ok: false, error: { code: "x", message: "x" } as never };
    },
    post: async <T,>(path: string, body: unknown) => {
      posts.push({ path, body });
      return post(path, body) as Answer<T>;
    },
  };
  const edits = new EditsStore(api);
  render(<HistoryPage api={api} edits={edits} />);
  return { posts, edits, setList: (next: HistoryEntryDto[]) => (list = next) };
}

afterEach(cleanup);

describe("Settings › History", () => {
  it("lists the entries newest first, each with who, the file and what kind of change", async () => {
    rig([NEWEST, OLDER, OUTSIDE]);
    const list = await screen.findByRole("list", { name: "History" });
    const items = within(list).getAllByRole("listitem");
    expect(items).toHaveLength(3);
    expect(items[0]!.textContent).toContain("You");
    expect(items[0]!.textContent).toContain("seats/alpha.md");
    expect(items[0]!.textContent).toContain("Edited");
    expect(items[2]!.textContent).toContain("System (reload)");
    expect(items[2]!.textContent).toContain("Changed outside the app");
    expect(items[0]!.querySelector("time")?.getAttribute("datetime")).toBe("2026-12-24T10:15:00.000Z");
  });

  it("shows a run started from the app among them, by time, with nothing to undo", async () => {
    rig([NEWEST, OLDER], undefined, [
      { runId: "r1", workflow: "weekly", at: "2026-12-24T09:30:00.000Z", who: "You" },
    ]);
    const items = within(await screen.findByRole("list", { name: "History" })).getAllByRole("listitem");
    expect(items).toHaveLength(3);
    expect(items[1]!.textContent).toContain("Run started from the app");
    expect(items[1]!.textContent).toContain("weekly");
    expect(items[1]!.textContent).toContain("You");
    expect(within(items[1]!).queryByRole("button")).toBeNull();
  });

  it("names each kind in words", async () => {
    rig([
      entry({ id: "a", kind: "undo" }),
      entry({ id: "b", kind: "restore" }),
      entry({ id: "c", kind: "create" }),
      entry({ id: "d", kind: "migration" }),
      entry({ id: "e", kind: "removal" }),
    ]);
    const items = within(await screen.findByRole("list", { name: "History" })).getAllByRole("listitem");
    expect(items.map((i) => /Undid|Restored|Created|Migrated|Removed/.exec(i.textContent ?? "")?.[0])).toEqual([
      "Undid",
      "Restored",
      "Created",
      "Migrated",
      "Removed",
    ]);
  });

  it("offers Undo on a file's latest entry and Restore on an older one, and neither where neither works", async () => {
    rig([NEWEST, OLDER, OUTSIDE]);
    const items = within(await screen.findByRole("list", { name: "History" })).getAllByRole("listitem");
    expect(within(items[0]!).getByRole("button", { name: "Undo" })).toBeTruthy();
    expect(within(items[0]!).queryByRole("button", { name: "Restore" })).toBeNull();
    expect(within(items[1]!).getByRole("button", { name: "Restore" })).toBeTruthy();
    expect(within(items[1]!).queryByRole("button", { name: "Undo" })).toBeNull();
    expect(within(items[2]!).queryAllByRole("button", { name: /Undo|Restore/ })).toHaveLength(0);
  });

  it("shows the diff as untrusted text, behind a disclosure", async () => {
    rig([NEWEST]);
    const item = (await within(await screen.findByRole("list", { name: "History" })).findAllByRole("listitem"))[0]!;
    const details = item.querySelector("details")!;
    expect(details.querySelector("summary")?.textContent).toBe("Show diff");
    const well = details.querySelector(".untrusted-well");
    expect(well?.textContent).toContain("+goal: B");
  });

  it("Undo asks for that entry, reads History again and moves the revision", async () => {
    const { posts, edits, setList } = rig([NEWEST, OLDER]);
    const list = await screen.findByRole("list", { name: "History" });
    setList([entry({ id: "e4", seq: 4, kind: "undo", canUndo: true }), NEWEST, OLDER]);
    fireEvent.click(within(list).getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(posts).toEqual([{ path: "/api/v1/config/undo", body: { entryId: "e3" } }]));
    await waitFor(() => expect(within(screen.getByRole("list", { name: "History" })).getAllByRole("listitem")).toHaveLength(3));
    expect(edits.getSnapshot().revision).toBe(1);
  });

  it("Restore asks for that entry", async () => {
    const { posts } = rig([NEWEST, OLDER]);
    const list = await screen.findByRole("list", { name: "History" });
    fireEvent.click(within(list).getByRole("button", { name: "Restore" }));
    await waitFor(() => expect(posts).toEqual([{ path: "/api/v1/config/restore", body: { entryId: "e2" } }]));
  });

  it("says a refusal in the server's words and changes nothing on screen", async () => {
    rig([NEWEST], () => ({
      ok: false,
      error: { code: "config-changed", message: "seats/alpha.md changed since this entry, so undoing it would lose the later change." } as never,
    }));
    const list = await screen.findByRole("list", { name: "History" });
    await act(async () => {
      fireEvent.click(within(list).getByRole("button", { name: "Undo" }));
    });
    expect((await screen.findByRole("alert")).textContent).toContain("would lose the later change");
    expect(within(screen.getByRole("list", { name: "History" })).getAllByRole("listitem")).toHaveLength(1);
  });

  it("says one sentence when there is nothing yet", async () => {
    rig([]);
    expect(await screen.findByText("No config changes yet. An edit you make in a seat's sheet shows up here.")).toBeTruthy();
    expect(screen.queryByRole("list", { name: "History" })).toBeNull();
  });

  it("says when History cannot be read", async () => {
    const api: Api = {
      get: async () => ({ ok: false, error: { code: "no-config-editor", message: "This server has no config editor." } as never }),
      post: async () => ({ ok: false, error: { code: "x", message: "x" } as never }),
    };
    render(<HistoryPage api={api} edits={new EditsStore(api)} />);
    expect((await screen.findByRole("alert")).textContent).toContain("This server has no config editor.");
  });
});
