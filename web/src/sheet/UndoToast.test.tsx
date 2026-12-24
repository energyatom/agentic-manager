// @vitest-environment happy-dom
// Story 5.3 (EXPERIENCE.md Undo toast): "Changed <thing>. Undo" for 6 s; the
// words of an undo, a redo or a refusal after it. Written first.
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import { EditsStore, TOAST_MS } from "./edits";
import { UndoToast } from "./UndoToast";

function rig(undo: Answer<unknown> = { ok: true, status: 200, data: { entry: { id: "u" }, label: "Goal" } }) {
  const posts: string[] = [];
  const api: Api = {
    get: async () => ({ ok: false, error: { code: "x", message: "x" } as never }),
    post: async <T,>(path: string) => {
      posts.push(path);
      return undo as Answer<T>;
    },
  };
  const edits = new EditsStore(api);
  render(<UndoToast edits={edits} />);
  return { edits, posts };
}

beforeEach(() => vi.useFakeTimers({ shouldAdvanceTime: true }));
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("the Undo toast", () => {
  it("shows nothing until something is saved", () => {
    rig();
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("says what changed with an Undo button, politely, and goes after six seconds", () => {
    const { edits } = rig();
    act(() => edits.saved("Instructions"));
    const toast = screen.getByRole("status");
    expect(toast.textContent).toContain("Changed Instructions.");
    expect(toast.getAttribute("aria-live")).toBe("polite");
    expect(screen.getByRole("button", { name: "Undo" })).toBeTruthy();
    act(() => {
      vi.advanceTimersByTime(TOAST_MS);
    });
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  });

  it("Undo asks the server to undo the last edit and then says it did", async () => {
    const { edits, posts } = rig();
    act(() => edits.saved("Goal"));
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(posts).toEqual(["/api/v1/config/undo"]));
    expect((await screen.findByRole("status")).textContent).toContain("Undid Goal.");
  });

  it("a refused undo is an alert in the server's words", async () => {
    const { edits } = rig({
      ok: false,
      error: { code: "config-changed", message: "seats/a.md changed since this entry. Nothing was written." } as never,
    });
    act(() => edits.saved("Goal"));
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("changed since this entry");
  });
});
