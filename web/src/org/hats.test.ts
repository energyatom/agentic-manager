// Story 5.8: one card for each of the owner's hats, where the cards stand and
// what each says. Added after the red run (web/e2e/human-seats.spec.ts).
import { describe, expect, it } from "vitest";
import type { GoalDto } from "../api/generated/GoalDto";
import type { GuidanceDto } from "../api/generated/GuidanceDto";
import type { OrgDto } from "../api/generated/OrgDto";
import { buildChart, firstCardId, visibleOrder } from "./chart";
import { arrange, HAT_FACT_HEIGHT, HUMAN_SEAT_HEIGHT, SEAT_WIDTH, TEAM_HEIGHT, TEAM_NOTE_HEIGHT } from "./geometry";
import { countOpen, hatFact, hatFactName, opensOf, withDays } from "./hats";
import { GAP_ROW, GAP_X } from "./layout";
import { hatOrg, sampleOrg, seat } from "./testOrg";

const goal = (over: Partial<GoalDto> = {}): GoalDto => ({
  id: "g1",
  label: "Goal G1",
  text: "Ship every week.",
  team: null,
  target: null,
  period: "quarter",
  ends: null,
  ...over,
});
const note = (over: Partial<GuidanceDto> = {}): GuidanceDto => ({
  id: "n1",
  label: "Note N1",
  text: "State confidence.",
  team: "core",
  seat: null,
  daysLeft: 30,
  ...over,
});
const HAT_IDS = ["seat:boss", "seat:boss/hat:vision-creator", "seat:boss/hat:reviewer", "seat:boss/hat:developer", "seat:boss/hat:chair"];

describe("the hats in the chart", () => {
  it("are one card each, side by side as siblings, and only the first has what hangs below", () => {
    const roots = buildChart(hatOrg, new Set());
    expect(roots.map((n) => n.id)).toEqual([...HAT_IDS, "team:empty"]);
    expect(roots.map((n) => n.hat?.id ?? null)).toEqual(["ceo", "vision-creator", "reviewer", "developer", "chair", null]);
    expect(roots.map((n) => n.children.length)).toEqual([1, 0, 0, 0, 0, 0]);
    expect(firstCardId(roots[4]!)).toBe("seat:boss");
  });

  it("are not drawn for an AI seat, and a company with none keeps its one card", () => {
    const ai = visibleOrder(buildChart(hatOrg, new Set(["core"]))).filter((n) => n.seat?.human === false);
    expect(ai.map((n) => n.id)).toEqual(["seat:lead", "seat:m1", "seat:m2", "seat:m3"]);
    expect(ai.every((n) => n.hat === null)).toBe(true);
    expect(buildChart(sampleOrg, new Set())[0]!.hat).toBeNull();
  });

  it("show only on the seat that wears them, inside a team too", () => {
    const org: OrgDto = {
      ...hatOrg,
      seats: [...hatOrg.seats, seat("me", { name: "Me", role: "Human seat", team: "core", reportsTo: "lead", human: true })],
      hats: hatOrg.hats.map((hat) => (["reviewer", "chair"].includes(hat.id) ? { ...hat, seat: "me" } : hat)),
    };
    const roots = buildChart(org, new Set(["core"]));
    expect(roots.map((n) => n.hat?.id ?? null)).toEqual(["ceo", "vision-creator", "developer", null]);
    const core = roots[0]!.children[0]!;
    const cards = core.inner[0]!.children.filter((n) => n.seat?.id === "me");
    expect(cards.map((n) => [n.id, n.hat?.id])).toEqual([
      ["seat:me", "reviewer"],
      ["seat:me/hat:chair", "chair"],
    ]);
    const { boxes } = arrange(buildChart(org, new Set(["core"])), GAP_ROW);
    const mine = [...boxes].filter(([id]) => id.startsWith("seat:me"));
    expect(new Set(mine.map(([, box]) => box.y)).size, "never wrapped apart").toBe(1);
  });

  it("leave a person who wears none with one plain card, and a hat nobody wears is not drawn", () => {
    const org: OrgDto = { ...hatOrg, hats: hatOrg.hats.map((hat) => ({ ...hat, seat: null })) };
    const roots = buildChart(org, new Set());
    expect(roots.map((n) => n.id)).toEqual(["seat:boss", "team:empty"]);
    expect(roots[0]!.hat).toBeNull();
  });

  it("are laid next to each other in one row, whatever is below them, each as tall as what it says", () => {
    for (const expanded of [new Set<string>(), new Set(["core"])]) {
      const { boxes, width } = arrange(buildChart(hatOrg, expanded), GAP_ROW);
      const cards = HAT_IDS.map((id) => boxes.get(id)!);
      cards.slice(1).forEach((box, i) => {
        expect(box.x).toBe(cards[i]!.x + SEAT_WIDTH + GAP_X);
        expect(box.y).toBe(cards[0]!.y);
      });
      expect(cards.map((box) => box.height)).toEqual([...Array(4).fill(HAT_FACT_HEIGHT), HUMAN_SEAT_HEIGHT]);
      for (const box of boxes.values()) expect(box.x + box.width).toBeLessThanOrEqual(width);
    }
  });
});

describe("a team's note", () => {
  it("is the newest one on that team, not one on a seat or another team, and makes room for itself", () => {
    const org = {
      ...hatOrg,
      guidance: [note(), note({ id: "n2", label: "Note N2" }), note({ id: "n3", team: null, seat: "m1" }), note({ id: "n4", team: "support" })],
    };
    const core = buildChart(org, new Set())[0]!.children[0]!;
    expect(core.note?.id).toBe("n2");
    expect(core.children[0]!.note?.id).toBe("n4");
    expect(arrange(buildChart(org, new Set()), GAP_ROW).boxes.get("team:core")!.height).toBe(TEAM_HEIGHT + TEAM_NOTE_HEIGHT);
    expect(arrange(buildChart(hatOrg, new Set()), GAP_ROW).boxes.get("team:core")!.height).toBe(TEAM_HEIGHT);
  });
});

describe("the words", () => {
  const [ceo, vision, reviewer, developer, chair] = hatOrg.hats;

  it("of the CEO: no goal, one with its period and, in the name, its text, or how many", () => {
    expect(hatFact(ceo!, hatOrg, null)).toBe("No goal yet");
    const one = { ...hatOrg, goals: [goal()] };
    expect(hatFact(ceo!, one, null)).toBe("Goal G1 · this quarter");
    expect(hatFactName(ceo!, one, null)).toBe("Goal G1 · this quarter: Ship every week.");
    expect(hatFact(ceo!, { ...hatOrg, goals: [goal({ period: null })] }, null)).toBe("Goal G1");
    expect(hatFactName(ceo!, { ...hatOrg, goals: [goal(), goal({ id: "g2" })] }, null)).toBe("2 goals");
  });

  it("of the other hats", () => {
    expect(hatFact(vision!, hatOrg, null)).toBe("No guidance notes");
    expect(hatFact(vision!, { ...hatOrg, guidance: [note()] }, null)).toBe("1 guidance note");
    expect(hatFact(vision!, { ...hatOrg, guidance: [note(), note()] }, null)).toBe("2 guidance notes");
    expect(hatFact(reviewer!, hatOrg, { review: 0, proposal: 1 })).toBe("Nothing to review yet");
    expect(hatFact(developer!, hatOrg, { review: 0, proposal: 1 })).toBe("1 proposal waiting");
    expect(hatFact(chair!, hatOrg, null)).toBeNull();
    expect([ceo!, vision!, reviewer!, developer!, chair!, null].map(opensOf)).toEqual(["goals", "guidance", "later", "later", "seat", "seat"]);
  });

  it("of a note's days", () => {
    expect(withDays("Words", note())).toBe("Words · 30 days left");
    expect(withDays("Words", note({ daysLeft: 1 }))).toBe("Words · 1 day left");
    expect(withDays("Words", note({ daysLeft: null }))).toBe("Words");
  });

  it("count nothing from an answer that is not a list", () => {
    expect(countOpen({})).toBeNull();
    expect(countOpen([null, { kind: "review", status: "open" }])).toEqual({ review: 1, proposal: 0 });
  });
});
