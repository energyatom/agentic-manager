// @vitest-environment happy-dom
// Story 5.2 (review round 1, M3): the Org route reads the running steps when
// it opens and again whenever the events socket reconnects, and an older
// event never beats a newer one. Written first.
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import { EventBus } from "../api/events";
import { hatOrg, seat } from "../org/testOrg";
import { OrgRoute } from "./OrgRoute";

afterEach(cleanup);

const ORG = {
  company: "Example Co",
  teams: [{ id: "core", name: "Core team", description: null, parent: null, seatCount: 1 }],
  seats: [seat("a", { stepKeys: ["gather"] })],
  hats: [],
  goals: [],
  guidance: [],
  companySha256: "",
};

/** An Api whose `/runs` answers come from `running()`; counts the reads. */
function fakeApi(running: () => Array<{ id: string; stepKey: string; status: string }>) {
  const reads = { runs: 0 };
  const api: Api = {
    get: async <T,>(path: string): Promise<Answer<T>> => {
      if (path === "/api/v1/runs") {
        reads.runs += 1;
        return { ok: true, status: 200, data: (running().length > 0 ? [{ id: "r1", status: "running" }] : []) as T };
      }
      if (path === "/api/v1/runs/r1") return { ok: true, status: 200, data: { steps: running() } as T };
      if (path === "/api/v1/budgets") return { ok: true, status: 200, data: { caps: [], alerts: [], week: "2026-12-21" } as T };
      return { ok: false, error: { message: "no", fix: null } as never };
    },
    post: async () => ({ ok: false, error: { message: "no", fix: null } as never }),
  };
  return { api, reads };
}

const frame = (at: number, status: string) =>
  JSON.stringify({ seq: at, kind: "step.updated", data: { id: "s1", runId: "r1", stepKey: "gather", status } });

const label = () => screen.getByRole("treeitem", { name: /^Core team/ }).getAttribute("aria-label") ?? "";

describe("OrgRoute", () => {
  it("an older event after a newer one leaves the seat as the newer one said", async () => {
    const bus = new EventBus();
    render(<OrgRoute org={ORG as never} api={fakeApi(() => []).api} bus={bus} onOpen={() => undefined} />);
    await waitFor(() => expect(label()).toMatch(/Idle/));
    act(() => bus.publish(frame(8, "succeeded")));
    act(() => bus.publish(frame(5, "running")));
    expect(label()).toMatch(/Idle/);
    act(() => bus.publish(frame(9, "running")));
    expect(label()).toMatch(/1 working/);
  });

  it("re-reads the running steps when the socket reconnects: a step that ended while it was down stops showing as running, one that began shows", async () => {
    const bus = new EventBus();
    let steps: Array<{ id: string; stepKey: string; status: string }> = [];
    const { api, reads } = fakeApi(() => steps);
    render(<OrgRoute org={ORG as never} api={api} bus={bus} onOpen={() => undefined} />);
    await waitFor(() => expect(reads.runs).toBe(1));
    act(() => bus.publish(frame(3, "running")));
    expect(label()).toMatch(/1 working/);
    // While the socket was down the step ended (no event reached the page) and another began.
    steps = [{ id: "s2", stepKey: "gather", status: "running" }];
    await act(async () => bus.reconnected());
    await waitFor(() => expect(reads.runs).toBe(2));
    expect(label()).toMatch(/1 working/); // s2
    steps = [];
    await act(async () => bus.reconnected());
    await waitFor(() => expect(label()).toMatch(/Idle/));
  });

  it("counts the open Inbox items for the hats, again on each inbox.updated and reconnect, and says so until it could read them", async () => {
    const bus = new EventBus();
    let inbox: unknown = null;
    const base = fakeApi(() => []).api;
    const api: Api = {
      ...base,
      get: async <T,>(path: string): Promise<Answer<T>> =>
        path === "/api/v1/inbox" && inbox !== null ? { ok: true, status: 200, data: inbox as T } : base.get<T>(path),
    };
    render(<OrgRoute org={hatOrg} api={api} bus={bus} onOpen={() => undefined} />);
    const name = (hat: string) => screen.getByRole("treeitem", { name: new RegExp(`, ${hat}, `) }).getAttribute("aria-label");
    await act(async () => {});
    expect(name("Reviewer")).toBe("Boss, Human seat, you, Reviewer, Inbox not read yet");
    const item = (kind: string, status = "open") => ({ kind, status });
    inbox = [item("review"), item("review", "resolved"), item("proposal"), item("proposal"), item("question")];
    await act(async () => bus.publish(JSON.stringify({ seq: 1, kind: "inbox.updated", data: { id: "i1", status: "open" } })));
    expect(name("Reviewer")).toBe("Boss, Human seat, you, Reviewer, 1 to review");
    expect(name("Developer")).toBe("Boss, Human seat, you, Developer, 2 proposals waiting");
    inbox = [];
    await act(async () => bus.reconnected());
    expect(name("Reviewer")).toBe("Boss, Human seat, you, Reviewer, Nothing to review yet");
    expect(name("Developer")).toBe("Boss, Human seat, you, Developer, No proposals waiting");
  });
});
