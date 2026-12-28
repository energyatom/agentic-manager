// @vitest-environment happy-dom
// Story 5.2 (mockups/key-org.html §1-2; EXPERIENCE.md Org chart, Team box,
// Seat card, Screen reader): the org chart as an ARIA tree. Written first.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import { applyEvent, EMPTY_LIVE, type LiveState } from "../org/live";
import { sampleOrg } from "../org/testOrg";
import { OrgPage } from "./OrgPage";

class MemoryStorage implements Storage {
  private data = new Map<string, string>();
  get length() {
    return this.data.size;
  }
  clear() {
    this.data.clear();
  }
  getItem(key: string) {
    return this.data.get(key) ?? null;
  }
  key(index: number) {
    return [...this.data.keys()][index] ?? null;
  }
  removeItem(key: string) {
    this.data.delete(key);
  }
  setItem(key: string, value: string) {
    this.data.set(key, value);
  }
}

const BUDGETS: BudgetsDto = {
  caps: [
    { scope: "seat_week", key: "m1", period: "2026-12-23", currency: "INR", settledMicro: 66_000_000, reservedMicro: 0, capMicro: 600_000_000, unchecked: 0 },
  ],
  alerts: [],
  week: "2026-12-23",
  companyWeek: { currency: "INR", settledMicro: 0, reservedMicro: 0, settledMicroUsd: 0, reservedMicroUsd: 0, unchecked: 0 },
  companyAsk: null,
};

let storage: MemoryStorage;
let opened: Array<{ kind: string; id: string }>;

function page(live: LiveState = EMPTY_LIVE, budgets: BudgetsDto | null = null) {
  return (
    <OrgPage
      org={sampleOrg}
      live={live}
      budgets={budgets}
      storage={storage}
      onOpen={(target) => opened.push(target)}
    />
  );
}
const item = (name: RegExp) => screen.getByRole("treeitem", { name });
const card = (id: string): HTMLElement => {
  const found = document.querySelector<HTMLElement>(`[data-card-id="${id}"]`);
  if (found === null) throw new Error(`no card for ${id}`);
  return found;
};
const maybeItem = (name: RegExp) => screen.queryByRole("treeitem", { name });
function key(target: Element | Document, init: KeyboardEventInit) {
  fireEvent.keyDown(target, init);
}

beforeEach(() => {
  storage = new MemoryStorage();
  opened = [];
});
afterEach(cleanup);

describe("the org chart tree", () => {
  it("is one ARIA tree of the human, the team boxes and no seats inside collapsed teams", () => {
    render(page());
    const tree = screen.getByRole("tree", { name: "Org chart" });
    expect(within(tree).getAllByRole("treeitem").map((n) => n.getAttribute("aria-level"))).toEqual(["1", "2", "3", "1"]);
    expect(item(/^Boss/)).toBeDefined();
    expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("false");
    expect(maybeItem(/^M1,/)).toBeNull();
  });

  it("announces a human with 'you', a team with its status, seats and spend, and a seat with name, role, model, status and spend", () => {
    render(page(EMPTY_LIVE, BUDGETS));
    expect(item(/^Boss/).getAttribute("aria-label")).toBe("Boss, Human seat, you");
    expect(item(/^Core team/).getAttribute("aria-label")).toMatch(/^Core team, Idle, 4 seats, .*66.* this week$/);
    expect(item(/^Empty team/).getAttribute("aria-label")).toBe("Empty team, No seats yet.");
    fireEvent.click(screen.getByTestId("toggle-core"));
    expect(item(/^M1,/).getAttribute("aria-label")).toMatch(/^M1, Analyst, example-local on local-lmstudio, Idle, .*66.* this week$/);
    expect(item(/^M2,/).getAttribute("aria-label")).toMatch(/^M2, Analyst, other-model on cloud, Idle, — this week$/);
  });

  it("shows no spend as a dash and a zero spend as a figure", () => {
    render(page(EMPTY_LIVE, { ...BUDGETS, caps: [{ ...BUDGETS.caps[0]!, settledMicro: 0 }] }));
    fireEvent.click(screen.getByTestId("toggle-core"));
    expect(item(/^M1,/).getAttribute("aria-label")).toMatch(/, [^—]*0[^—]* this week$/);
    expect(item(/^M3,/).getAttribute("aria-label")).toMatch(/, — this week$/);
  });
});

describe("expanding teams", () => {
  it("toggles one team by mouse and remembers it per team", () => {
    const first = render(page());
    fireEvent.click(screen.getByTestId("toggle-core"));
    expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("true");
    expect(item(/^M1,/)).toBeDefined();
    expect(item(/^Support team/).getAttribute("aria-expanded")).toBe("false");
    first.unmount();
    render(page());
    expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(screen.getByTestId("toggle-core"));
    expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("false");
    expect(maybeItem(/^M1,/)).toBeNull();
  });

  it("the Teams/Seats control expands and collapses every team", () => {
    render(page());
    const seats = screen.getByRole("button", { name: "Seats" });
    const teams = screen.getByRole("button", { name: "Teams" });
    expect(teams.getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(seats);
    expect(seats.getAttribute("aria-pressed")).toBe("true");
    expect(item(/^Support team/).getAttribute("aria-expanded")).toBe("true");
    expect(item(/^Sup,/)).toBeDefined();
    fireEvent.click(teams);
    expect(maybeItem(/^Sup,/)).toBeNull();
    expect(teams.getAttribute("aria-pressed")).toBe("true");
  });

  it("Shift+Cmd+E toggles all teams (and Shift+Ctrl+E, off a Mac)", () => {
    render(page());
    key(document, { key: "E", metaKey: true, shiftKey: true });
    expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("true");
    key(document, { key: "e", ctrlKey: true, shiftKey: true });
    expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("false");
  });

  it("Space toggles the selected team and does nothing on a seat", () => {
    render(page());
    const core = item(/^Core team/);
    core.focus();
    key(core, { key: " " });
    expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("true");
    key(item(/^Core team/), { key: " " });
    expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("false");
    const boss = item(/^Boss/);
    key(boss, { key: " " });
    expect(item(/^Boss/).getAttribute("aria-label")).toBe("Boss, Human seat, you");
  });
});

describe("the keyboard", () => {
  it("has one Tab stop and selects with arrows: up to the parent, down to the first child, left and right to siblings", () => {
    render(page());
    const tabbable = screen.getAllByRole("treeitem").filter((n) => n.getAttribute("tabindex") === "0");
    expect(tabbable).toHaveLength(1);
    const boss = item(/^Boss/);
    boss.focus();
    key(boss, { key: "ArrowDown" });
    expect(item(/^Core team/).getAttribute("aria-selected")).toBe("true");
    key(item(/^Core team/), { key: "ArrowDown" });
    expect(item(/^Support team/).getAttribute("aria-selected")).toBe("true");
    key(item(/^Support team/), { key: "ArrowUp" });
    key(item(/^Core team/), { key: "ArrowUp" });
    expect(item(/^Boss/).getAttribute("aria-selected")).toBe("true");
    key(item(/^Boss/), { key: "ArrowRight" });
    expect(item(/^Empty team/).getAttribute("aria-selected")).toBe("true");
    key(item(/^Empty team/), { key: "ArrowLeft" });
    expect(item(/^Boss/).getAttribute("aria-selected")).toBe("true");
  });

  it("walks into an expanded team's seats", () => {
    render(page());
    fireEvent.click(screen.getByTestId("toggle-core"));
    const core = item(/^Core team/);
    key(core, { key: "ArrowDown" });
    expect(item(/^Lead,/).getAttribute("aria-selected")).toBe("true");
    key(item(/^Lead,/), { key: "ArrowDown" });
    expect(item(/^M1,/).getAttribute("aria-selected")).toBe("true");
    key(item(/^M1,/), { key: "ArrowRight" });
    expect(item(/^M2,/).getAttribute("aria-selected")).toBe("true");
  });

  it("Return opens the sheet route for the selected seat or team", () => {
    render(page());
    key(item(/^Core team/), { key: "Enter" });
    fireEvent.click(screen.getByTestId("toggle-core"));
    fireEvent.click(item(/^M1,/));
    key(item(/^M1,/), { key: "Enter" });
    expect(opened).toEqual([
      { kind: "team", id: "core" },
      { kind: "seat", id: "m1" },
    ]);
  });
});

describe("live status", () => {
  const running = applyEvent(
    EMPTY_LIVE,
    JSON.stringify({ seq: 1, kind: "step.updated", data: { id: "s1", runId: "r", stepKey: "summarise", seq: 1, status: "running" } }),
  );

  it("a running seat says so, and its dot pulses; the team says how many work", () => {
    render(page(running));
    expect(item(/^Core team/).getAttribute("aria-label")).toMatch(/^Core team, 1 working,/);
    fireEvent.click(screen.getByTestId("toggle-core"));
    expect(item(/^M1,/).getAttribute("aria-label")).toMatch(/, Working…, /);
    const dot = within(card("seat:m1")).getByTestId("status-dot");
    expect(dot.className).toMatch(/status-running/);
    expect(within(card("seat:m3")).getByTestId("status-dot").className).not.toMatch(/status-running/);
  });

  it("updates in place when a later event arrives", () => {
    const view = render(page());
    expect(item(/^Core team/).getAttribute("aria-label")).toMatch(/, Idle,/);
    act(() => view.rerender(page(running)));
    expect(item(/^Core team/).getAttribute("aria-label")).toMatch(/, 1 working,/);
  });
});

describe("a seat card's model and account (owner check on PR 250)", () => {
  it("draws the model and the account apart, so the model can give way first, and keeps the whole text as the tooltip", () => {
    render(page());
    fireEvent.click(screen.getByTestId("toggle-core"));
    const occupant = card("seat:m1").querySelector<HTMLElement>(".seat-occupant")!;
    expect(occupant.getAttribute("title")).toBe("example-local · local-lmstudio");
    expect(occupant.querySelector(".occ-model")!.textContent).toBe("example-local");
    expect(occupant.querySelector(".occ-account")!.textContent).toBe("local-lmstudio");
    // The sentence a screen reader hears still names both, whole.
    expect(item(/^M1,/).getAttribute("aria-label")).toContain("example-local on local-lmstudio");
  });

  it("a seat with no account shows its model alone, and one with no model says the company default", () => {
    const org = {
      ...sampleOrg,
      seats: sampleOrg.seats.map((s) => (s.id === "m1" ? { ...s, account: null } : s.id === "m2" ? { ...s, model: null, account: null } : s)),
    };
    render(<OrgPage org={org} live={EMPTY_LIVE} budgets={null} storage={storage} onOpen={() => undefined} />);
    fireEvent.click(screen.getByTestId("toggle-core"));
    const m1 = card("seat:m1").querySelector<HTMLElement>(".seat-occupant")!;
    expect(m1.getAttribute("title")).toBe("example-local");
    expect(m1.querySelector(".occ-account")).toBeNull();
    const m2 = card("seat:m2").querySelector<HTMLElement>(".seat-occupant")!;
    expect(m2.getAttribute("title")).toBe("Company default model");
  });
});

describe("Fit and zoom", () => {
  it("Fit, zoom in and zoom out change the chart's scale, within limits", () => {
    render(page());
    const scale = () => Number(screen.getByTestId("chart-scale").getAttribute("data-zoom"));
    key(document, { key: "+", metaKey: true });
    const bigger = scale();
    expect(bigger).toBeGreaterThan(1 - 1e-9);
    key(document, { key: "-", metaKey: true });
    key(document, { key: "-", metaKey: true });
    expect(scale()).toBeLessThan(bigger);
    key(document, { key: "0", metaKey: true });
    expect(scale()).toBeLessThanOrEqual(1);
    fireEvent.click(screen.getByRole("button", { name: "Zoom in" }));
    fireEvent.click(screen.getByRole("button", { name: "Zoom out" }));
    expect(screen.getByRole("button", { name: "Fit" })).toBeDefined();
  });

  describe("the shortcuts only act from the chart", () => {
    const scale = () => Number(screen.getByTestId("chart-scale").getAttribute("data-zoom"));

    function elsewhere(tag: "input" | "textarea" | "dialog" | "select" | "outside") {
      const host = document.createElement(tag === "outside" ? "div" : tag);
      if (tag === "outside") host.tabIndex = 0;
      if (tag === "dialog") host.setAttribute("role", "dialog");
      document.body.append(host);
      host.focus();
      return host;
    }

    it.each(["input", "textarea", "select", "dialog", "outside"] as const)(
      "Cmd+plus, Cmd+0 and Shift+Cmd+E do nothing from a %s outside the chart, and the browser keeps them",
      (tag) => {
        render(page());
        const before = scale();
        const host = elsewhere(tag);
        const plus = new KeyboardEvent("keydown", { key: "+", metaKey: true, cancelable: true, bubbles: true });
        host.dispatchEvent(plus);
        key(host, { key: "0", metaKey: true });
        key(host, { key: "E", metaKey: true, shiftKey: true });
        expect(scale()).toBe(before);
        expect(plus.defaultPrevented).toBe(false);
        expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("false");
        host.remove();
      },
    );

    it("still work from a seat or team in the tree and from the page's own buttons", () => {
      render(page());
      key(item(/^Core team/), { key: "E", metaKey: true, shiftKey: true });
      expect(item(/^Core team/).getAttribute("aria-expanded")).toBe("true");
      const before = scale();
      key(screen.getByRole("button", { name: "Zoom in" }), { key: "+", metaKey: true });
      expect(scale()).toBeGreaterThan(before);
      key(item(/^Core team/), { key: "0", metaKey: true });
      expect(scale()).toBeLessThanOrEqual(1);
    });
  });

  it("keeps the browser's own zoom from also firing on Cmd+plus", () => {
    render(page());
    const event = new KeyboardEvent("keydown", { key: "+", metaKey: true, cancelable: true, bubbles: true });
    document.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
  });
});

describe("the page's words", () => {
  it("opens a sheet route by saying the sheet is not built yet, not by a broken link", () => {
    const onOpen = vi.fn();
    render(<OrgPage org={sampleOrg} live={EMPTY_LIVE} budgets={null} storage={storage} onOpen={onOpen} />);
    key(item(/^Core team/), { key: "Enter" });
    expect(onOpen).toHaveBeenCalledWith({ kind: "team", id: "core" });
  });

  it("shows the empty team's own words", () => {
    render(page());
    expect(within(card("team:empty")).getByText("No seats yet.")).toBeDefined();
  });

  it("keeps the words on the cards, a layer under the tree, so a tree item holds no text of its own (label in name)", () => {
    render(page());
    fireEvent.click(screen.getByTestId("toggle-core"));
    for (const treeItem of screen.getAllByRole("treeitem")) {
      expect(treeItem.textContent, treeItem.getAttribute("aria-label") ?? "").toBe("");
    }
  });
});
