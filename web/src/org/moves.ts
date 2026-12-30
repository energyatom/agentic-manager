// Story 5.10 (R3; EXPERIENCE "Org chart": ⌥↑, ⌥↓): where a seat goes one step up
// or down the chart, by the same rule the chart is drawn by.
import type { OrgDto } from "../api/generated/OrgDto";
import type { SeatDto } from "../api/generated/SeatDto";
import { HEAD_ROLE } from "./chart";

/** A move under another seat. */
export interface MoveUnder {
  kind: "move-seat";
  seat: string;
  under: string;
}

/** Whom `seat` reports to: the seat it names, else its team's Head. */
export function managerOf(org: OrgDto, seat: SeatDto): SeatDto | null {
  const named = org.seats.find((s) => s.id === seat.reportsTo && s.id !== seat.id);
  if (named !== undefined) return named;
  const heads = org.seats.filter((s) => s.team === seat.team && s.role === HEAD_ROLE);
  const head = heads.sort((a, b) => a.id.localeCompare(b.id))[0];
  return head === undefined || head.id === seat.id ? null : head;
}

/** ⌥↑: under its manager's own manager; null at the top. */
export function moveUp(org: OrgDto, seat: SeatDto): MoveUnder | null {
  const manager = managerOf(org, seat);
  const above = manager === null ? null : managerOf(org, manager);
  return above === null || above.id === seat.id ? null : { kind: "move-seat", seat: seat.id, under: above.id };
}

/** ⌥↓: under the seat to its left, or to its right when it is the first; null when it stands alone. */
export function moveDown(siblings: string[], id: string): MoveUnder | null {
  const at = siblings.indexOf(id);
  const under = siblings[at === 0 ? 1 : at - 1];
  return at < 0 || under === undefined ? null : { kind: "move-seat", seat: id, under };
}

/** Whether `seat` is `boss` or reports to it, however far down. */
export function isUnder(org: OrgDto, seat: SeatDto, boss: string): boolean {
  const seen = new Set<string>();
  for (let at: SeatDto | null = seat; at !== null && !seen.has(at.id); at = managerOf(org, at)) {
    if (at.id === boss) return true;
    seen.add(at.id);
  }
  return false;
}
