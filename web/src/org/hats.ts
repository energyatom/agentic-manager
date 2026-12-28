// Story 5.8 (EXPERIENCE.md Human seat card, Guidance note): what the card of
// each of the owner's hats says and opens, and the words of a goal and a
// note. Only the four hats named here have a live fact; a hat the project
// adds has its chip alone and opens the seat's own sheet.
import type { GoalDto } from "../api/generated/GoalDto";
import type { GuidanceDto } from "../api/generated/GuidanceDto";
import type { HatDto } from "../api/generated/HatDto";
import type { OrgDto } from "../api/generated/OrgDto";

/** How many Inbox items wait for a decision, of the two kinds a hat counts. */
export interface OpenItems {
  review: number;
  proposal: number;
}

/** What Return on a hat's card opens; `later` is a page that is not built yet. */
export type HatOpens = "goals" | "guidance" | "later" | "seat";

const OPENS = new Map<string, HatOpens>([
  ["ceo", "goals"],
  ["vision-creator", "guidance"],
  ["reviewer", "later"],
  ["developer", "later"],
]);

export function opensOf(hat: HatDto | null): HatOpens {
  return (hat === null ? undefined : OPENS.get(hat.id)) ?? "seat";
}

/** Whether the hat's card has a live fact (it is taller for it). */
export function hasFact(hat: HatDto): boolean {
  return OPENS.has(hat.id);
}

/** "Goal G1 · this quarter", or "Goal G1" with no period. */
export function goalWords(goal: GoalDto): string {
  return goal.period === null ? goal.label : `${goal.label} · this ${goal.period}`;
}

/** "30 days left"; null for a note that never expires. */
export function daysWords(note: GuidanceDto): string | null {
  if (note.daysLeft === null) return null;
  return note.daysLeft === 1 ? "1 day left" : `${note.daysLeft} days left`;
}

/** `words`, then the note's days left when it has any. */
export function withDays(words: string, note: GuidanceDto): string {
  const days = daysWords(note);
  return days === null ? words : `${words} · ${days}`;
}

/** The live fact of `hat`; null when it has none. `items` is null until the Inbox was read. */
export function hatFact(hat: HatDto, org: OrgDto, items: OpenItems | null): string | null {
  switch (hat.id) {
    case "ceo": {
      const [first] = org.goals;
      if (first === undefined) return "No goal yet";
      return org.goals.length === 1 ? goalWords(first) : `${org.goals.length} goals`;
    }
    case "vision-creator": {
      const count = org.guidance.length;
      if (count === 0) return "No guidance notes";
      return count === 1 ? "1 guidance note" : `${count} guidance notes`;
    }
    case "reviewer":
      if (items === null) return "Inbox not read yet";
      return items.review === 0 ? "Nothing to review yet" : `${items.review} to review`;
    case "developer":
      if (items === null) return "Inbox not read yet";
      if (items.proposal === 0) return "No proposals waiting";
      return items.proposal === 1 ? "1 proposal waiting" : `${items.proposal} proposals waiting`;
    default:
      return null;
  }
}

/** The fact as the card's accessible name says it: a single goal with its text. */
export function hatFactName(hat: HatDto, org: OrgDto, items: OpenItems | null): string | null {
  const fact = hatFact(hat, org, items);
  return hat.id === "ceo" && org.goals.length === 1 ? `${fact}: ${org.goals[0]!.text}` : fact;
}

/** The open review and proposal items of `GET /api/v1/inbox`'s answer. */
export function countOpen(items: unknown): OpenItems | null {
  if (!Array.isArray(items)) return null;
  const open = (kind: string) =>
    items.filter((i: { kind?: unknown; status?: unknown } | null) => i?.kind === kind && i.status === "open").length;
  return { review: open("review"), proposal: open("proposal") };
}
