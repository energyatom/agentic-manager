// @vitest-environment happy-dom
// Story 5.33 (mockups/key-config-update.html §1–7): the Config update page's
// states that a real project cannot be brought to on demand (an update that
// left files behind, a killed app's leftovers, one file, no answer), with a
// fake Api; the rest is ../../e2e/config-update.spec.ts.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import type { ConfigUpdateDto } from "../api/generated/ConfigUpdateDto";
import type { ConfigUpdateUnfinishedDto } from "../api/generated/ConfigUpdateUnfinishedDto";
import { DialogRoot } from "../app/DialogRoot";
import { TokenWaiter } from "../confirm/confirm";
import { ConfigUpdatePage, type Held, type Lost } from "./ConfigUpdatePage";
import { blockedWords, noPathWords, noteWords, type Trouble, troubleWords, whatToDo } from "./update";

const TOKEN = "ab".repeat(32);
const HOLD = { held: true, firstLoad: false, widenings: [], changedFiles: [], words: "" };

const file = (name: string, over: Partial<ConfigUpdateDto["files"][number]> = {}) => ({
  file: name,
  from: 1,
  diff: { text: "-schema_version: 1\n+schema_version: 2\n", label: "config", untrusted: true },
  notes: [],
  ...over,
});

const waiting = (names: string[], over: Partial<ConfigUpdateDto> = {}): ConfigUpdateDto => ({
  to: 2,
  files: names.map((n) => file(n)),
  blocked: [],
  noPath: [],
  shown: names.map((n) => ({ file: n, sha256: `hash of ${n}` })),
  partial: false,
  ...over,
});

const refuse = (code: string, details?: unknown): Answer<unknown> =>
  ({ ok: false, error: { code, message: `server words for ${code}.`, details } }) as Answer<unknown>;

/** The page in a shell that shows what it is told; `next` is what is on disk after a call. */
function rig(first: ConfigUpdateDto, accept: () => Answer<unknown> | Promise<Answer<unknown>>, next: Held) {
  const waiter = new TokenWaiter();
  const posts: unknown[] = [];
  const read: Array<{ held: Held; words: string; written: boolean }> = [];
  const api: Api = {
    get: async () => refuse("not-used") as never,
    post: async <T,>(_path: string, body: unknown) => {
      posts.push(body);
      if ("confirmToken" in (body as object)) return (await accept()) as Answer<T>;
      waiter.receive({ requestId: "r1", token: TOKEN });
      return { ok: true, status: 202, data: { requestId: "r1", words: "" } } as Answer<T>;
    },
  };
  function Shell() {
    const [update, setUpdate] = useState<ConfigUpdateDto | null>(first);
    const [trouble, setTrouble] = useState<Trouble | null>(null);
    const [lost, setLost] = useState<Lost | null>(null);
    return (
      <>
        {update !== null && (
          <ConfigUpdatePage
            update={update}
            trouble={trouble}
            onTrouble={setTrouble}
            lost={lost}
            onLost={(_, what) => setLost(what)}
            api={api}
            waiter={waiter}
            readAgain={async () => next}
            onRead={(held, words, written) => {
              read.push({ held, words, written });
              setLost(null);
              setUpdate(held.update);
            }}
          />
        )}
        <DialogRoot />
      </>
    );
  }
  render(<Shell />);
  return { posts, read, waiter };
}

async function accepted(count: string) {
  fireEvent.click(screen.getByRole("button", { name: `Update ${count}…` }));
  const dialog = await screen.findByRole("dialog");
  fireEvent.click(within(dialog).getByRole("button", { name: `Update ${count}` }));
}

const still = (update: ConfigUpdateDto | null): Held => ({ hold: { kind: "held", hold: HOLD }, update });
const LEFT: ConfigUpdateUnfinishedDto = {
  file: "workflows/w.yaml",
  cause: "disk-full",
  left: [
    { file: "seats/b.md", why: { kind: "saved-since" } },
    { file: "seats/a.md", why: { kind: "stopped-at", at: "seats/b.md" } },
  ],
};

afterEach(cleanup);

describe("the config update page", () => {
  it("names the files that were not put back, what to do, and the ones still to update", async () => {
    const all = ["seats/a.md", "seats/b.md", "tools.yaml", "workflows/w.yaml"];
    const { read } = rig(
      waiting(all),
      () => refuse("update-not-finished", LEFT),
      still(waiting(["tools.yaml", "workflows/w.yaml"], { partial: true })),
    );
    await accepted("4 files");
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe(
      "The update did not go through, and 2 files were not put back. workflows/w.yaml could not be written: the disk is full. The project is still held, and nothing runs.",
    );
    await waitFor(() => expect(document.activeElement).toBe(alert));
    const left = within(screen.getByRole("list", { name: "Not put back" })).getAllByRole("listitem");
    expect(left.map((li) => li.getAttribute("aria-label"))).toEqual(["seats/b.md", "seats/a.md"]);
    expect(left[0]!.textContent).toContain("Kept as saved");
    expect(left[0]!.textContent).toContain("The app never writes over that");
    expect(left[1]!.textContent).toContain("Left at version 2");
    expect(left[1]!.textContent).toContain("Putting back stopped at seats/b.md");
    expect(screen.getByText(/When you are ready, make room on the disk, read the files that are left/)).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Still to update · 2 files" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Update 2 files…" })).toBeTruthy();
    expect(screen.queryByText(/Every file is as it was/)).toBeNull();
    expect(read.at(-1)!.written).toBe(true);
  });

  it("goes on when a failed update left no file to update, and says a file was kept as saved", async () => {
    const { read } = rig(waiting(["seats/b.md"]), () => refuse("update-not-finished", LEFT), still(null));
    await accepted("1 file");
    await waitFor(() => expect(read).toHaveLength(1));
    expect(read[0]!.words).toContain("No file is left to update.");
    expect(read[0]!.words).toContain("seats/b.md is as someone saved it");
    expect(read[0]!.words).not.toContain("as it was");
  });

  it("lists only what is left after the app closed part-way", () => {
    rig(waiting(["seats/b.md", "tools.yaml"], { partial: true }), () => refuse("x"), still(null));
    expect(screen.getByText(/Some of this project's files are already updated\. The 2 below are left\./)).toBeTruthy();
    expect(document.activeElement?.textContent).toBe("This project's files need an update");
  });

  it("speaks of one file in the singular", async () => {
    rig(waiting(["tools.yaml"]), () => refuse("x"), still(null));
    expect(screen.getByText(/^1 config file was written for an earlier version/).textContent).not.toContain("All 1");
    expect(screen.getByText(/whatever the updated file newly allows/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Update 1 file…" }));
    const dialog = await screen.findByRole("dialog", { name: "Update 1 file?" });
    expect(within(dialog).getByRole("button", { name: "Keep file as it is" })).toBe(document.activeElement);
    expect(dialog.textContent).toContain("It gets a History entry, made by you.");
  });

  it("sends exactly what it showed, once, and holds both buttons while the files are written", async () => {
    let answer: (a: Answer<unknown>) => void = () => {};
    const first = waiting(["a.yaml", "b.yaml"]);
    const { posts, waiter } = rig(first, () => new Promise((done) => (answer = done)), still(null));
    await accepted("2 files");
    const dialog = screen.getByRole("dialog");
    const busy = within(dialog).getByRole("button", { name: "Updating…" });
    const keep = within(dialog).getByRole("button", { name: "Keep files as they are" });
    fireEvent.click(busy);
    fireEvent.click(keep);
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect([busy, keep].map((b) => b.getAttribute("aria-disabled"))).toEqual(["true", "true"]);
    expect(screen.getByRole("dialog")).toBe(dialog);
    expect(posts).toEqual([{ shown: first.shown }, { shown: first.shown, confirmToken: TOKEN }]);
    expect(waiter.size).toBe(0);
    await act(async () => answer({ ok: true, status: 200, data: { files: ["a.yaml", "b.yaml"] } }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("does not say nothing was written when the app stops answering", async () => {
    const first = waiting(["a.yaml"]);
    rig(first, () => refuse("unreachable"), still(first));
    await accepted("1 file");
    const words = (await screen.findByRole("alert")).textContent ?? "";
    expect(words).toContain("cannot say whether the files were updated");
    expect(words).not.toMatch(/nothing was written|terminal|agentic /i);
  });

  it("does not say that nothing changed when the files could not be read", async () => {
    const blocked = waiting([], { blocked: [{ file: "a.yaml", why: { kind: "secret" } }] });
    const { read } = rig(blocked, () => refuse("x"), { ...still(blocked), unread: true });
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toBe(
        "The app could not read the files just now, so nothing was checked. Try again.",
      ),
    );
    expect(read).toHaveLength(0);
  });

  it("hands the shell what Check again read, also when no file changed", async () => {
    const blocked = waiting([], { blocked: [{ file: "a.yaml", why: { kind: "secret" } }] });
    const { read } = rig(blocked, () => refuse("x"), still(blocked));
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByText("Checked just now. Nothing has changed.");
    expect(read).toHaveLength(1);
    expect(read[0]).toMatchObject({ held: still(blocked), written: false });
  });

  it("lists no file as waiting when they cannot be read after an update", async () => {
    const first = waiting(["a.yaml", "b.yaml"]);
    const next: Held = { ...still(first), unread: true };
    const done = { ok: true, status: 200, data: { files: ["a.yaml", "b.yaml"] } } as Answer<unknown>;
    const { read } = rig(first, () => done, next);
    await accepted("2 files");
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/^2 files updated\. The app could not read how the files stand now\./);
    expect(alert.textContent).not.toContain("still held");
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
    expect(screen.queryByRole("button", { name: /^Update/ })).toBeNull();
    Object.assign(next, still(null), { hold: { kind: "clear" }, unread: false });
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(read).toHaveLength(1));
    expect(read[0]).toMatchObject({ words: "2 files updated. The project is no longer held.", written: true });
  });

  it("shows no old file as current when they cannot be read after a refusal", async () => {
    const first = waiting(["a.yaml"]);
    const next: Held = { ...still(first), unread: true };
    rig(first, () => refuse("config-changed", { files: ["a.yaml"] }), next);
    await accepted("1 file");
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/^a\.yaml changed after this page showed it\. Nothing was written\. The app could not read/);
    expect(alert.textContent).not.toContain("below");
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
    next.unread = false;
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await screen.findByRole("listitem", { name: "a.yaml" });
    expect(screen.getByText("Changed since shown")).toBeTruthy();
  });

  it("says nothing of the hold or of files below that it could not read", async () => {
    for (const [code, details] of [["update-not-finished", LEFT], ["update-not-ready"], ["internal"], ["some-new-code"]] as const) {
      const first = waiting(["a.yaml"]);
      rig(first, () => refuse(code, details), { ...still(first), unread: true });
      await accepted("1 file");
      const alert = await screen.findByRole("alert");
      expect(alert.textContent, code).toMatch(/The app could not read how the files stand now\.$/);
      expect(alert.textContent, code).not.toMatch(/below|still held/);
      cleanup();
    }
  });

  it("words every refusal itself, whatever the server says", async () => {
    for (const code of ["update-failed", "update-unavailable", "no-project", "some-new-code"]) {
      const first = waiting(["a.yaml"]);
      rig(first, () => refuse(code), still(first));
      await accepted("1 file");
      expect((await screen.findByRole("alert")).textContent).not.toContain("server words");
      cleanup();
    }
  });

  it("draws text from the files as text", () => {
    const evil = "<img src=x onerror=alert(1)>";
    rig(
      waiting([], {
        files: [
          file("a.yaml", {
            diff: { text: `+${evil}`, label: "config", untrusted: true },
            notes: [{ kind: "dropped", entry: evil, why: "it is no host" }],
          }),
        ],
      }),
      () => refuse("x"),
      still(null),
    );
    expect(document.querySelector("img")).toBeNull();
    expect(screen.getByText(`+${evil}`)).toBeTruthy();
  });
});

describe("the page's words", () => {
  it("name the linked folder, the version and what holds back a list", () => {
    expect(blockedWords({ file: "seats/a.md", why: { kind: "link", link: "seats" } })).toBe(
      "seats is a link to a folder kept somewhere else, and the app does not write through links. Put the folder itself here in place of the link.",
    );
    const other = blockedWords({ file: "seats/a.md", why: { kind: "other", reason: "words from the server" } });
    expect(other).not.toContain("words from the server");
    expect(noPathWords("workflows/w.yaml", 0, 2, true)).toBe(
      "This version of the app has no update from version 0. Rewrite the file by hand at version 2, with another workflow file as a guide, and save it.",
    );
    expect(noPathWords("company.yaml", 0, 2, true)).toContain("at version 2 and save it.");
    expect(noteWords({ kind: "dropped", entry: "10.1.2.3", why: "words from the server" })).toBe(
      "The egress_hosts entry '10.1.2.3' was dropped: it is not a host name that the app accepts. Add the host name to a seat's allowed_hosts by hand if a seat needs it.",
    );
    expect(noteWords({ kind: "reached-no-seat", hosts: ["a.example"] })).toBe(
      "No seat can fetch, so a.example reached no seat.",
    );
  });

  it("name every changed file, and say every file is as it was only when it is", () => {
    expect(troubleWords({ kind: "changed", files: ["a", "b"] }, true)).toMatch(/^a, b changed after this page showed them\./);
    const back = { file: "a", cause: "read-only" as const, left: [] };
    expect(troubleWords({ kind: "unfinished", why: back }, true)).toBe(
      "The update did not go through. Every file is as it was. a could not be written: the disk is read-only.",
    );
    const changed = { file: "a", cause: "changed" as const, left: [] };
    const words = troubleWords({ kind: "unfinished", why: changed }, true);
    expect(words).toBe(
      "The update did not go through. The app put back every file it had written. a could not be written: someone saved or removed it while the update was running.",
    );
    const refused = { ...LEFT, left: [{ file: "b", why: { kind: "refused" as const, cause: "no-permission" as const } }] };
    expect(whatToDo(refused)).toContain("make room on the disk, let the app write in the project's folder, read the files");
  });
});
