// @vitest-environment happy-dom
// Epic org-seats-ui story 7 (R12; EXPERIENCE "Workflows list"; owner,
// 2026-12-29: Run now from the app, once per press, Cmd+Return and never
// Cmd+R): the Workflows list over a fake API. Written first.
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import { EventBus } from "../api/events";
import type { ScheduleDto } from "../api/generated/ScheduleDto";
import type { WorkflowDto } from "../api/generated/WorkflowDto";
import { TokenWaiter } from "../confirm/confirm";
import { WorkflowsPage } from "./WorkflowsPage";

afterEach(() => {
  cleanup();
  window.sessionStorage.clear();
});

const M = 1_000_000;
const flow = (id: string, over: Partial<WorkflowDto> = {}): WorkflowDto => ({
  id,
  name: id.toUpperCase(),
  team: "t1",
  estimate: { lowMicro: 80 * M, highMicro: 120 * M, currency: "INR", basedOnRuns: 0, modelCallsOnly: false },
  problem: null,
  capWarning: null,
  lastRun: null,
  active: null,
  ...over,
});
const schedule = (id: string, workflow: string, over: Partial<ScheduleDto> = {}): ScheduleDto => ({
  id,
  workflow,
  index: 0,
  cron: "0 8 * * 2",
  timezone: "UTC",
  words: "every Tuesday at 08:00",
  state: "active",
  nextFire: "2026-12-29T08:00:00.000Z",
  lastFired: null,
  resume: null,
  event: null,
  crossTeam: false,
  ...over,
});
const no = (code: string, message: string): Answer<unknown> => ({ ok: false, error: { code, message } as never });
const yes = (data: unknown, status = 200): Answer<unknown> => ({ ok: true, status, data });

interface World {
  workflows: Answer<unknown>;
  schedules: Answer<unknown>;
  post(path: string, body: unknown): Answer<unknown> | Promise<Answer<unknown>>;
}

function rig(over: Partial<World> & { stoppedUntil?: string } = {}) {
  const world: World = {
    workflows: yes([flow("a"), flow("b")]),
    schedules: yes([]),
    post: () => yes({ runId: "r1", status: "running" }),
    ...over,
  };
  const posts: Array<{ path: string; body: Record<string, string> }> = [];
  const api: Api = {
    get: async <T,>(path: string) => (path === "/api/v1/workflows" ? world.workflows : world.schedules) as Answer<T>,
    post: async <T,>(path: string, body: unknown) => {
      posts.push({ path, body: body as Record<string, string> });
      return (await world.post(path, body)) as Answer<T>;
    },
  };
  const went: string[] = [];
  let resumed = 0;
  const [bus, waiter] = [new EventBus(), new TokenWaiter()];
  const page = (revision: number) => (
    <WorkflowsPage
      api={api}
      bus={bus}
      waiter={waiter}
      revision={revision}
      teams={new Map([["t1", "The team"]])}
      seats={new Map()}
      stoppedUntil={over.stoppedUntil ?? null}
      onResumed={async () => void (resumed += 1)}
      navigate={(to) => went.push(to)}
      locale="en-IN"
    />
  );
  const { rerender } = render(page(0));
  return { world, posts, went, resumed: () => resumed, revise: (n: number) => rerender(page(n)) };
}

const row = async (name: string) =>
  (await screen.findByRole("heading", { level: 2, name })).closest<HTMLElement>("[data-workflow]")!;
const runNow = async (name: string) => within(await row(name)).getByRole<HTMLButtonElement>("button", { name: `Run now, ${name}` });

describe("the Workflows list", () => {
  it("shows team, schedule, next run, last result and the estimate that Run now carries", async () => {
    rig({
      workflows: yes([
        flow("a", {
          lastRun: {
            id: "r0",
            status: "succeeded",
            finishedAt: "2026-12-28T08:01:00.000Z",
            estimate: { lowMicro: 80 * M, highMicro: 120 * M, currency: "INR", basedOnRuns: 0, modelCallsOnly: false },
            actualMicro: 96 * M,
            currency: "INR",
          },
        }),
        flow("b", { active: { id: "r9", status: "running" } }),
        flow("c"),
      ]),
      schedules: yes([schedule("s1", "a")]),
    });
    const a = await row("A");
    expect(a.textContent).toContain("The team");
    await within(a).findByText("every Tuesday at 08:00");
    expect(a.textContent).toMatch(/Next run .*2026/);
    expect(a.textContent).toContain("Estimate ₹80–120 · Actual ₹96");
    expect(a.textContent).toContain("Inside the range.");
    const button = await runNow("A");
    expect(document.getElementById(button.getAttribute("aria-describedby")!)?.textContent).toBe(
      "About ₹80–120 · rough, no history",
    );
    const b = await row("B");
    expect(b.textContent).toContain("No schedule");
    expect(b.textContent).toContain("Running now");
    expect((await row("C")).textContent).toContain("Not run yet");
  });

  it("reads again at once when the config moves", async () => {
    const { world, revise } = rig();
    await row("A");
    world.workflows = yes([flow("a", { estimate: { lowMicro: 0, highMicro: 0, currency: "INR", basedOnRuns: 0, modelCallsOnly: false } })]);
    revise(1);
    await waitFor(async () => expect((await row("A")).textContent).toContain("About ₹0 · no model spend"));
  });

  it("a workflow that cannot be planned says why and cannot be started", async () => {
    const { posts } = rig({ workflows: yes([flow("a", { estimate: null, problem: "The seat's model has no price." })]) });
    expect((await row("A")).textContent).toContain("The seat's model has no price.");
    const button = await runNow("A");
    expect(button.getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(button);
    expect(posts).toEqual([]);
  });

  it("with none, one sentence and one button; unreadable, the server's words", async () => {
    const { went } = rig({ workflows: yes([]) });
    await screen.findByText(/^No workflows yet/);
    fireEvent.click(within(screen.getByRole("region", { name: "Workflows" })).getByRole("button"));
    expect(went).toEqual(["/"]);
    cleanup();
    rig({ workflows: no("config-unreadable", "The workflows cannot be shown.") });
    expect((await screen.findByRole("alert")).textContent).toContain("The workflows cannot be shown.");
  });
});

describe("Run now", () => {
  it("a double-click, a held key and a press on the way start one run", async () => {
    let answer: (a: Answer<unknown>) => void = () => {};
    const { posts, world } = rig({ post: () => new Promise((done) => (answer = done)) });
    const button = await runNow("A");
    fireEvent.click(button, { detail: 1 });
    fireEvent.click(button, { detail: 1 });
    expect(posts).toHaveLength(1);
    await act(async () => answer(yes({ runId: "r1", status: "running" })));
    expect((await row("A")).textContent).toContain("Started.");
    // The first press was answered between the two clicks of a double-click.
    world.post = () => yes({ runId: "r2", status: "queued" });
    fireEvent.click(button, { detail: 2 });
    expect(fireEvent.keyDown(button, { key: "Enter", repeat: true })).toBe(false);
    expect(posts).toHaveLength(1);
    fireEvent.click(button, { detail: 1 });
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[0]!.path).toBe("/api/v1/runs");
    expect(posts[0]!.body.workflow).toBe("a");
    expect(posts[1]!.body.idempotencyKey).not.toBe(posts[0]!.body.idempotencyKey);
    await waitFor(async () => expect((await row("A")).textContent).toContain("Queued behind the run that is going."));
  });

  it("a press whose answer was lost is asked again with the same key", async () => {
    const { posts, world } = rig({ post: () => no("unreachable", "The server did not answer.") });
    const button = await runNow("A");
    fireEvent.click(button);
    expect((await within(await row("A")).findByRole("alert")).textContent).toContain("The server did not answer.");
    world.post = () => yes({ runId: "r1", status: "succeeded" });
    fireEvent.click(button);
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body.idempotencyKey).toBe(posts[0]!.body.idempotencyKey);
    await waitFor(async () =>
      expect((await row("A")).textContent).toContain("Started, and it has ended already."),
    );
  });

  it("asks with the same key when the browser stores nothing", async () => {
    const setItem = () => {
      throw new Error("full");
    };
    const storage = { getItem: () => null, setItem, removeItem: () => {}, clear: () => {} } as unknown as Storage;
    const full = vi.spyOn(window, "sessionStorage", "get").mockReturnValue(storage);
    try {
      const { posts, world } = rig({ post: () => no("unreachable", "The server did not answer.") });
      const button = await runNow("A");
      fireEvent.click(button);
      await within(await row("A")).findByRole("alert");
      fireEvent.click(button);
      await waitFor(() => expect(posts).toHaveLength(2));
      expect(posts[1]!.body.idempotencyKey).toBe(posts[0]!.body.idempotencyKey);
      // An answer that names the run ends the key: the next press is a new one.
      world.post = () => yes({ runId: "r1", status: "running" });
      fireEvent.click(button);
      await waitFor(async () => expect((await row("A")).textContent).toContain("Started."));
      fireEvent.click(button);
      await waitFor(() => expect(posts).toHaveLength(4));
      expect(posts[3]!.body.idempotencyKey).not.toBe(posts[0]!.body.idempotencyKey);
    } finally {
      full.mockRestore();
    }
  });

  it("the page left or reloaded before the answer still asks with the same key", async () => {
    const lost = rig({ post: () => new Promise(() => {}) });
    fireEvent.click(await runNow("A"));
    expect(lost.posts).toHaveLength(1);
    cleanup();
    const back = rig();
    fireEvent.click(await runNow("B"));
    fireEvent.click(await runNow("A"));
    await waitFor(() => expect(back.posts).toHaveLength(2));
    expect(back.posts[0]!.body.idempotencyKey).not.toBe(lost.posts[0]!.body.idempotencyKey);
    expect(back.posts[1]!.body.idempotencyKey).toBe(lost.posts[0]!.body.idempotencyKey);
  });

  it("a press after a refused one claims no run of the refused press", async () => {
    const { world } = rig({ post: () => no("run-not-started", "This project has not been confirmed.") });
    const button = await runNow("A");
    fireEvent.click(button);
    await within(await row("A")).findByRole("alert");
    world.post = () => yes({ runId: "r1", status: "failed" });
    fireEvent.click(button);
    await waitFor(async () => expect((await row("A")).textContent).toContain("Started, and it has ended already."));
    expect((await row("A")).textContent).not.toContain("earlier");
  });

  it("a refusal shows on its own row, in the server's words", async () => {
    rig({ post: () => no("run-not-started", "This project has not been confirmed.") });
    fireEvent.click(await runNow("B"));
    expect((await within(await row("B")).findByRole("alert")).textContent).toContain("not been confirmed");
    expect(within(await row("A")).queryByRole("alert")).toBeNull();
  });

  it("Cmd+Return goes to Run now, and once more starts it; Cmd+R stays the browser's", async () => {
    const { posts } = rig();
    const button = await runNow("B");
    button.focus();
    button.blur();
    const press = (key: string) => fireEvent.keyDown(document.activeElement ?? document.body, { key, metaKey: true });
    expect(press("r")).toBe(true);
    expect(document.activeElement).not.toBe(button);
    expect(press("Enter")).toBe(false);
    expect(document.activeElement).toBe(button);
    expect(posts).toEqual([]);
    press("Enter");
    await waitFor(() => expect(posts.map((p) => p.body.workflow)).toEqual(["b"]));
  });
});

describe("a paused schedule", () => {
  it("paused by Stop everything says so in place of its next run, and resumes on its own", async () => {
    const paused = { state: "paused:stop", nextFire: null };
    const { posts, world, resumed } = rig({
      schedules: yes([schedule("s1", "a", paused), schedule("s2", "b", paused)]),
      post: () => {
        world.schedules = yes([schedule("s1", "a"), schedule("s2", "b", paused)]);
        return yes({});
      },
    });
    const a = await row("A");
    await within(a).findByText("Paused by Stop everything");
    expect(a.textContent).not.toContain("Next run");
    expect(screen.queryByRole("button", { name: /all/i })).toBeNull();
    fireEvent.click(within(a).getByRole("button", { name: "Resume A, every Tuesday at 08:00" }));
    await waitFor(() => expect(a.textContent).toContain("Next run"));
    expect(posts).toEqual([{ path: "/api/v1/schedules/s1/resume", body: {} }]);
    expect((await row("B")).textContent).toContain("Paused by Stop everything");
    expect(resumed()).toBe(1);
  });

  it("while Stop everything holds, an active one promises no next run", async () => {
    rig({ stoppedUntil: "you release Stop everything", schedules: yes([schedule("s1", "a")]) });
    const a = await row("A");
    await within(a).findByText("Starts again once you release Stop everything");
    expect(a.textContent).not.toContain("Next run");
  });

  it("nor while a stop that could not be saved holds (story 12.32)", async () => {
    rig({ stoppedUntil: "the server restarts", schedules: yes([schedule("s1", "a")]) });
    const a = await row("A");
    await within(a).findByText("Starts again once the server restarts");
    expect(a.textContent).not.toContain("Next run");
  });

  it("a refused resume keeps the row, with the words", async () => {
    rig({
      schedules: yes([schedule("s1", "a", { state: "paused:owner", nextFire: null })]),
      post: () => no("x", "The workflow is gone."),
    });
    const a = await row("A");
    fireEvent.click(await within(a).findByRole("button", { name: /^Resume A/ }));
    expect((await within(a).findByRole("alert")).textContent).toContain("The workflow is gone.");
    expect(a.textContent).toContain("Paused");
  });
});
