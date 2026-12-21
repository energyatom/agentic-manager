// Story 5.2: how the config's teams and seats become the chart's tree
// (plan D6). Written first.
import { describe, expect, it } from "vitest";
import { buildChart, type ChartNode, initialsOf, visibleOrder } from "./chart";
import { bigOrg, sampleOrg } from "./testOrg";

function shape(nodes: ChartNode[]): unknown {
  return nodes.map((n) => [n.id, n.expanded, shape(n.inner), shape(n.children)]);
}

describe("buildChart", () => {
  it("draws a team of one human as that human's card, with the teams under it", () => {
    const roots = buildChart(sampleOrg, new Set());
    // `empty` has no seat, so it is a root box of its own.
    expect(roots.map((r) => r.id)).toEqual(["seat:boss", "team:empty"]);
    const boss = roots[0]!;
    expect(boss.kind).toBe("seat");
    expect(boss.children.map((c) => c.id)).toEqual(["team:core"]);
  });

  it("hangs a team under the seat its head reports to, and a team whose head reports into another team under that team", () => {
    const roots = buildChart(sampleOrg, new Set());
    const core = roots[0]!.children[0]!;
    expect(core.kind).toBe("team");
    expect(core.children.map((c) => c.id)).toEqual(["team:support"]);
  });

  it("collapsed: a team has no seats inside; expanded: its seats are a tree under its head", () => {
    const collapsed = buildChart(sampleOrg, new Set()).at(0)!.children[0]!;
    expect(collapsed.expanded).toBe(false);
    expect(collapsed.inner).toEqual([]);
    const open = buildChart(sampleOrg, new Set(["core"])).at(0)!.children[0]!;
    expect(open.expanded).toBe(true);
    expect(open.inner.map((n) => n.id)).toEqual(["seat:lead"]);
    expect(open.inner[0]!.children.map((n) => n.id)).toEqual(["seat:m1", "seat:m2", "seat:m3"]);
  });

  it("keeps the teams that hang below an expanded team", () => {
    const open = buildChart(sampleOrg, new Set(["core"])).at(0)!.children[0]!;
    expect(open.children.map((c) => c.id)).toEqual(["team:support"]);
  });

  it("an empty team is a box that cannot expand", () => {
    const empty = buildChart(sampleOrg, new Set(["empty"])).find((n) => n.id === "team:empty")!;
    expect(empty.expanded).toBe(false);
    expect(empty.inner).toEqual([]);
  });

  it("puts a seat that names nobody under its team's head", () => {
    const org = bigOrg(3);
    const big = buildChart(org, new Set(["big"])).at(0)!.children[0]!;
    expect(big.inner.map((n) => n.id)).toEqual(["seat:head"]);
    expect(big.inner[0]!.children.map((n) => n.id)).toEqual(["seat:s1", "seat:s2", "seat:s3"]);
  });

  it("is deterministic and ignores an expanded id that is not a team", () => {
    expect(shape(buildChart(sampleOrg, new Set(["core", "nope"])))).toEqual(
      shape(buildChart(sampleOrg, new Set(["core"]))),
    );
  });

  it("does not loop on seats that report to each other", () => {
    const org = structuredClone(sampleOrg);
    org.seats.find((s) => s.id === "lead")!.reportsTo = "m1";
    org.seats.find((s) => s.id === "m1")!.reportsTo = "lead";
    const all = new Set(["core", "support"]);
    const count = (nodes: ChartNode[]): number =>
      nodes.reduce((n, c) => n + 1 + count(c.inner) + count(c.children), 0);
    expect(count(buildChart(org, all))).toBeLessThan(40);
  });
});

describe("visibleOrder", () => {
  it("lists nodes top down: a team, its seats, then what hangs below it", () => {
    const ids = visibleOrder(buildChart(sampleOrg, new Set(["core"]))).map((n) => n.id);
    expect(ids).toEqual([
      "seat:boss",
      "team:core",
      "seat:lead",
      "seat:m1",
      "seat:m2",
      "seat:m3",
      "team:support",
      "team:empty",
    ]);
  });
});

describe("initialsOf", () => {
  it("takes the last part of a name, its first letter and any digits", () => {
    expect(initialsOf("Team-R9")).toBe("R9");
    expect(initialsOf("Boss")).toBe("B");
    expect(initialsOf("")).toBe("?");
  });
});
