// @vitest-environment happy-dom
// Story 5.3 (EXPERIENCE.md Undo toast, Saving; key-states-keyboard.html): the
// edit session the sheet, the toast, the banner and History share. Written
// first.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import { EditsStore, fieldLabel, inTextField, shortcutOf, TOAST_MS } from "./edits";

interface Call {
  path: string;
  body: unknown;
}

const NONE: Answer<never> = { ok: false, error: { code: "x", message: "none" } as never };

function fakeApi(answers: Record<string, Answer<unknown>>): { api: Api; calls: Call[] } {
  const calls: Call[] = [];
  const api: Api = {
    get: async <T,>(path: string) => (answers[path] ?? NONE) as Answer<T>,
    post: async <T,>(path: string, body: unknown) => {
      calls.push({ path, body });
      return (answers[path] ?? NONE) as Answer<T>;
    },
  };
  return { api, calls };
}

const UNDONE: Answer<unknown> = { ok: true, status: 200, data: { entry: { id: "e2", kind: "undo" }, label: "Instructions" } };

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("words and keys", () => {
  it("names each editable field as the sheet does", () => {
    expect(fieldLabel("instructions")).toBe("Instructions");
    expect(fieldLabel("goal")).toBe("Goal");
    expect(fieldLabel("backstory")).toBe("Backstory");
    expect(fieldLabel("description")).toBe("Description");
    expect(fieldLabel("name")).toBe("Name");
  });

  it("reads Cmd+Z as undo and Shift+Cmd+Z as redo, and Ctrl for the same off a Mac", () => {
    const key = (init: KeyboardEventInit) => shortcutOf(new KeyboardEvent("keydown", { key: "z", ...init }));
    expect(key({ metaKey: true })).toBe("undo");
    expect(key({ metaKey: true, shiftKey: true, key: "Z" })).toBe("redo");
    expect(key({ ctrlKey: true })).toBe("undo");
    expect(key({ ctrlKey: true, shiftKey: true, key: "Z" })).toBe("redo");
    expect(key({})).toBeNull();
    expect(key({ metaKey: true, altKey: true })).toBeNull();
    expect(shortcutOf(new KeyboardEvent("keydown", { key: "y", metaKey: true }))).toBeNull();
  });

  it("leaves a text field its own undo", () => {
    const input = document.createElement("input");
    const area = document.createElement("textarea");
    const edit = document.createElement("div");
    edit.setAttribute("contenteditable", "true");
    const button = document.createElement("button");
    for (const el of [input, area, edit]) expect(inTextField(el)).toBe(true);
    expect(inTextField(button)).toBe(false);
    expect(inTextField(null)).toBe(false);
    expect(inTextField(document.body)).toBe(false);
  });
});

describe("the edit session", () => {
  it("shows 'Changed <thing>.' for 6 seconds, then takes it away", () => {
    const { api } = fakeApi({});
    const store = new EditsStore(api);
    store.saved("Instructions");
    expect(store.getSnapshot().toast).toBe("Changed Instructions.");
    vi.advanceTimersByTime(TOAST_MS - 1);
    expect(store.getSnapshot().toast).toBe("Changed Instructions.");
    vi.advanceTimersByTime(1);
    expect(store.getSnapshot().toast).toBeNull();
    expect(TOAST_MS).toBe(6000);
  });

  it("a second save replaces the toast and restarts its six seconds", () => {
    const { api } = fakeApi({});
    const store = new EditsStore(api);
    store.saved("Goal");
    vi.advanceTimersByTime(4000);
    store.saved("Backstory");
    vi.advanceTimersByTime(4000);
    expect(store.getSnapshot().toast).toBe("Changed Backstory.");
    vi.advanceTimersByTime(2000);
    expect(store.getSnapshot().toast).toBeNull();
  });

  it("tells a subscriber each change, and stops when it unsubscribes", () => {
    const { api } = fakeApi({});
    const store = new EditsStore(api);
    const seen = vi.fn();
    const off = store.subscribe(seen);
    store.saved("Goal");
    expect(seen).toHaveBeenCalledTimes(1);
    off();
    store.saved("Goal");
    expect(seen).toHaveBeenCalledTimes(1);
  });

  it("undo posts to the undo command, says what it undid and moves the revision", async () => {
    const { api, calls } = fakeApi({ "/api/v1/config/undo": UNDONE });
    const store = new EditsStore(api);
    store.saved("Instructions");
    const before = store.getSnapshot().revision;
    await store.undo();
    expect(calls).toEqual([{ path: "/api/v1/config/undo", body: {} }]);
    const after = store.getSnapshot();
    expect(after.toast).toBeNull();
    expect(after.notice).toEqual({ kind: "ok", text: "Undid Instructions. Shift+Cmd+Z puts it back." });
    expect(after.revision).toBe(before + 1);
    vi.advanceTimersByTime(TOAST_MS);
    expect(store.getSnapshot().notice).toBeNull();
  });

  it("redo posts to the redo command", async () => {
    const { api, calls } = fakeApi({ "/api/v1/config/redo": UNDONE });
    const store = new EditsStore(api);
    await store.redo();
    expect(calls).toEqual([{ path: "/api/v1/config/redo", body: {} }]);
    expect(store.getSnapshot().notice).toEqual({ kind: "ok", text: "Put back Instructions." });
  });

  it("a refused undo says why in the server's words and changes no revision", async () => {
    const { api } = fakeApi({
      "/api/v1/config/undo": {
        ok: false,
        error: { code: "nothing-to-undo", message: "There is no edit of yours to undo.", fix: "Make a change first." } as never,
      },
    });
    const store = new EditsStore(api);
    await store.undo();
    const snap = store.getSnapshot();
    expect(snap.notice).toEqual({ kind: "refused", text: "There is no edit of yours to undo. Make a change first." });
    expect(snap.revision).toBe(0);
  });

  it("keeps an unsaved edit as a conflict, one per file and field, until it is cleared", () => {
    const { api } = fakeApi({});
    const store = new EditsStore(api);
    store.keepConflict({ file: "seats/a.md", label: "Instructions", value: "mine" });
    store.keepConflict({ file: "seats/a.md", label: "Instructions", value: "mine, later" });
    store.keepConflict({ file: "seats/a.md", label: "Goal", value: "g" });
    expect(store.getSnapshot().conflicts).toEqual([
      { file: "seats/a.md", label: "Instructions", value: "mine, later" },
      { file: "seats/a.md", label: "Goal", value: "g" },
    ]);
    store.clearConflicts();
    expect(store.getSnapshot().conflicts).toEqual([]);
  });

  it("bump moves the revision so open screens read again", () => {
    const { api } = fakeApi({});
    const store = new EditsStore(api);
    store.bump();
    store.bump();
    expect(store.getSnapshot().revision).toBe(2);
  });
});
