// @vitest-environment happy-dom
// Story 5.8: the CEO goals and guidance notes sheets. What each control sends,
// what is refused before it is sent, and that nothing typed is lost. Added
// after the red run (web/e2e/human-seats.spec.ts).
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Answer, Api } from "../api/client";
import type { OrgDto } from "../api/generated/OrgDto";
import { hatOrg } from "../org/testOrg";
import { DirectionSheet, type DirectionKind } from "./DirectionSheet";
import { EditsStore } from "./edits";

afterEach(cleanup);

const READ = "b2".repeat(32);
const SAVED = "c3".repeat(32);
const ORG: OrgDto = {
  ...hatOrg,
  companySha256: READ,
  goals: [
    { id: "g1", label: "Goal G1", text: "Ship every week.", team: null, target: "12", period: "quarter", ends: "2027-03-31" },
    { id: "g2", label: "Goal G2", text: "Answer in a day.", team: "core", target: null, period: null, ends: null },
  ],
  guidance: [{ id: "n1", label: "Note N1", text: "State confidence.", team: "core", seat: null, daysLeft: 12 }],
};
const REFUSED = { ok: false, error: { code: "config-changed", message: "company.yaml changed outside the app.", fix: "Reload it first." } } as const;

type Sent = { path: string; body: { beforeSha256: string; [key: string]: unknown } };

function rig(kind: DirectionKind, answer: () => Answer<unknown> | Promise<Answer<unknown>> = () => ({ ok: true, status: 200, data: { sha256: SAVED, label: "Goal G1" } })) {
  const posts: Sent[] = [];
  const server = { org: ORG };
  const api: Api = {
    get: async <T,>() => ({ ok: true, status: 200, data: server.org }) as Answer<T>,
    post: async <T,>(path: string, body: unknown) => {
      posts.push({ path, body: body as Sent["body"] });
      return (await answer()) as Answer<T>;
    },
  };
  const edits = new EditsStore(api);
  const onClose = vi.fn();
  const onSeatSheet = vi.fn();
  const view = render(
    <DirectionSheet api={api} kind={kind} seatId="boss" org={hatOrg} edits={edits} onClose={onClose} onSeatSheet={onSeatSheet} />,
  );
  return { posts, server, edits, onClose, onSeatSheet, view };
}

const sheet = () => screen.getByRole("dialog");
const box = (name: RegExp) => within(sheet()).getByRole<HTMLTextAreaElement>("textbox", { name });
const pick = (name: RegExp) => within(sheet()).getByRole<HTMLSelectElement>("combobox", { name });
const days = () => within(sheet()).getByRole<HTMLInputElement>("spinbutton", { name: /days/i });
const type = (el: Element, value: string) => fireEvent.change(el, { target: { value } });
const press = (name: string) => fireEvent.click(within(sheet()).getByRole("button", { name }));
const esc = () => fireEvent.keyDown(sheet(), { key: "Escape" });
const read = () => act(async () => {});
const alert = () => within(sheet()).queryByRole("alert")?.textContent ?? null;

describe("the goals sheet", () => {
  it("lists what is in force with its facts, and adds a goal on the hash it read", async () => {
    const { posts, edits } = rig("goals");
    await read();
    const items = within(sheet()).getAllByRole("listitem").map((li) => li.textContent);
    expect(items[0]).toContain("Goal G1Ship every week.The whole company · target 12 · this quarter · ends 2027-03-31");
    expect(items[1]).toContain("Goal G2Answer in a day.Core team");
    type(box(/^Goal/), "  Grow.  ");
    type(pick(/^For/), "team:core");
    type(box(/^Target/), "5");
    type(pick(/^Period/), "month");
    press("Save");
    await waitFor(() => expect(edits.getSnapshot().toast).toBe("Changed Goal G1."));
    expect(posts).toEqual([
      {
        path: "/api/v1/config/goal",
        body: { id: null, goal: { text: "Grow.", team: "core", target: "5", period: "month", ends: null }, beforeSha256: READ },
      },
    ]);
    expect(box(/^Goal/).value, "ready for the next one").toBe("");
    expect(edits.getSnapshot().revision, "the chart reads the org again").toBe(1);
  });

  it("changes and removes the entry its button names, and an untouched edit writes nothing", async () => {
    const { posts } = rig("goals");
    await read();
    press("Edit Goal G1");
    await read();
    expect([box(/^Goal/).value, box(/^Target/).value, pick(/^Period/).value]).toEqual(["Ship every week.", "12", "quarter"]);
    press("Save");
    await read();
    expect(posts).toEqual([]);
    press("Edit Goal G1");
    await read();
    type(box(/^Goal/), "Ship every day.");
    press("Save");
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body).toMatchObject({ id: "g1", goal: { text: "Ship every day.", target: "12", ends: "2027-03-31" } });
    await read();
    press("Remove Goal G2");
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body).toMatchObject({ id: "g2", goal: null });
    await read();
    expect(document.activeElement, "Esc still reaches the sheet").toBe(sheet());
  });

  it("two edits in a row carry the hash of the one before", async () => {
    const { posts, server } = rig("goals");
    await read();
    server.org = { ...ORG, companySha256: SAVED };
    for (const text of ["One.", "Two."]) {
      type(box(/^Goal/), text);
      press("Save");
      await read();
    }
    expect(posts.map((p) => p.body.beforeSha256)).toEqual([READ, SAVED]);
  });

  it("a refused Remove and an answer that cannot be read are said in the alert", async () => {
    let fail: () => Answer<unknown> = () => REFUSED;
    rig("goals", () => fail());
    await read();
    press("Remove Goal G1");
    await waitFor(() => expect(alert()).toBe("company.yaml changed outside the app. Reload it first."));
    fail = () => {
      throw new Error("not JSON");
    };
    press("Remove Goal G1");
    await waitFor(() => expect(alert()).toBe("The app's answer could not be read."));
  });

  it("a second press while a save is out writes once", async () => {
    let done: (answer: Answer<unknown>) => void = () => undefined;
    const { posts, onClose } = rig("goals", () => new Promise((give) => (done = give)));
    await read();
    type(box(/^Goal/), "Grow.");
    press("Save");
    press("Save");
    esc();
    await read();
    expect(posts).toHaveLength(1);
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => done({ ok: true, status: 200, data: { sha256: SAVED, label: "Goal G3" } }));
    expect(posts).toHaveLength(1);
    expect(onClose).toHaveBeenCalledOnce();
  });
});

describe("typing while a save is out", () => {
  it("emptied while a refusal is on its way, the sheet closes on Esc and writes nothing more", async () => {
    let done: (answer: Answer<unknown>) => void = () => undefined;
    const { posts, onClose } = rig("goals", () => new Promise((give) => (done = give)));
    await read();
    type(box(/^Goal/), "Grow.");
    esc();
    await read();
    type(box(/^Goal/), "");
    esc();
    await act(async () => done(REFUSED));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(posts).toHaveLength(1);
  });

  it("what is typed after Save changes the entry just added and does not add another", async () => {
    let done: (answer: Answer<unknown>) => void = () => undefined;
    const { posts, server } = rig("goals", () => new Promise((give) => (done = give)));
    await read();
    type(box(/^Goal/), "Grow.");
    press("Save");
    await read();
    type(box(/^Goal/), "Grow fast.");
    server.org = { ...ORG, goals: [...ORG.goals, { ...ORG.goals[1]!, id: "g3", label: "Goal G3", text: "Grow.", team: null }] };
    await act(async () => done({ ok: true, status: 200, data: { sha256: SAVED, label: "Goal G3" } }));
    expect(box(/^Goal/).value).toBe("Grow fast.");
    press("Save");
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body).toMatchObject({ id: "g3", goal: { text: "Grow fast." } });
  });
});

describe("the guidance sheet", () => {
  it("says what is missing before it sends anything", async () => {
    const { posts } = rig("guidance");
    await read();
    press("Save");
    await read();
    expect(alert()).toBe("Write the note first.");
    type(box(/^Note/), "Be brief.");
    press("Save");
    await read();
    expect(alert()).toBe("Choose the team or seat the note is for.");
    type(pick(/^For/), "seat:m1");
    for (const wrong of ["0", "1.5", "3651"]) {
      type(days(), wrong);
      press("Save");
      await read();
      expect(alert(), wrong).toMatch(/^Days is a whole number from 1 to 3650/);
    }
    expect(posts).toEqual([]);
    type(days(), "");
    press("Save");
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]).toEqual({
      path: "/api/v1/config/guidance",
      body: { id: null, note: { text: "Be brief.", team: null, seat: "m1", expiresInDays: null }, beforeSha256: READ },
    });
  });

  it("an edit starts at the days left and keeps them", async () => {
    const { posts } = rig("guidance");
    await read();
    press("Edit Note N1");
    await read();
    expect(days().value).toBe("12");
    type(box(/^Note/), "Be brief.");
    press("Save");
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body).toMatchObject({ id: "n1", note: { text: "Be brief.", team: "core", seat: null, expiresInDays: 12 } });
  });
});

describe("a file the app itself changed, and a draft that says nothing new", () => {
  it("a changed-file refusal reads the org again and keeps the text and the words, so the next Save goes through", async () => {
    const server2 = "d4".repeat(32);
    let answer: Answer<unknown> = REFUSED;
    const { posts, server } = rig("goals", () => answer);
    await read();
    type(box(/^Goal/), "Grow.");
    server.org = { ...ORG, companySha256: server2, goals: [ORG.goals[0]!] };
    press("Save");
    await waitFor(() => expect(within(sheet()).getAllByRole("listitem")).toHaveLength(1));
    expect(alert()).toContain("changed outside the app");
    expect(box(/^Goal/).value).toBe("Grow.");
    answer = { ok: true, status: 200, data: { sha256: SAVED, label: "Goal G2" } };
    press("Save");
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts.map((p) => p.body.beforeSha256)).toEqual([READ, server2]);
    await waitFor(() => expect(alert()).toBeNull());
  });

  it("only the fields typed in are carried over a change made elsewhere", async () => {
    let answer: Answer<unknown> = REFUSED;
    const { posts, server } = rig("goals", () => answer);
    await read();
    press("Edit Goal G1");
    await read();
    type(box(/^Goal/), "Ship every day.");
    server.org = { ...ORG, companySha256: SAVED, goals: [{ ...ORG.goals[0]!, target: "20" }] };
    press("Save");
    await waitFor(() => expect(box(/^Target/).value).toBe("20"));
    expect(box(/^Goal/).value).toBe("Ship every day.");
    answer = { ok: true, status: 200, data: { sha256: SAVED, label: "Goal G1" } };
    press("Save");
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body).toMatchObject({ id: "g1", goal: { text: "Ship every day.", target: "20" }, beforeSha256: SAVED });
  });

  it("Esc, Close, Edit or the seat sheet pressed while a save is out does not send it again after a refusal", async () => {
    for (const leave of [esc, () => press("Close"), () => press("Edit Goal G1"), () => press("Boss seat sheet")]) {
      let done: (answer: Answer<unknown>) => void = () => undefined;
      const { posts, onClose, onSeatSheet, view } = rig("goals", () => new Promise((give) => (done = give)));
      await read();
      type(box(/^Goal/), "Grow.");
      press("Save");
      await read();
      leave();
      await act(async () => done(REFUSED));
      await read();
      expect(posts).toHaveLength(1);
      expect(alert()).toContain("changed outside the app");
      expect(box(/^Goal/).value).toBe("Grow.");
      expect(onClose).not.toHaveBeenCalled();
      expect(onSeatSheet).not.toHaveBeenCalled();
      esc();
      await read();
      expect(posts, "a new press saves").toHaveLength(2);
      await act(async () => done({ ok: true, status: 200, data: { sha256: SAVED, label: "Goal G3" } }));
      expect(onClose).toHaveBeenCalledOnce();
      view.unmount();
    }
  });

  it("spaces around a field or another form of the days are not a change", async () => {
    const goals = rig("goals");
    await read();
    press("Edit Goal G1");
    await read();
    type(box(/^Goal/), " Ship every week. ");
    type(box(/^Target/), " 12 ");
    esc();
    await waitFor(() => expect(goals.onClose).toHaveBeenCalledOnce());
    expect(goals.posts).toEqual([]);
    goals.view.unmount();

    const notes = rig("guidance");
    await read();
    press("Edit Note N1");
    await read();
    type(days(), "012");
    esc();
    await waitFor(() => expect(notes.onClose).toHaveBeenCalledOnce());
    notes.view.unmount();
    expect(notes.posts).toEqual([]);
  });
});

describe("leaving", () => {
  it("Esc saves what is complete; a refusal keeps the sheet and the text", async () => {
    let answer: Answer<unknown> = REFUSED;
    const { posts, onClose } = rig("goals", () => answer);
    await read();
    type(box(/^Goal/), "Grow.");
    esc();
    await waitFor(() => expect(alert()).toContain("changed outside the app"));
    expect(onClose).not.toHaveBeenCalled();
    expect(box(/^Goal/).value).toBe("Grow.");
    answer = { ok: true, status: 200, data: { sha256: SAVED, label: "Goal G3" } };
    esc();
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(posts).toHaveLength(2);
  });

  it("an untouched or emptied form closes and writes nothing", async () => {
    const { posts, onClose } = rig("goals");
    await read();
    press("Edit Goal G1");
    await read();
    esc();
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    type(box(/^Goal/), "");
    esc();
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(2));
    expect(posts).toEqual([]);
  });

  it("the owner's seat sheet and another entry's Edit wait for what is typed to be saved", async () => {
    const { posts, onSeatSheet } = rig("goals", () => REFUSED);
    await read();
    type(box(/^Goal/), "Grow.");
    press("Boss seat sheet");
    await waitFor(() => expect(posts).toHaveLength(1));
    press("Edit Goal G1");
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(onSeatSheet).not.toHaveBeenCalled();
    expect(box(/^Goal/).value).toBe("Grow.");
  });

  it("a sheet that goes away saves what was typed, or says why it could not", async () => {
    const saved = rig("goals");
    await read();
    type(box(/^Goal/), "Grow.");
    saved.view.unmount();
    await waitFor(() => expect(saved.posts).toHaveLength(1));

    const incomplete = rig("guidance");
    await read();
    type(box(/^Note/), "Be brief.");
    incomplete.view.unmount();
    expect(incomplete.posts).toEqual([]);
    expect(incomplete.edits.getSnapshot().notice?.text).toBe("Your note was not saved: Choose the team or seat the note is for.");
  });

  it("a half-typed number or date on leaving is said and nothing is written", async () => {
    for (const [kind, button, control, why] of [
      ["guidance", "Edit Note N1", days, "Your note was not saved: Days is not a number."],
      ["goals", "Edit Goal G1", () => within(sheet()).getByLabelText("Ends"), "Your goal was not saved: The end date is not complete."],
    ] as const) {
      const { posts, edits, view } = rig(kind);
      await read();
      press(button);
      await read();
      // The browser gives what it cannot read as empty.
      Object.defineProperty(control(), "validity", { value: { badInput: true } });
      type(control(), "");
      fireEvent.keyUp(control(), { key: "e" });
      view.unmount();
      await read();
      expect(posts).toEqual([]);
      expect(edits.getSnapshot().notice?.text).toBe(why);
    }
  });

  // Story 5.36 (DR-491 1): a save pressed while a read is out sends the text
  // of the read that ends last, on the hash that read brought.
  it("a save that waits for a first read does not write an old field back over the second read's", async () => {
    const held: Array<(org: OrgDto) => void> = [];
    let hold = false;
    const posts: Sent[] = [];
    const api: Api = {
      get: async <T,>() =>
        (hold
          ? await new Promise<OrgDto>((give) => held.push(give)).then((data) => ({ ok: true, status: 200, data }))
          : { ok: true, status: 200, data: ORG }) as Answer<T>,
      post: async <T,>(path: string, body: unknown) => {
        posts.push({ path, body: body as Sent["body"] });
        return { ok: true, status: 200, data: { sha256: SAVED, label: "Goal G1" } } as Answer<T>;
      },
    };
    const edits = new EditsStore(api);
    render(<DirectionSheet api={api} kind="goals" seatId="boss" org={hatOrg} edits={edits} onClose={vi.fn()} onSeatSheet={vi.fn()} />);
    await read();
    press("Edit Goal G1");
    await read();
    type(box(/^Goal/), "Ship every day.");
    hold = true;
    await act(async () => edits.bump());
    press("Save");
    await read();
    await act(async () => edits.bump());
    // The first read ends with the file as it was; the second brings a newer target.
    await act(async () => held[0]!(ORG));
    await act(async () => held[1]!({ ...ORG, companySha256: SAVED, goals: [{ ...ORG.goals[0]!, target: "20" }, ORG.goals[1]!] }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body).toMatchObject({ id: "g1", goal: { text: "Ship every day.", target: "20" }, beforeSha256: SAVED });
  });

  // Story 5.36 (DR-491 3): Back with text typed after Save was pressed.
  it("text typed while a save is out is saved as an edit of the entry when the sheet goes away", async () => {
    let done: (answer: Answer<unknown>) => void = () => undefined;
    let first = true;
    const { posts, view } = rig("goals", () => {
      if (!first) return { ok: true, status: 200, data: { sha256: SAVED, label: "Goal G1" } };
      first = false;
      return new Promise((give) => (done = give));
    });
    await read();
    type(box(/^Goal/), "Grow.");
    press("Save");
    await read();
    type(box(/^Goal/), "Grow faster.");
    view.unmount();
    await act(async () => done({ ok: true, status: 200, data: { sha256: SAVED, label: "Goal G1" } }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.body).toMatchObject({ id: "g1", goal: { text: "Grow faster." }, beforeSha256: SAVED });
  });

  it("text typed while a save is out that cannot be saved on Back is said in the notice line", async () => {
    let done: (answer: Answer<unknown>) => void = () => undefined;
    const { posts, view, edits } = rig("guidance", () => new Promise((give) => (done = give)));
    await read();
    type(box(/^Note/), "Be brief.");
    type(pick(/^For/), "team:core");
    press("Save");
    await read();
    type(days(), "0");
    view.unmount();
    await act(async () => done({ ok: true, status: 200, data: { sha256: SAVED, label: "Note N2" } }));
    await read();
    expect(posts).toHaveLength(1);
    expect(edits.getSnapshot().notice?.text).toMatch(/^Your note was not saved: /);
  });

  // Story 5.36 (DR-491 2): a half-typed number is not in the draft, so only a new field drops it.
  it("Cancel edit gives a new number field, so a half-typed one does not stay", async () => {
    rig("guidance");
    await read();
    press("Edit Note N1");
    await read();
    const before = days();
    press("Cancel edit");
    await read();
    expect(days()).not.toBe(before);
    expect(days().value).toBe("");
  });

  it("text typed on an entry that is gone after an undo is added again, not lost", async () => {
    const { posts, server, edits } = rig("goals");
    await read();
    press("Edit Goal G2");
    await read();
    type(box(/^Goal/), "Answer in an hour.");
    server.org = { ...ORG, goals: [ORG.goals[0]!] };
    await act(async () => edits.bump());
    expect(box(/^Goal/).value).toBe("Answer in an hour.");
    press("Save");
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.body).toMatchObject({ id: null, goal: { text: "Answer in an hour.", team: "core" } });
  });
});
