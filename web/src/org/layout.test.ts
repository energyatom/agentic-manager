// Story 5.2: the tidy tree's rules (ticket: more than 5 reports wrap in rows
// of 5; Fit shows 30 seats whole at 1440x900). Written first.
import { describe, expect, it } from "vitest";
import { fitZoom, GAP_X, layoutForest, type LayoutInput, MAX_ROW_WIDTH, WRAP, ZOOM_MAX, ZOOM_MIN, zoomBy } from "./layout";

const W = 192;
const H = 96;

function leaf(id: string): LayoutInput {
  return { id, width: W, height: H, children: [] };
}
function node(id: string, count: number): LayoutInput {
  return { id, width: W, height: H, children: Array.from({ length: count }, (_, i) => leaf(`${id}.${i}`)) };
}
function at(layout: ReturnType<typeof layoutForest>, id: string) {
  const found = layout.placements.find((p) => p.id === id);
  if (found === undefined) throw new Error(`no placement for ${id}`);
  return found;
}
function overlap(a: { x: number; y: number; width: number; height: number }, b: typeof a): boolean {
  return a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
}

describe("layoutForest", () => {
  it("rows hold at most five reports", () => {
    expect(WRAP).toBe(5);
  });

  it("centres a parent over its children and puts the children below it", () => {
    const layout = layoutForest([node("p", 3)]);
    const parent = at(layout, "p");
    const kids = [0, 1, 2].map((i) => at(layout, `p.${i}`));
    expect(kids[0]!.y).toBeGreaterThan(parent.y + parent.height);
    expect(new Set(kids.map((k) => k.y)).size).toBe(1);
    const left = Math.min(...kids.map((k) => k.x));
    const right = Math.max(...kids.map((k) => k.x + k.width));
    expect(parent.x + parent.width / 2).toBeCloseTo((left + right) / 2, 5);
    expect(kids[1]!.x - (kids[0]!.x + W)).toBe(GAP_X);
  });

  it("wraps seven reports into a row of five and a row of two", () => {
    const layout = layoutForest([node("p", 7)]);
    const ys = [...new Set([0, 1, 2, 3, 4, 5, 6].map((i) => at(layout, `p.${i}`).y))].sort((a, b) => a - b);
    expect(ys).toHaveLength(2);
    const firstRow = [0, 1, 2, 3, 4].filter((i) => at(layout, `p.${i}`).y === ys[0]);
    expect(firstRow).toHaveLength(5);
    expect(at(layout, "p.5").y).toBe(ys[1]);
    expect(at(layout, "p.6").y).toBe(ys[1]);
  });

  it("five reports stay in one row", () => {
    const layout = layoutForest([node("p", 5)]);
    expect(new Set([0, 1, 2, 3, 4].map((i) => at(layout, `p.${i}`).y)).size).toBe(1);
  });

  it("never overlaps two nodes and keeps every node inside the layout's size", () => {
    const tree: LayoutInput = {
      id: "r",
      width: W,
      height: H,
      children: [node("a", 6), node("b", 2), node("c", 0), node("d", 9)],
    };
    const layout = layoutForest([tree]);
    for (const a of layout.placements) {
      expect(a.x).toBeGreaterThanOrEqual(0);
      expect(a.y).toBeGreaterThanOrEqual(0);
      expect(a.x + a.width).toBeLessThanOrEqual(layout.width);
      expect(a.y + a.height).toBeLessThanOrEqual(layout.height);
      for (const b of layout.placements) if (a !== b) expect(overlap(a, b), `${a.id} / ${b.id}`).toBe(false);
    }
  });

  it("starts a new row before a sibling that would run the row past the row limit", () => {
    // Added after the red run (the frame-rate measure showed three expanded teams in one row
    // are 3,000 pixels wide): wide siblings stack, narrow ones keep rows of five.
    const wide = (id: string): LayoutInput => ({ id, width: 1000, height: H, children: [] });
    const layout = layoutForest([{ id: "p", width: W, height: H, children: [wide("a"), wide("b"), wide("c")] }]);
    expect(new Set(["a", "b", "c"].map((id) => at(layout, id).y)).size).toBe(3);
    expect(layout.width).toBeLessThanOrEqual(MAX_ROW_WIDTH);
    const narrow = layoutForest([node("q", 5)]);
    expect(new Set([0, 1, 2, 3, 4].map((i) => at(narrow, `q.${i}`).y)).size).toBe(1);
  });

  it("lays several roots side by side and names each node's parent", () => {
    const layout = layoutForest([node("a", 1), node("b", 1)]);
    expect(at(layout, "a").parentId).toBeNull();
    expect(at(layout, "a.0").parentId).toBe("a");
    expect(at(layout, "b").x).toBeGreaterThan(at(layout, "a").x + W);
    expect(at(layout, "a").y).toBe(at(layout, "b").y);
  });

  it("is the same twice and an empty forest is empty", () => {
    expect(layoutForest([node("a", 4)])).toEqual(layoutForest([node("a", 4)]));
    expect(layoutForest([])).toEqual({ placements: [], width: 0, height: 0 });
  });
});

describe("Fit and zoom", () => {
  it("shows a 30-seat chart whole in a 1440x900 window", () => {
    // A human over three teams of ten seats (a head with nine), expanded.
    const team = (n: string): LayoutInput => ({
      id: n,
      width: W,
      height: H,
      children: Array.from({ length: 9 }, (_, i) => leaf(`${n}.${i}`)),
    });
    const layout = layoutForest([{ id: "boss", width: W, height: H, children: [team("t1"), team("t2"), team("t3")] }]);
    expect(layout.placements).toHaveLength(31);
    const view = { width: 1440 - 216, height: 900 - 48 };
    const zoom = fitZoom({ width: layout.width, height: layout.height }, view);
    expect(zoom).toBeGreaterThanOrEqual(ZOOM_MIN);
    expect(zoom).toBeLessThanOrEqual(1);
    expect(layout.width * zoom).toBeLessThanOrEqual(view.width);
    expect(layout.height * zoom).toBeLessThanOrEqual(view.height);
  });

  it("never enlarges a small chart past 100%", () => {
    expect(fitZoom({ width: 300, height: 200 }, { width: 1200, height: 800 })).toBe(1);
  });

  it("keeps zoom between its limits, one step at a time", () => {
    expect(zoomBy(1, 1)).toBeGreaterThan(1);
    expect(zoomBy(1, -1)).toBeLessThan(1);
    expect(zoomBy(ZOOM_MAX, 1)).toBe(ZOOM_MAX);
    expect(zoomBy(ZOOM_MIN, -1)).toBe(ZOOM_MIN);
  });
});
