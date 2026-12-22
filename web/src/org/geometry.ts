// Story 5.2: the chart's boxes. Sizes are unitless CSS pixels; `SEAT_WIDTH`
// is DESIGN.md's `seat-card-width` (a test holds it equal to the token).
import type { ChartNode } from "./chart";
import { GAP_X, GAP_Y, layoutForest, type LayoutInput } from "./layout";

export const SEAT_WIDTH = 192;
export const SEAT_HEIGHT = 96;
/** A human seat has no model or status row: its card is its avatar row and the You badge (owner check on PR 250). */
export const HUMAN_SEAT_HEIGHT = 72;
export const TEAM_WIDTH = 288;
export const TEAM_HEIGHT = 104;
/** Room around the seats inside an expanded team, and its label row. */
export const CONTAINER_PAD = 16;
export const CONTAINER_HEADER = 36;

export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Line {
  /** `parent->child` */
  key: string;
  d: string;
}

export interface ChartGeometry {
  boxes: Map<string, Box>;
  lines: Line[];
  width: number;
  height: number;
}

function seatHeight(n: ChartNode): number {
  return n.seat?.human === true ? HUMAN_SEAT_HEIGHT : SEAT_HEIGHT;
}

function seatInput(n: ChartNode): LayoutInput {
  return { id: n.id, width: SEAT_WIDTH, height: seatHeight(n), children: n.children.map(seatInput) };
}

/** An elbow from a parent's bottom centre to a child's top centre. */
function elbow(parent: Box, child: Box, firstRowTop: number, railX: number, rowGap: number): string {
  const px = parent.x + parent.width / 2;
  const py = parent.y + parent.height;
  const cx = child.x + child.width / 2;
  if (child.y === firstRowTop) return `M${px} ${py}V${child.y - GAP_Y / 2}H${cx}V${child.y}`;
  // A child on a later row is reached round the left of the rows above it, so
  // its line never runs through a card or an expanded team.
  const rail = railX - GAP_X / 2;
  return `M${px} ${py}V${firstRowTop - GAP_Y / 2}H${rail}V${child.y - rowGap}H${cx}V${child.y}`;
}

export function arrange(roots: ChartNode[], rowGap: number): ChartGeometry {
  const inner = new Map<string, ReturnType<typeof layoutForest>>();
  const outerInput = (n: ChartNode): LayoutInput => {
    if (n.kind === "seat") {
      return { id: n.id, width: SEAT_WIDTH, height: seatHeight(n), children: n.children.map(outerInput) };
    }
    let width = TEAM_WIDTH;
    let height = TEAM_HEIGHT;
    if (n.expanded) {
      const layout = layoutForest(n.inner.map(seatInput));
      inner.set(n.id, layout);
      width = Math.max(TEAM_WIDTH, layout.width + 2 * CONTAINER_PAD);
      height = CONTAINER_HEADER + layout.height + CONTAINER_PAD;
    }
    return { id: n.id, width, height, children: n.children.map(outerInput) };
  };
  const layout = layoutForest(roots.map(outerInput));
  const boxes = new Map<string, Box>();
  const lines: Line[] = [];

  const addLines = (placements: ReturnType<typeof layoutForest>["placements"], at: (id: string) => Box) => {
    for (const p of placements) {
      if (p.parentId === null) continue;
      const siblings = placements.filter((q) => q.parentId === p.parentId);
      const top = Math.min(...siblings.map((q) => q.y));
      const left = Math.min(...siblings.map((q) => q.x));
      lines.push({ key: `${p.parentId}->${p.id}`, d: elbow(at(p.parentId), at(p.id), top, left, rowGap) });
    }
  };

  for (const p of layout.placements) boxes.set(p.id, { x: p.x, y: p.y, width: p.width, height: p.height });
  addLines(layout.placements, (id) => boxes.get(id)!);
  for (const [id, sub] of inner) {
    const container = boxes.get(id)!;
    const shifted = sub.placements.map((p) => ({
      ...p,
      x: container.x + CONTAINER_PAD + (container.width - 2 * CONTAINER_PAD - sub.width) / 2 + p.x,
      y: container.y + CONTAINER_HEADER + p.y,
    }));
    for (const p of shifted) boxes.set(p.id, { x: p.x, y: p.y, width: p.width, height: p.height });
    addLines(shifted, (pid) => boxes.get(pid)!);
  }
  return { boxes, lines, width: layout.width, height: layout.height };
}
