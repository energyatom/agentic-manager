// Story 5.2 (D6): how the config's teams and seats become the chart's tree.
//
// A seat's parent is the seat it reports to, else its team's Head, else none.
// A team hangs under the seat its head reports to (else under its parent
// team, else it is a root). A team whose only seat is a Human seat is drawn
// as that seat's card (the Owner above the departments). A team is a box
// when collapsed and a container of its seat tree when expanded; the teams
// that hang below it stay below it.
//
// Story 5.8: a Human seat is one card for each hat it wears (a hat names its
// seat). The first keeps the seat's id and what hangs below it; the others
// stand beside it, as its siblings. With no hats it is the one card it was.
import type { GuidanceDto } from "../api/generated/GuidanceDto";
import type { HatDto } from "../api/generated/HatDto";
import type { OrgDto } from "../api/generated/OrgDto";
import type { SeatDto } from "../api/generated/SeatDto";
import type { TeamDto } from "../api/generated/TeamDto";

export interface ChartNode {
  /** `seat:<id>`, `seat:<id>/hat:<hat id>` (a later hat's card) or `team:<id>`. */
  id: string;
  kind: "seat" | "team";
  seat: SeatDto | null;
  team: TeamDto | null;
  /** The hat this card shows; null for an AI seat, a team, or when none is declared. */
  hat: HatDto | null;
  /** The newest active guidance note on this team; null for a seat. */
  note: GuidanceDto | null;
  /** A team that shows its seats (it has some and was expanded). */
  expanded: boolean;
  /** An expanded team's seat tree (roots); a seat's reports in its team. */
  inner: ChartNode[];
  /** What hangs below: the teams under a seat card or a team. */
  children: ChartNode[];
}

export const HEAD_ROLE = "Head";

function node(kind: ChartNode["kind"], key: string, seat: SeatDto | null, team: TeamDto | null): ChartNode {
  return { id: `${kind}:${key}`, kind, seat, team, hat: null, note: null, expanded: false, inner: [], children: [] };
}

/** `n`, then a card for each hat its seat wears after the first. */
function withHats(n: ChartNode, hats: HatDto[]): ChartNode[] {
  if (n.seat?.human !== true) return [n];
  const [first, ...rest] = hats.filter((hat) => hat.seat === n.seat!.id);
  if (first === undefined) return [n];
  n.hat = first;
  return [n, ...rest.map((hat) => ({ ...node("seat", `${n.seat!.id}/hat:${hat.id}`, n.seat, null), hat }))];
}

/** The card of `n`'s seat that has what hangs below it: `n` itself but for a later hat's card. */
export function firstCardId(n: ChartNode): string {
  return n.kind === "seat" ? `seat:${n.seat!.id}` : n.id;
}

/** The seat tree of one team: its roots and each seat's reports, in id order. */
interface TeamShape {
  roots: SeatDto[];
  reports: Map<string, SeatDto[]>;
}

export function buildChart(org: OrgDto, expanded: ReadonlySet<string>): ChartNode[] {
  const seatsById = new Map(org.seats.map((s) => [s.id, s]));
  const byTeam = new Map<string, SeatDto[]>();
  for (const s of [...org.seats].sort((a, b) => a.id.localeCompare(b.id))) {
    const list = byTeam.get(s.team) ?? [];
    list.push(s);
    byTeam.set(s.team, list);
  }
  const head = (team: string): SeatDto | null => (byTeam.get(team) ?? []).find((s) => s.role === HEAD_ROLE) ?? null;
  const parentSeat = (s: SeatDto): SeatDto | null => {
    const named = s.reportsTo === null ? undefined : seatsById.get(s.reportsTo);
    if (named !== undefined && named.id !== s.id) return named;
    const h = head(s.team);
    return h !== null && h.id !== s.id ? h : null;
  };
  const bare = (team: string): boolean => {
    const seats = byTeam.get(team) ?? [];
    return seats.length === 1 && seats[0]!.human;
  };

  const shapes = new Map<string, TeamShape>();
  const shapeOf = (team: string): TeamShape => {
    const found = shapes.get(team);
    if (found !== undefined) return found;
    const seats = byTeam.get(team) ?? [];
    const reports = new Map<string, SeatDto[]>();
    const roots: SeatDto[] = [];
    for (const s of seats) {
      const p = parentSeat(s);
      if (p !== null && p.team === team) reports.set(p.id, [...(reports.get(p.id) ?? []), s]);
      else roots.push(s);
    }
    // Seats that report to each other in a loop are reached from no root:
    // the first of them becomes a root so none is lost.
    const reached = new Set<string>();
    const walk = (s: SeatDto) => {
      if (reached.has(s.id)) return;
      reached.add(s.id);
      for (const r of reports.get(s.id) ?? []) walk(r);
    };
    roots.forEach(walk);
    for (const s of seats) {
      if (!reached.has(s.id)) {
        roots.push(s);
        walk(s);
      }
    }
    const shape = { roots, reports };
    shapes.set(team, shape);
    return shape;
  };

  const nodes = new Map<string, ChartNode>();
  for (const team of org.teams) {
    const seats = byTeam.get(team.id) ?? [];
    if (bare(team.id)) nodes.set(team.id, node("seat", seats[0]!.id, seats[0]!, null));
    else {
      const note = org.guidance.filter((g) => g.team === team.id).at(-1) ?? null;
      nodes.set(team.id, { ...node("team", team.id, null, team), note });
    }
  }
  // Seats whose team is not declared are not drawn (the config loader refuses them).
  const outerOf = (s: SeatDto): ChartNode | undefined => nodes.get(s.team);

  // Where each team hangs: under the seat its roots report to outside the
  // team, else under its parent team, else nowhere (a root).
  const attach = new Map<string, ChartNode>();
  for (const team of org.teams) {
    const self = nodes.get(team.id)!;
    let target: ChartNode | undefined;
    for (const r of shapeOf(team.id).roots) {
      const p = parentSeat(r);
      if (p !== null && p.team !== team.id) {
        target = outerOf(p);
        if (target !== undefined) break;
      }
    }
    if (target === undefined && team.parent !== null && team.parent !== team.id) {
      target = nodes.get(team.parent);
    }
    if (target !== undefined && target !== self) attach.set(team.id, target);
  }
  // A loop of teams hanging on each other would draw none of them: cut it at the first team.
  for (const team of org.teams) {
    const seen = new Set<string>([team.id]);
    let at = attach.get(team.id);
    while (at !== undefined) {
      const owner = at.kind === "seat" ? at.seat!.team : at.team!.id;
      if (seen.has(owner)) {
        attach.delete(team.id);
        break;
      }
      seen.add(owner);
      at = attach.get(owner);
    }
  }

  // A seat's reports in its team are its children, drawn below it; `seen`
  // keeps a loop of seats that report to each other from running forever.
  const seatNode = (s: SeatDto, shape: TeamShape, seen: Set<string>): ChartNode => {
    seen.add(s.id);
    const n = node("seat", s.id, s, null);
    n.children = (shape.reports.get(s.id) ?? [])
      .filter((r) => !seen.has(r.id))
      .flatMap((r) => withHats(seatNode(r, shape, seen), org.hats));
    return n;
  };

  const roots: ChartNode[] = [];
  for (const team of org.teams) {
    const self = nodes.get(team.id)!;
    if (self.kind === "team" && expanded.has(team.id) && (byTeam.get(team.id) ?? []).length > 0) {
      const shape = shapeOf(team.id);
      self.expanded = true;
      const seen = new Set<string>();
      self.inner = shape.roots
        .filter((r) => !seen.has(r.id))
        .flatMap((r) => withHats(seatNode(r, shape, seen), org.hats));
    }
    const parent = attach.get(team.id);
    (parent === undefined ? roots : parent.children).push(...withHats(self, org.hats));
  }
  return roots;
}

/** Every node in reading order: a node, the seats inside it, then what hangs below it. */
export function visibleOrder(roots: ChartNode[]): ChartNode[] {
  const out: ChartNode[] = [];
  const walk = (n: ChartNode) => {
    out.push(n);
    n.inner.forEach(walk);
    n.children.forEach(walk);
  };
  roots.forEach(walk);
  return out;
}

/** The letters in an avatar: the last part of the name, its first letter and its digits. */
export function initialsOf(name: string): string {
  const last = name.split("-").pop() ?? "";
  const match = /^[A-Za-z]\d*/.exec(last);
  if (match !== null) return match[0].toUpperCase();
  const first = [...last.trim()][0];
  return first === undefined ? "?" : first.toUpperCase();
}
