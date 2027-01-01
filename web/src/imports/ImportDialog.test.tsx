// @vitest-environment happy-dom
// Story 5.11 (EXPERIENCE "Template or department import"; AD-13, AD-15): the
// import dialog: a zip is chosen, its plan is read in full, and it is applied
// only by a person's own click and the shared confirmation. Written first.
import { act, cleanup, createEvent, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState, useSyncExternalStore } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import { EventBus } from "../api/events";
import { TokenWaiter } from "../confirm/confirm";
import { WideningDialog } from "../confirm/WideningDialog";
import { seat } from "../org/testOrg";
import { OrgRoute } from "../pages/OrgRoute";
import { EditsStore } from "../sheet/edits";
import { ImportDialog } from "./ImportDialog";

afterEach(cleanup);

const SHOWN = "a".repeat(64);
const AGAIN = "b".repeat(64);
const TOKEN = "c".repeat(64);
const u = (text: string) => ({ text, label: "import:i1", untrusted: true });
const TURNS_ON = "Switches web search on for seat helper.";

const REVIEW = {
  id: "i1",
  source: u("desk.zip"),
  shown: SHOWN,
  summary: "adds 2 tools and 1 schedule",
  files: [
    { path: u("seats/helper.md"), change: "new", diff: null },
    { path: u("tools.yaml"), change: "changed", diff: u("-old: 1\n+new: 2") },
    { path: u("goals.yaml"), change: "unchanged", diff: null },
  ],
  sections: [
    { key: "tools", heading: "Tools", lines: [u("seat helper: notes/list_notes")] },
    { key: "schedules", heading: "Schedules (they arrive paused)", lines: [u("yearly: 0 8 1 1 *")] },
    { key: "capabilities", heading: "Turns on", lines: [u(TURNS_ON)] },
  ],
  instructions: [
    { file: u("seats/helper.md"), what: "instructions", text: u("List the notes <b>of this week</b>.\nSecond line.") },
    { file: u("skills/tidy/SKILL.md"), what: "skill", text: u("Hidden \\u{202E} here.") },
  ],
  errors: [],
};
const APPLIED = { id: "i1", historyIds: ["h1"], seedFiles: [], pausedSchedules: ["yearly:0"] };

const ok = (data: unknown, status = 200): Answer<unknown> => ({ ok: true, status, data });
const no = (code: string, message: string, fix: string | null = null): Answer<unknown> => ({
  ok: false,
  error: { code, message, fix } as never,
});
const issued = (sentences: string[] = [TURNS_ON]) =>
  ok({ requestId: "r1", expiresAt: "", words: "The server's own words.", preview: { widenings: sentences.map(u) } }, 202);

type Call = { method: "GET" | "POST"; path: string; body?: unknown };

/** A dialog over a real `EditsStore`, with the confirmation as the app draws it. */
function rig(answer: (call: Call, nth: number) => Answer<unknown>) {
  const calls: Call[] = [];
  const take = async (call: Call) => {
    calls.push(call);
    return answer(call, calls.filter((c) => c.method === call.method && c.path === call.path).length);
  };
  const api: Api = {
    get: <T,>(path: string) => take({ method: "GET", path }) as Promise<Answer<T>>,
    post: <T,>(path: string, body: unknown) => take({ method: "POST", path, body }) as Promise<Answer<T>>,
  };
  const waiter = new TokenWaiter();
  waiter.receive({ requestId: "r1", token: TOKEN });
  const edits = new EditsStore(api, waiter);
  const onImported = vi.fn();
  const onStopped = vi.fn();
  function Page() {
    const [open, setOpen] = useState(false);
    const { review } = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
    return (
      <main id="main" tabIndex={-1}>
        <button type="button" onClick={() => setOpen(true)}>
          Open it
        </button>
        {open && (
          <ImportDialog
            api={api}
            edits={edits}
            onClose={() => setOpen(false)}
            onImported={(...said) => {
              onImported(...said);
              setOpen(false);
            }}
            onStopped={onStopped}
            trusted={() => true}
          />
        )}
        {review !== null && (
          <WideningDialog
            open
            sentences={review.sentences}
            words={review.words}
            sourceIdsToType={[]}
            pageCount={review.sentences.length}
            busy={review.busy}
            refusal={null}
            confirmWords={review.confirmWords}
            flag={review.flag}
            onKeep={() => edits.keepCurrent()}
            onConfirm={() => void edits.confirmReview()}
          />
        )}
      </main>
    );
  }
  render(<Page />);
  const opener = screen.getByRole("button", { name: "Open it" });
  opener.focus();
  fireEvent.click(opener);
  return { calls, edits, onImported, onStopped, opener, waiter };
}

const ZIP_PATH = "/api/v1/imports/zip/desk.zip";
const APPLY_PATH = "/api/v1/imports/i1/apply";
const zip = new File(["PK"], "desk.zip");

async function choose(file: File = zip) {
  const input = screen.getByRole("dialog").querySelector<HTMLInputElement>('input[type="file"]')!;
  await act(async () => {
    fireEvent.change(input, { target: { files: [file] } });
  });
}
const shown = (name = '"desk.zip" adds 2 tools and 1 schedule.') => screen.findByRole("dialog", { name });
const press = async (button: HTMLElement) =>
  act(async () => {
    fireEvent.click(button);
  });
const applyIn = (dialog: HTMLElement) => within(dialog).getByRole("button", { name: "Apply…" });

describe("the import dialog", () => {
  it("sends the chosen zip's own bytes and shows every section, file and diff", async () => {
    const { calls } = rig(() => ok(REVIEW));
    expect(screen.getByRole("dialog", { name: "Import a department" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Choose a zip…" })).toBe(document.activeElement);
    await choose();
    const dialog = await shown();
    expect(calls).toEqual([{ method: "POST", path: ZIP_PATH, body: zip }]);
    for (const { heading, lines } of REVIEW.sections) {
      expect(within(dialog).getByRole("heading", { name: heading })).toBeTruthy();
      expect(within(dialog).getByText(lines[0]!.text)).toBeTruthy();
    }
    for (const { path } of REVIEW.files) expect(dialog.textContent).toContain(path.text);
    expect(dialog.textContent).toContain("-old: 1\n+new: 2");
    expect(within(dialog).getByText("Nothing runs until you review the diff.", { exact: false })).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Dismiss" })).toBe(document.activeElement);
  });

  it("shows each outside text in full with its file, flagged, and draws markup as text", async () => {
    rig(() => ok(REVIEW));
    await choose();
    const dialog = await shown();
    for (const { file, text } of REVIEW.instructions) {
      const well = within(dialog)
        .getAllByRole("group")
        .find((group) => group.querySelector("pre")?.textContent === text.text);
      expect(well, text.text).toBeTruthy();
      expect(well!.textContent).toContain("Written outside this project");
      expect(well!.parentElement!.textContent).toContain(file.text);
    }
    expect(dialog.querySelector("b")).toBeNull();
  });

  it("lists why a zip cannot be imported, and offers no Apply", async () => {
    const error = "seats/helper.md: team nowhere is not in the project.";
    rig(() => ok({ ...REVIEW, id: null, errors: [u(error)] }));
    await choose();
    const dialog = await shown();
    expect(within(dialog).getByText(error)).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: "Apply…" })).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Dismiss" })).toBe(document.activeElement);
  });

  it("refuses a file over 32 MiB before sending it, and says the server's refusal of another", async () => {
    const { calls } = rig(() => no("import-unreadable", "This file is not a zip.", "Choose another file."));
    const large = new File([""], "large.zip");
    Object.defineProperty(large, "size", { value: 32 * 1024 * 1024 + 1 });
    await choose(large);
    expect(screen.getByRole("alert").textContent).toContain("32 MB");
    // Its name has not been through the server's escaping.
    expect(screen.getByRole("alert").textContent).not.toContain("large.zip");
    expect(calls).toEqual([]);
    await choose();
    expect(screen.getByRole("alert").textContent).toBe("This file is not a zip. Choose another file.");
    expect(screen.getByRole("dialog", { name: "Import a department" })).toBeTruthy();
  });

  it("applies what was shown, after the confirmation, and says so once", async () => {
    const { calls, onImported } = rig(({ path }, nth) => (path === ZIP_PATH ? ok(REVIEW) : nth === 1 ? issued() : ok(APPLIED)));
    await choose();
    await press(applyIn(await shown()));
    const confirmation = await screen.findByRole("dialog", { name: "Review 1 change" });
    expect(within(confirmation).getByText(TURNS_ON)).toBeTruthy();
    expect(calls.slice(1)).toEqual([{ method: "POST", path: APPLY_PATH, body: { shown: SHOWN } }]);
    expect(onImported).not.toHaveBeenCalled();
    await press(within(confirmation).getByRole("button", { name: "Yes, allow this access" }));
    expect(calls.slice(2)).toEqual([{ method: "POST", path: APPLY_PATH, body: { shown: SHOWN, confirmToken: TOKEN } }]);
    expect(onImported).toHaveBeenCalledTimes(1);
    expect(onImported.mock.calls[0]![0]).toEqual(APPLIED);
  });

  it("reads the review again and says it changed when the project moved under it", async () => {
    const now = { ...REVIEW, shown: AGAIN, summary: "adds 1 tool" };
    const { calls, onImported, onStopped } = rig(({ method, path }) =>
      path === ZIP_PATH ? ok(REVIEW) : method === "GET" ? ok(now) : no("import-changed", "The project changed."),
    );
    await choose();
    await press(applyIn(await shown()));
    const dialog = await shown('"desk.zip" adds 1 tool.');
    expect(calls.at(-1)).toEqual({ method: "GET", path: "/api/v1/imports/i1" });
    expect(within(dialog).getByRole("alert").textContent).toMatch(/changed/);
    // A first file may be on disk, and a schedule paused, before such a refusal.
    expect(within(dialog).getByRole("alert").textContent).not.toContain("Nothing was written");
    expect(within(dialog).getByRole("alert").textContent).toContain("stays paused");
    expect(onStopped).toHaveBeenCalledTimes(1);
    await press(applyIn(dialog));
    expect(calls.filter((c) => c.path === APPLY_PATH).at(-1)!.body).toEqual({ shown: AGAIN });
    expect(onImported).not.toHaveBeenCalled();
  });

  it("says in its own words that the import now has errors, and shows them in the well alone", async () => {
    const error = "seats/helper.md: team nowhere is not in the project.";
    rig(({ method, path }) =>
      path === ZIP_PATH
        ? ok(REVIEW)
        : method === "GET"
          ? ok({ ...REVIEW, id: null, errors: [u(error)] })
          : no("import-invalid", `It cannot be applied: ${error}`),
    );
    await choose();
    await press(applyIn(await shown()));
    const dialog = await shown();
    await waitFor(() => expect(within(dialog).getByRole("alert")).toBeTruthy());
    expect(within(dialog).getByRole("alert").textContent).not.toContain("nowhere");
    expect(within(dialog).getByText(error)).toBeTruthy();
    expect(within(dialog).queryByRole("button", { name: "Apply…" })).toBeNull();
  });

  it("has the project read again when an apply stopped part-way, and keeps its words", async () => {
    const words = "The import stopped at b.md; already written: a.md.";
    const { onImported, onStopped } = rig(({ path }, nth) =>
      path === ZIP_PATH ? ok(REVIEW) : nth === 1 ? issued() : no("import-failed", words),
    );
    await choose();
    await press(applyIn(await shown()));
    await press(await screen.findByRole("button", { name: "Yes, allow this access" }));
    expect(within(await shown()).getByRole("alert").textContent).toContain(words);
    expect(onStopped).toHaveBeenCalledTimes(1);
    expect(onImported).not.toHaveBeenCalled();
  });

  it("marks what the confirmation quotes as written outside the project", async () => {
    rig(({ path }) => (path === ZIP_PATH ? ok(REVIEW) : issued()));
    await choose();
    await press(applyIn(await shown()));
    const confirmation = await screen.findByRole("dialog", { name: "Review 1 change" });
    expect(confirmation.textContent).toContain("Written outside this project");
    expect(confirmation.textContent).not.toContain("from the project's files");
  });

  it("shows a new file's own text, and says that it is new", async () => {
    const text = "url: https://notes.example/mcp";
    rig(() => ok({ ...REVIEW, files: [{ path: u("tools.yaml"), change: "new", diff: u(text) }] }));
    await choose();
    const well = within(await shown()).getByText(text).closest('[role="group"]');
    expect(well!.textContent).toContain("the new file tools.yaml");
  });

  it("stays open with nothing written when the person keeps current access", async () => {
    const { calls, onImported } = rig(({ path }) => (path === ZIP_PATH ? ok(REVIEW) : issued()));
    await choose();
    await press(applyIn(await shown()));
    await press(await screen.findByRole("button", { name: "Keep current access" }));
    expect(calls.filter((c) => c.path === APPLY_PATH)).toHaveLength(1);
    expect(onImported).not.toHaveBeenCalled();
    expect(within(await shown()).queryByRole("alert")).toBeNull();
  });

  it("still asks when nothing widens, and does not say that something does", async () => {
    rig(({ path }) => (path === ZIP_PATH ? ok(REVIEW) : issued([])));
    await choose();
    await press(applyIn(await shown()));
    const confirmation = await screen.findByRole("dialog", { name: "Confirm this change" });
    expect(confirmation.textContent).not.toMatch(/widen/i);
  });

  it("stays open when the file picker is closed with no file", async () => {
    rig(() => ok(REVIEW));
    const input = screen.getByRole("dialog").querySelector('input[type="file"]')!;
    fireEvent(input, new Event("cancel", { bubbles: true }));
    expect(screen.getByRole("dialog", { name: "Import a department" })).toBeTruthy();
  });

  for (const how of ["the button", "Escape"] as const) {
    it(`dismisses with ${how}: no request, and the focus back on the opener`, async () => {
      const { calls, opener } = rig(() => ok(REVIEW));
      await choose();
      const dialog = await shown();
      if (how === "Escape") fireEvent(dialog, new Event("cancel", { cancelable: true }));
      else await press(within(dialog).getByRole("button", { name: "Dismiss" }));
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(document.activeElement).toBe(opener);
      expect(calls).toHaveLength(1);
    });
  }
});

describe("the Org page's import", () => {
  const ORG = {
    company: "Example Co",
    teams: [{ id: "core", name: "Core team", description: null, parent: null, seatCount: 1 }],
    seats: [seat("a")],
    hats: [],
    goals: [],
    guidance: [],
    companySha256: "",
  };

  it("sends nothing for a click made by a script; after a person's it says so and reads the project and the hold again", async () => {
    const posts: string[] = [];
    const api: Api = {
      get: async () => no("none", "no") as never,
      post: async <T,>(path: string) => {
        posts.push(path);
        return (path === ZIP_PATH ? ok(REVIEW) : ok(APPLIED)) as Answer<T>;
      },
    };
    const edits = new EditsStore(api);
    const onHold = vi.fn();
    render(<OrgRoute org={ORG as never} api={api} bus={new EventBus()} edits={edits} onOpen={() => undefined} onHold={onHold} />);
    fireEvent.click(screen.getByRole("button", { name: "Import department…" }));
    await choose();
    const button = applyIn(await shown());
    await press(button);
    expect(posts).toEqual([ZIP_PATH]);

    const { revision } = edits.getSnapshot();
    const real = createEvent.click(button);
    Object.defineProperty(real, "isTrusted", { value: true });
    await act(async () => {
      fireEvent(button, real);
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(posts).toEqual([ZIP_PATH, APPLY_PATH]);
    expect(edits.getSnapshot().notice?.text).toMatch(/^Imported "desk\.zip"\./);
    expect(edits.getSnapshot().revision).toBeGreaterThan(revision);
    expect(onHold).toHaveBeenCalledTimes(1);
  });
});
