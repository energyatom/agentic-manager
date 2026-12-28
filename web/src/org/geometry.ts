// Story 5.2: the chart's boxes. Sizes are unitless CSS pixels; `SEAT_WIDTH`
// is DESIGN.md's `seat-card-width` (a test holds it equal to the token).
import { type ChartNode, firstCardId } from "./chart";
import { hasFact } from "./hats";
import { GAP_X, GAP_Y, layoutForest, type LayoutInput } from "./layout";

export const SEAT_WIDTH = 192;
export const SEAT_HEIGHT = 96;
/** A human seat has no model or status row: its card is its avatar row and the You badge (owner check on PR 250). */
export const HUMAN_SEAT_HEIGHT = 72;
/** A hat's card with a live fact under its badges (story 5.8). */
export const HAT_FACT_HEIGHT = 92;
export const TEAM_WIDTH = 288;
export const TEAM_HEIGHT = 104;
/** What a collapsed team's guidance strip adds to its box (story 5.8). */
export const TEAM_NOTE_HEIGHT = 32;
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
  if (n.seat?.human !== true) return SEAT_HEIGHT;
  return n.hat !== null && hasFact(n.hat) ? HAT_FACT_HEIGHT : HUMAN_SEAT_HEIGHT;
}

/**
 * The siblings as the layout takes them: the cards of one person's hats are
 * one box as wide as all of them, so nothing comes between them and they
 * never wrap apart. `hats` keeps the cards of each such box.
 */
function grouped(nodes: ChartNode[], input: (n: ChartNode) => LayoutInput, hats: Map<string, ChartNode[]>): LayoutInput[] {
  const out: LayoutInput[] = [];
  for (const n of nodes) {
    const first = firstCardId(n);
    const cards = n.id === first ? undefined : hats.get(first);
    const box = out.at(-1);
    if (cards === undefined || box === undefined) {
      if (n.hat !== null) hats.set(n.id, [n]);
      out.push(input(n));
      continue;
    }
    cards.push(n);
    box.width += GAP_X + SEAT_WIDTH;
    box.height = Math.max(box.height, seatHeight(n));
  }
  return out;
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
  const hats = new Map<string, ChartNode[]>();
  const outerInput = (n: ChartNode): LayoutInput => {
    const children = grouped(n.children, outerInput, hats);
    if (n.kind === "seat") return { id: n.id, width: SEAT_WIDTH, height: seatHeight(n), children };
    let width = TEAM_WIDTH;
    let height = TEAM_HEIGHT + (n.note === null ? 0 : TEAM_NOTE_HEIGHT);
    if (n.expanded) {
      const layout = layoutForest(grouped(n.inner, outerInput, hats));
      inner.set(n.id, layout);
      width = Math.max(TEAM_WIDTH, layout.width + 2 * CONTAINER_PAD);
      height = CONTAINER_HEADER + layout.height + CONTAINER_PAD;
    }
    return { id: n.id, width, height, children };
  };
  const layout = layoutForest(grouped(roots, outerInput, hats));
  const boxes = new Map<string, Box>();
  const lines: Line[] = [];
  /** Puts a placement's box down; a person's hats each get their own card of it. */
  const put = (p: { id: string } & Box) => {
    const { id, x, y, width, height } = p;
    const cards = hats.get(id);
    if (cards === undefined) boxes.set(id, { x, y, width, height });
    else cards.forEach((n, i) => boxes.set(n.id, { x: x + i * (SEAT_WIDTH + GAP_X), y, width: SEAT_WIDTH, height: seatHeight(n) }));
  };

  const addLines = (placements: ReturnType<typeof layoutForest>["placements"], at: (id: string) => Box) => {
    for (const p of placements) {
      if (p.parentId === null) continue;
      const siblings = placements.filter((q) => q.parentId === p.parentId);
      const top = Math.min(...siblings.map((q) => q.y));
      const left = Math.min(...siblings.map((q) => q.x));
      lines.push({ key: `${p.parentId}->${p.id}`, d: elbow(at(p.parentId), at(p.id), top, left, rowGap) });
    }
  };

  layout.placements.forEach(put);
  addLines(layout.placements, (id) => boxes.get(id)!);
  for (const [id, sub] of inner) {
    const container = boxes.get(id)!;
    const shifted = sub.placements.map((p) => ({
      ...p,
      x: container.x + CONTAINER_PAD + (container.width - 2 * CONTAINER_PAD - sub.width) / 2 + p.x,
      y: container.y + CONTAINER_HEADER + p.y,
    }));
    shifted.forEach(put);
    addLines(shifted, (pid) => boxes.get(pid)!);
  }
  return { boxes, lines, width: layout.width, height: layout.height };
}
