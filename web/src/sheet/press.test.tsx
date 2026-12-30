// @vitest-environment happy-dom
// Story 5.29 (DR-470): a press of a button in the seat sheet is never lost
// because something loaded above it meanwhile. No layout here, so these check
// that nothing appears before the release; seat-sheet.spec.ts checks the click
// itself in a browser.
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import type { Answer, Api } from "../api/client";
import type { ModelPickerDto } from "../api/generated/ModelPickerDto";
import type { SeatAccessDto } from "../api/generated/SeatAccessDto";
import type { SeatSheetDto } from "../api/generated/SeatSheetDto";
import { TokenWaiter } from "../confirm/confirm";
import { EditsStore } from "./edits";
import { afterPress } from "./press";
import { SeatSheet } from "./SeatSheet";

const SHEET: SeatSheetDto = {
  id: "alpha",
  name: "Alpha",
  role: "Analyst",
  team: "core",
  teamName: "Core team",
  reportsTo: null,
  description: null,
  goal: null,
  backstory: null,
  tint: null,
  instructions: "Read the items.\n",
  file: "seats/alpha.md",
  sha256: "a1",
  alsoReceives: [],
  dropSources: [],
};

const MODELS: ModelPickerDto = {
  seat: "alpha",
  seatName: "Alpha",
  role: "Analyst",
  human: false,
  beforeSha256: "a1",
  current: null,
  currentLabel: null,
  source: "none",
  fallback: [],
  warnings: [],
  notes: [],
  review: null,
  groups: [],
};

const ACCESS: SeatAccessDto = {
  seat: "alpha",
  seatName: "Alpha",
  human: false,
  beforeSha256: "a1",
  groups: [],
  library: [],
  hosts: [],
  budget: {
    currency: "EUR",
    perRun: null,
    scheduledPerRun: null,
    perWeek: null,
    perMonth: null,
    stopOnBreach: false,
  },
  touch: { reads: [], writes: [], sendsOut: [], leaves: [], never: [], note: null, summary: "" },
  card: {
    capabilities: [],
    folders: [],
    textFallback: false,
    leavesTo: [],
    skills: [],
    references: [],
    links: [],
    budgetIsTemplate: false,
  },
};

const ok = <T,>(data: unknown) => ({ ok: true, status: 200, data }) as Answer<T>;
/** Lets every answer and task already due run, and the tasks those start. */
const settle = () =>
  act(async () => {
    for (let task = 0; task < 4; task += 1) await new Promise<void>((done) => setTimeout(done, 0));
  });

/** The open sheet, its model list not answered until `arrive`; `seat` is what the seat file says. */
async function open() {
  const seat = { ...SHEET };
  let arrive = () => {};
  const asked = new Promise<void>((done) => {
    arrive = done;
  });
  const api: Api = {
    get: async <T,>(path: string) => {
      if (path.endsWith("/access")) return ok<T>(ACCESS);
      if (!path.endsWith("/models")) return ok<T>({ ...seat });
      await asked;
      return ok<T>(MODELS);
    },
    post: async <T,>() => ok<T>({ entry: { id: "e1" }, sha256: "b2", label: "Goal" }),
  };
  const edits = new EditsStore(api);
  render(
    <SeatSheet
      api={api}
      seatId="alpha"
      edits={edits}
      onClose={() => {}}
      brain={{ waiter: new TokenWaiter(), onReview: async () => null, onManageAccounts: () => {} }}
    />,
  );
  return { more: await screen.findByRole("button", { name: "More" }), arrive, edits, seat };
}

// Brain holds the instructions from the start (5.17); its models arrive later.
const brain = () => screen.queryByRole("button", { name: /^Model: / });
const received = () => screen.queryByRole("list", { name: "Also receives" });

afterEach(async () => {
  fireEvent.pointerUp(document.body);
  await settle();
  cleanup();
});

it("one click on More made while the sheet is loading leaves More open", async () => {
  const { more, arrive } = await open();
  fireEvent.pointerDown(more);
  arrive();
  await settle();
  expect(brain()).toBeNull();
  fireEvent.pointerUp(more);
  expect(brain()).toBeNull();
  fireEvent.click(more);
  await settle();
  expect(brain()).toBeTruthy();
  expect(more.getAttribute("aria-expanded")).toBe("true");
  expect(screen.getByRole("textbox", { name: "Goal" })).toBeTruthy();
});

it("a goal saved by the press that leaves it is listed after the release", async () => {
  const { more, arrive } = await open();
  arrive();
  fireEvent.click(more);
  const goal = screen.getByRole("textbox", { name: "Goal" }) as HTMLInputElement;
  goal.focus();
  fireEvent.change(goal, { target: { value: "By noon." } });
  fireEvent.pointerDown(more);
  act(() => goal.blur());
  await settle();
  expect(received()).toBeNull();
  fireEvent.pointerUp(more);
  await settle();
  expect(received()?.textContent).toContain("By noon.");
});

it("the notice that the file differs stays until the release of the press that saves over it", async () => {
  const { more, edits, seat } = await open();
  const field = screen.getByRole("textbox", { name: "Instructions" }) as HTMLTextAreaElement;
  const differs = () => screen.queryByText(/The file now says something different/);
  field.focus();
  fireEvent.change(field, { target: { value: "Mine." } });
  seat.instructions = "Theirs.\n";
  act(() => edits.bump());
  await settle();
  expect(differs()).toBeTruthy();
  fireEvent.pointerDown(more);
  act(() => field.blur());
  await settle();
  expect(differs()).toBeTruthy();
  fireEvent.pointerUp(more);
  await settle();
  expect(differs()).toBeNull();
});

it("a goal undone while a button is pressed is not listed after the release", async () => {
  const { more, edits, seat } = await open();
  fireEvent.click(more);
  const goal = screen.getByRole("textbox", { name: "Goal" }) as HTMLInputElement;
  goal.focus();
  fireEvent.change(goal, { target: { value: "By noon." } });
  fireEvent.pointerDown(more);
  act(() => goal.blur());
  await settle();
  expect(seat.goal).toBeNull();
  act(() => edits.bump());
  await settle();
  fireEvent.pointerUp(more);
  await settle();
  expect(received()).toBeNull();
});

it("an answer that cannot be read waits for the release too", async () => {
  let failed = false;
  fireEvent.pointerDown(document.body);
  afterPress(Promise.reject(new Error("not JSON"))).catch(() => {
    failed = true;
  });
  await settle();
  expect(failed).toBe(false);
  fireEvent.pointerUp(document.body);
  await settle();
  expect(failed).toBe(true);
});

it.each(["pointerCancel", "contextMenu", "keyDown", "leaving the window"])("a press also ends with %s", async (how) => {
  let done = false;
  fireEvent.pointerDown(document.body);
  void afterPress(Promise.resolve()).then(() => {
    done = true;
  });
  await settle();
  expect(done).toBe(false);
  if (how === "pointerCancel") fireEvent.pointerCancel(document.body);
  else if (how === "contextMenu") fireEvent.contextMenu(document.body);
  else if (how === "keyDown") fireEvent.keyDown(document.body, { key: "a" });
  else fireEvent.blur(window);
  await settle();
  expect(done).toBe(true);
});
