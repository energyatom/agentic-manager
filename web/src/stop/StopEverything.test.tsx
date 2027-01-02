// @vitest-environment happy-dom
// Story 5.6 (EXPERIENCE "Stop everything"; mockups/key-org.html §5; DR-248,
// DR-332): the button and Cmd+., the popover that names what stops, the banner,
// Resume schedules and Release, over a fake API. Written first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import type { StopStateDto } from "../api/generated/StopStateDto";
import { DialogRoot } from "../app/DialogRoot";
import { TokenWaiter } from "../confirm/confirm";
import { StopBanner, StopButton, StopDialogs, StopToast, useStop, willStop } from "./StopEverything";

afterEach(cleanup);

const NOTHING: StopStateDto = {
  held: false,
  heldUntilRestart: false,
  queuedCancelOwed: false,
  runningWorkflows: 0,
  branchesInFlight: 0,
  approvedCalls: 0,
  queuedRuns: 0,
  waitingRuns: 0,
  interruptedRuns: 0,
  activeSchedules: 0,
  stoppedSchedules: 0,
};
const CLEAR: StopStateDto = { ...NOTHING, runningWorkflows: 1, branchesInFlight: 2, activeSchedules: 2 };
const HELD: StopStateDto = { ...NOTHING, held: true, stoppedSchedules: 2 };
const TOKEN = "cd".repeat(32);

const schedule = (id: string, workflow: string, state = "paused:stop") => ({
  id,
  workflow,
  state,
  words: "every Tuesday at 08:00",
});
const no = (message: string): Answer<unknown> => ({ ok: false, error: { code: "x", message } as never });

type Answers = Record<string, () => Answer<unknown> | Promise<Answer<unknown>>>;

function rig(start: StopStateDto, answers: Answers = {}) {
  let state: StopStateDto = start;
  /** `now`: the reread of the state fails. */
  const unread = { now: false };
  const schedules = [schedule("s1", "hello"), schedule("s2", "report"), schedule("s3", "other", "paused:owner")];
  const waiter = new TokenWaiter();
  const posts: Array<[string, unknown]> = [];
  const went: string[] = [];
  const api: Api = {
    get: async <T,>(path: string) =>
      ({ ok: true, status: 200, data: path === "/api/v1/schedules" ? [...schedules] : state }) as Answer<T>,
    post: async <T,>(path: string, body: unknown) => {
      posts.push([path, body]);
      const own = answers[path];
      if (own !== undefined) return (await own()) as Answer<T>;
      if (path === "/api/v1/stop") state = HELD;
      else if (path === "/api/v1/stop/release") state = { ...state, held: false };
      else {
        const one = schedules.find((s) => path === `/api/v1/schedules/${s.id}/resume`)!;
        one.state = "active";
        state = { ...state, stoppedSchedules: state.stoppedSchedules - 1 };
      }
      return { ok: true, status: 200, data: {} } as Answer<T>;
    },
  };
  function Page() {
    const [read, setRead] = useState(start);
    const [known, setKnown] = useState(true);
    const stop = useStop(api, read, known, async () => {
      if (!unread.now) setRead(state);
      setKnown(!unread.now);
    });
    return (
      <>
        <input aria-label="A field" />
        <StopButton stop={stop} />
        <StopBanner stop={stop} />
        <StopToast stop={stop} onOpenWorkflows={() => went.push("workflows")} />
        <StopDialogs stop={stop} waiter={waiter} />
        <DialogRoot />
      </>
    );
  }
  render(<Page />);
  return { posts, waiter, went, unread, become: (next: StopStateDto) => (state = next) };
}

const period = (at: Element = document.body) => fireEvent.keyDown(at, { key: ".", metaKey: true });
const popover = () => screen.findByRole("dialog", { name: "Stop everything?" });
const banner = () => screen.queryByRole("region", { name: "Everything is stopped" });

describe("what will stop, in words", () => {
  const words = (over: Partial<StopStateDto>) => willStop({ ...NOTHING, ...over });
  it("names the workflows, their branches and the schedules", () => {
    expect(willStop(CLEAR)).toBe(
      "Stops 1 running workflow (2 parallel branches in flight) and pauses 2 schedules. Nothing is deleted; you resume each schedule yourself.",
    );
    expect(words({ runningWorkflows: 2 })).toBe("Stops 2 running workflows. Nothing is deleted.");
    expect(words({ activeSchedules: 1 })).toBe(
      "Pauses 1 schedule. Nothing is deleted; you resume each schedule yourself.",
    );
  });
  it("names the waiting runs it cancels, and what happens to their Inbox items (DR-248)", () => {
    expect(words({ waitingRuns: 1 })).toBe(
      "Cancels 1 run that waits for you (its Inbox item closes as run cancelled). Nothing is deleted.",
    );
    expect(words({ runningWorkflows: 1, waitingRuns: 2, activeSchedules: 1 })).toBe(
      "Stops 1 running workflow, cancels 2 runs that wait for you (their Inbox items close as run cancelled) and pauses 1 schedule. Nothing is deleted; you resume each schedule yourself.",
    );
  });
  it("names an approved action that runs now, and the queued runs it cancels, with a schedule or without (DR-628)", () => {
    expect(words({ approvedCalls: 1 })).toBe("Interrupts 1 approved action. Nothing is deleted.");
    expect(words({ activeSchedules: 2, queuedRuns: 3 })).toBe(
      "Cancels 3 queued runs and pauses 2 schedules. Nothing is deleted; you resume each schedule yourself.",
    );
    expect(words({ queuedRuns: 1 })).toBe("Cancels 1 queued run. Nothing is deleted.");
  });
  it("names the interrupted runs it cancels, whose hand-off waits for an AI review (DR-648)", () => {
    expect(words({ interruptedRuns: 1 })).toBe(
      "Cancels 1 interrupted run whose hand-off waits for an AI review. Nothing is deleted.",
    );
    expect(words({ interruptedRuns: 2, queuedRuns: 1 })).toBe(
      "Cancels 2 interrupted runs whose hand-offs wait for an AI review and cancels 1 queued run. Nothing is deleted.",
    );
  });
  it("with nothing running, says what it holds back; unread, claims no count", () => {
    expect(words({})).toBe("Nothing is running now. Nothing starts on its own until you release it.");
    expect(willStop(null)).toBe(
      "Stops every running workflow, cancels the runs that wait for you and pauses every schedule. Nothing is deleted; you resume each schedule yourself.",
    );
  });
});

describe("Stop everything", () => {
  it("opens from Cmd+., in a text field too; Return on Stop all stops, once", async () => {
    const { posts } = rig(CLEAR);
    period(screen.getByLabelText("A field"));
    const dialog = await popover();
    expect(dialog.textContent).toContain("Stops 1 running workflow (2 parallel branches in flight)");
    const all = within(dialog).getByRole("button", { name: "Stop all" });
    expect(document.activeElement).toBe(all);
    period();
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    fireEvent.click(all);
    fireEvent.click(all);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(posts).toEqual([["/api/v1/stop", {}]]);
    expect(banner()!.textContent).toContain(
      "Everything is stopped. Nothing starts on its own until you release it. A run you start yourself still runs.",
    );
    expect(within(banner()!).getAllByRole("button").map((b) => b.textContent)).toEqual(["Resume schedules…", "Release…"]);
  });

  it("Escape and Cancel stop nothing", async () => {
    const { posts } = rig(CLEAR);
    fireEvent.click(screen.getByRole("button", { name: "Stop everything" }));
    fireEvent(await popover(), new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    period();
    fireEvent.click(within(await popover()).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(posts).toEqual([]);
    expect(banner()).toBeNull();
  });

  it("a stop that was not written stays open and says what did stop", async () => {
    rig(CLEAR, { "/api/v1/stop": () => no("The runs were stopped, but Stop everything could not be written.") });
    period();
    const dialog = await popover();
    fireEvent.click(within(dialog).getByRole("button", { name: "Stop all" }));
    expect((await within(dialog).findByRole("alert")).textContent).toContain("could not be written");
    expect(banner()).toBeNull();
  });

  it("an answer that throws says it is not known whether the stop went through, stays open, and a second try works (DR-495)", async () => {
    let cut = true;
    const { posts } = rig(CLEAR, {
      "/api/v1/stop": () => {
        if (cut) throw new Error("the answer was cut off");
        return { ok: true, status: 200, data: {} };
      },
    });
    period();
    const dialog = await popover();
    const stopAll = () => within(dialog).getByRole("button", { name: "Stop all" });
    fireEvent.click(stopAll());
    const words = (await within(dialog).findByRole("alert")).textContent ?? "";
    expect(words).toContain("not known whether");
    expect(words).not.toContain("cut off");
    expect(screen.getByRole("dialog", { name: "Stop everything?" })).toBeTruthy();
    expect(stopAll().getAttribute("aria-disabled")).toBe("false");

    cut = false;
    fireEvent.click(stopAll());
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(posts).toHaveLength(2);
  });

  it("claims no count when what runs could not be read again", async () => {
    const { unread } = rig(CLEAR);
    unread.now = true;
    period();
    const dialog = await popover();
    await waitFor(() => expect(dialog.textContent).toContain("Stops every running workflow"));
    expect(dialog.textContent).not.toContain("1 running workflow");
  });

  it("while the stop is on its way, Cancel and Escape do not pretend to call it back", async () => {
    let answer: (a: Answer<unknown>) => void = () => {};
    rig(CLEAR, { "/api/v1/stop": () => new Promise((done) => (answer = done)) });
    period();
    const dialog = await popover();
    fireEvent.click(within(dialog).getByRole("button", { name: "Stop all" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(screen.getByRole("dialog", { name: "Stop everything?" })).toBeTruthy();
    await act(async () => answer(no("It could not be written.")));
    expect((await within(dialog).findByRole("alert")).textContent).toContain("could not be written");
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});

describe("Resume schedules", () => {
  const open = async () => {
    fireEvent.click(screen.getByRole("button", { name: "Resume schedules…" }));
    const dialog = await screen.findByRole("dialog", { name: "Resume schedules" });
    await within(dialog).findByText("hello");
    return dialog;
  };

  it("lists only what the stop paused, resumes one, and has no Resume all", async () => {
    const { posts } = rig(HELD);
    const dialog = await open();
    expect(dialog.textContent).toContain(
      "Each one resumes on its own. It starts again only after you release Stop everything.",
    );
    expect(within(dialog).queryByText("other")).toBeNull();
    expect(within(dialog).queryByRole("button", { name: /all/i })).toBeNull();
    fireEvent.click(within(dialog).getByRole("button", { name: "Resume hello, every Tuesday at 08:00" }));
    await waitFor(() => expect(within(dialog).queryByText("hello")).toBeNull());
    expect(within(dialog).getByText("report")).toBeTruthy();
    expect(posts).toEqual([["/api/v1/schedules/s1/resume", {}]]);
  });

  it("a refused resume keeps its row with the server's words", async () => {
    rig(HELD, { "/api/v1/schedules/s1/resume": () => no("The workflow is gone.") });
    const dialog = await open();
    fireEvent.click(within(dialog).getByRole("button", { name: /^Resume hello/ }));
    expect((await within(dialog).findByRole("alert")).textContent).toContain("The workflow is gone.");
    expect(within(dialog).getByText("hello")).toBeTruthy();
  });

  it("while a resume is on its way, Done and Escape wait for its answer", async () => {
    let answer: (a: Answer<unknown>) => void = () => {};
    rig(HELD, { "/api/v1/schedules/s1/resume": () => new Promise((done) => (answer = done)) });
    const dialog = await open();
    fireEvent.click(within(dialog).getByRole("button", { name: /^Resume hello/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Done" }));
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(screen.getByRole("dialog", { name: "Resume schedules" })).toBeTruthy();
    await act(async () => answer(no("The workflow is gone.")));
    expect((await within(dialog).findByRole("alert")).textContent).toContain("The workflow is gone.");
    fireEvent.click(within(dialog).getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("one that lets another team start runs takes a second, named press", async () => {
    let asked = 0;
    const { posts, waiter } = rig(HELD, {
      "/api/v1/schedules/s1/resume": () => {
        asked += 1;
        if (asked > 1) return { ok: true, status: 200, data: {} };
        waiter.receive({ requestId: "q1", token: TOKEN });
        return { ok: true, status: 202, data: { requestId: "q1", words: "It lets another team start runs." } };
      },
    });
    const dialog = await open();
    fireEvent.click(within(dialog).getByRole("button", { name: /^Resume hello/ }));
    expect(await within(dialog).findByText("It lets another team start runs.")).toBeTruthy();
    expect(posts).toHaveLength(1);
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: /^Yes, resume hello/ }));
    });
    expect(posts[1]).toEqual(["/api/v1/schedules/s1/resume", { confirmToken: TOKEN }]);
  });
});

describe("Release", () => {
  const open = async () => {
    fireEvent.click(screen.getByRole("button", { name: "Release…" }));
    return screen.findByRole("dialog", { name: "Release Stop everything?" });
  };

  it("Keep stopped has focus and is what Return and Escape do", async () => {
    const { posts } = rig(HELD);
    let dialog = await open();
    expect(dialog.textContent).toContain(
      "Triggers, and schedules you have resumed, can start runs again. No schedule is resumed for you: 2 stay paused until you resume each one. Times missed during the stop are skipped, not caught up.",
    );
    const keep = within(dialog).getByRole("button", { name: "Keep stopped" });
    expect(document.activeElement).toBe(keep);
    expect(keep.className).toContain("button-primary");
    fireEvent.click(keep);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    dialog = await open();
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(posts).toEqual([]);
  });

  it("releases: the banner goes, no schedule resumes, and the toast says where they are resumed", async () => {
    const { posts, went } = rig(HELD);
    fireEvent.click(within(await open()).getByRole("button", { name: "Release" }));
    await waitFor(() => expect(banner()).toBeNull());
    expect(posts).toEqual([["/api/v1/stop/release", {}]]);
    await screen.findByText("Stop everything is released. 2 schedules are still paused. Resume them in Workflows.");
    fireEvent.click(screen.getByRole("button", { name: "Open Workflows" }));
    expect(went).toEqual(["workflows"]);
    expect(screen.queryByText(/still paused/)).toBeNull();
  });

  it("with none paused, the toast offers nothing to resume", async () => {
    const { become } = rig({ ...HELD, stoppedSchedules: 0 });
    const dialog = await open();
    become({ ...NOTHING, held: true });
    fireEvent.click(within(dialog).getByRole("button", { name: "Release" }));
    await screen.findByText("Stop everything is released.");
    expect(screen.queryByRole("button", { name: "Open Workflows" })).toBeNull();
  });

  it("a release that fails stays open and the banner stays", async () => {
    rig(HELD, { "/api/v1/stop/release": () => no("The store is busy.") });
    const dialog = await open();
    fireEvent.click(within(dialog).getByRole("button", { name: "Release" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe(
      "It could not be released, so everything is still stopped. The store is busy.",
    );
    expect(banner()).toBeTruthy();
  });

  it("says everything is still stopped only when it was read to be so", async () => {
    const { become, unread } = rig(HELD, { "/api/v1/stop/release": () => no("It is not set.") });
    const dialog = await open();
    const press = () => fireEvent.click(within(dialog).getByRole("button", { name: "Release" }));
    unread.now = true;
    press();
    expect((await within(dialog).findByRole("alert")).textContent).toBe("It could not be released. It is not set.");
    unread.now = false;
    become({ ...HELD, held: false });
    press();
    await waitFor(() =>
      expect(within(dialog).getByRole("alert").textContent).toBe("Nothing is stopped any more. It is not set."),
    );
  });

  it("Cmd+. during a release opens Stop everything, and the release's answer leaves it open", async () => {
    let answer: (a: Answer<unknown>) => void = () => {};
    rig(HELD, { "/api/v1/stop/release": () => new Promise((done) => (answer = done)) });
    fireEvent.click(within(await open()).getByRole("button", { name: "Release" }));
    period();
    await popover();
    await act(async () => answer({ ok: true, status: 200, data: {} }));
    expect(screen.getByRole("dialog", { name: "Stop everything?" })).toBeTruthy();
  });

  it("while the release is on its way, Keep stopped and Escape do not pretend to call it back", async () => {
    let answer: (a: Answer<unknown>) => void = () => {};
    rig(HELD, { "/api/v1/stop/release": () => new Promise((done) => (answer = done)) });
    const dialog = await open();
    fireEvent.click(within(dialog).getByRole("button", { name: "Release" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Keep stopped" }));
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(screen.getByRole("dialog")).toBeTruthy();
    await act(async () => answer({ ok: true, status: 200, data: {} }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});

// Story 12.32 (DR-586): such a stop holds until the server restarts.
describe("A stop that could not be saved", () => {
  const UNSAVED: StopStateDto = { ...NOTHING, heldUntilRestart: true };
  const BOTH: StopStateDto = { ...HELD, heldUntilRestart: true };
  const release = async () => {
    fireEvent.click(screen.getByRole("button", { name: "Release…" }));
    return screen.findByRole("dialog", { name: "Release Stop everything?" });
  };

  it("says it is in force now, will not hold after a restart, and that Release cannot end it", async () => {
    const { become } = rig(CLEAR, { "/api/v1/stop": () => no("It could not be saved.") });
    period();
    const dialog = await popover();
    become(UNSAVED);
    fireEvent.click(within(dialog).getByRole("button", { name: "Stop all" }));
    await within(dialog).findByRole("alert");
    expect(banner()!.textContent).toBe(
      "Everything is stopped. This stop is in force now, but it could not be saved, so it will not hold after a restart. Nothing starts on its own until the server restarts; Release cannot end it. A run you start yourself still runs.",
    );
    expect(within(banner()!).queryAllByRole("button")).toEqual([]);
  });

  // Story 12.42 (DR-621).
  it("says that queued runs can start after a restart only until they are cancelled", () => {
    const words = "Runs already in the queue can start after a restart until they are cancelled; the server keeps trying.";
    rig({ ...UNSAVED, queuedRuns: 1, queuedCancelOwed: true });
    expect(banner()!.textContent).toContain(words);
    cleanup();
    rig({ ...BOTH, queuedRuns: 1, queuedCancelOwed: true });
    expect(banner()!.textContent).toContain(words);
    cleanup();
    rig(UNSAVED);
    expect(banner()!.textContent).not.toContain("in the queue");
    cleanup();
    // Story 12.65 (DR-648): an interrupted run alone is not in the queue.
    rig({ ...UNSAVED, interruptedRuns: 1, queuedCancelOwed: true });
    expect(banner()!.textContent).toContain("`agentic resume` can still start an interrupted run again");
    expect(banner()!.textContent).not.toContain("in the queue");
  });

  it("with a saved stop too, says that it takes a release and a restart", () => {
    rig(BOTH);
    expect(banner()!.textContent).toContain(
      "Nothing starts on its own until you release Stop everything and the server restarts: an earlier stop could not be saved, and only a restart ends that one.",
    );
    expect(within(banner()!).getByRole("button", { name: "Release…" })).toBeTruthy();
  });

  it("a release of the saved stop does not say released alone, and the banner stays", async () => {
    rig(BOTH);
    const dialog = await release();
    expect(dialog.textContent).toContain(
      "This releases the saved stop only. An earlier stop could not be saved and still holds: nothing starts on its own until the server restarts.",
    );
    expect(dialog.textContent).not.toContain("can start runs again");
    fireEvent.click(within(dialog).getByRole("button", { name: "Release" }));
    const toast = await screen.findByRole("status");
    expect(toast.textContent).toContain(
      "The saved stop is released, but an earlier stop that could not be saved still holds until the server restarts.",
    );
    expect(toast.textContent).not.toContain("Stop everything is released");
    expect(banner()!.textContent).toContain("Release cannot end it");
  });

  it("a refused release does not say that nothing is stopped any more", async () => {
    const { become } = rig(BOTH, { "/api/v1/stop/release": () => no("It is not set.") });
    const dialog = await release();
    become(UNSAVED);
    fireEvent.click(within(dialog).getByRole("button", { name: "Release" }));
    expect((await within(dialog).findByRole("alert")).textContent).toBe(
      "A stop that could not be saved still holds until the server restarts. It is not set.",
    );
  });

  it("the other words name the restart too", async () => {
    expect(willStop(UNSAVED)).toBe(
      "Nothing is running now. Nothing starts on its own until you release it and the server restarts.",
    );
    rig(BOTH);
    fireEvent.click(screen.getByRole("button", { name: "Resume schedules…" }));
    const dialog = await screen.findByRole("dialog", { name: "Resume schedules" });
    expect(dialog.textContent).toContain(
      "It starts again only after you release Stop everything and the server restarts.",
    );
  });
});
