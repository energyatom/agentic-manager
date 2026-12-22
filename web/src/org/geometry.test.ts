// Story 5.2: the chart's box sizes agree with DESIGN.md's tokens, and the
// lines go where the boxes are (added after the red run).
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { buildChart } from "./chart";
import { arrange, HUMAN_SEAT_HEIGHT, SEAT_WIDTH } from "./geometry";
import { GAP_ROW } from "./layout";
import { bigOrg, sampleOrg } from "./testOrg";

const TOKENS = readFileSync(new URL("../styles/tokens.css", import.meta.url), "utf8");

describe("geometry", () => {
  it("draws a seat card as wide as DESIGN.md's seat-card-width token", () => {
    expect(TOKENS).toContain(`--seat-card-width: ${SEAT_WIDTH}px;`);
  });

  it("sizes a human seat's card to its content: shorter than an AI seat's, which has model and status rows", () => {
    // Owner check on PR 250: the Owner card was taller than its content in both views.
    const geometry = arrange(buildChart(sampleOrg, new Set(["core"])), GAP_ROW);
    const human = geometry.boxes.get("seat:boss")!;
    const ai = geometry.boxes.get("seat:lead")!;
    expect(human.height).toBe(HUMAN_SEAT_HEIGHT);
    expect(human.height).toBeLessThan(ai.height);
    expect(human.width).toBe(ai.width);
  });

  it("puts every node of the chart in a box, and one line to each node that has a parent", () => {
    const roots = buildChart(sampleOrg, new Set(["core"]));
    const geometry = arrange(roots, GAP_ROW);
    for (const id of ["seat:boss", "team:core", "seat:lead", "seat:m1", "seat:m2", "seat:m3", "team:support", "team:empty"]) {
      expect(geometry.boxes.has(id), id).toBe(true);
    }
    const lines = geometry.lines.map((l) => l.key).sort();
    expect(lines).toEqual(
      ["seat:boss->team:core", "seat:lead->seat:m1", "seat:lead->seat:m2", "seat:lead->seat:m3", "team:core->team:support"].sort(),
    );
  });

  it("an expanded team's seats lie inside its box, below its label", () => {
    const geometry = arrange(buildChart(bigOrg(12), new Set(["big"])), GAP_ROW);
    const team = geometry.boxes.get("team:big")!;
    for (const [id, box] of geometry.boxes) {
      if (!id.startsWith("seat:s") && id !== "seat:head") continue;
      expect(box.x, id).toBeGreaterThanOrEqual(team.x);
      expect(box.x + box.width, id).toBeLessThanOrEqual(team.x + team.width);
      expect(box.y, id).toBeGreaterThan(team.y);
      expect(box.y + box.height, id).toBeLessThanOrEqual(team.y + team.height);
    }
  });
});
