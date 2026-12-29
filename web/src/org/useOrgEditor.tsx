// Story 5.10 (EXPERIENCE "Org chart", "Seat card", "Add-seat popover"): what
// adds, moves and removes seats and teams on the org chart. Every change is one
// POST; the server decides whether it needs the two-step confirmation, which
// `EditsStore.run` waits for. The chart is drawn again from what was written.
import { type KeyboardEvent, type ReactNode, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { OrgChangeDto } from "../api/generated/OrgChangeDto";
import type { OrgChangedDto } from "../api/generated/OrgChangedDto";
import type { OrgDto } from "../api/generated/OrgDto";
import type { SeatDto } from "../api/generated/SeatDto";
import type { TeamDto } from "../api/generated/TeamDto";
import type { EditsStore } from "../sheet/edits";
import type { ChartNode } from "./chart";
import { isUnder, managerOf, moveDown, moveUp } from "./moves";
import { AddSeat, AddTeam, CardMenu, type MenuItem, MoveTo, RemoveSeat } from "./OrgDialogs";

const CHANGE_PATH = "/api/v1/org/change";

export interface OrgEditing {
  api: Api;
  edits: EditsStore;
  onAccounts(): void;
}

/** The card to select once the chart shows the change; `fresh` when it is new. */
export interface Made {
  id: string;
  fresh: boolean;
}

type Shown =
  | { kind: "add-seat"; under: SeatDto | null; team: { id: string; name: string } }
  | { kind: "add-team" }
  | { kind: "move"; seat: SeatDto }
  | { kind: "remove"; seat: SeatDto }
  | { kind: "menu"; node: ChartNode; x: number; y: number };

export interface OrgEditorArgs {
  org: OrgDto;
  editing: OrgEditing | undefined;
  /** Says a refusal, or clears the last one. */
  say(words: string): void;
  focusCard(id: string): void;
  open(node: ChartNode): void;
}

export function useOrgEditor({ org, editing, say, focusCard, open }: OrgEditorArgs) {
  const [shown, setShown] = useState<Shown | null>(null);
  const made = useRef<Made | null>(null);
  const close = () => setShown(null);

  const send = async (change: OrgChangeDto, confirmWords: string, said: string, select?: string): Promise<string | null> => {
    if (editing === undefined) return null;
    say("");
    const out = await editing.edits.run<OrgChangedDto>(CHANGE_PATH, { change }, confirmWords);
    if (out.kind === "refused") return out.words;
    if (out.kind === "kept") return null;
    const id = select ?? out.data.node;
    made.current = id === null ? null : { id, fresh: select === undefined };
    close();
    editing.edits.did(said);
    return null;
  };
  /** A change with no popover of its own: a refusal is said under the chart. */
  const sendNow = async (...args: Parameters<typeof send>) => {
    const refusal = await send(...args);
    if (refusal !== null) say(refusal);
  };

  const move = (seat: SeatDto, to: { under: string; words: string } | { team: string; words: string }) => {
    const under = "under" in to ? to.under : null;
    const team = "team" in to ? to.team : null;
    void sendNow({ kind: "move-seat", seat: seat.id, under, team }, `Move ${seat.name}`, `Moved ${seat.name} ${to.words}.`, `seat:${seat.id}`);
  };
  const moveUnder = (seat: SeatDto, under: SeatDto) => move(seat, { under: under.id, words: `under ${under.name}` });
  const moveToTeam = (seat: SeatDto, team: TeamDto) => move(seat, { team: team.id, words: `to ${team.name}` });

  const addTo = (n: ChartNode) => {
    const id = n.team?.id ?? n.seat!.team;
    const name = org.teams.find((t) => t.id === id)?.name ?? id;
    setShown({ kind: "add-seat", under: n.seat, team: { id, name } });
  };

  const itemsOf = (n: ChartNode): MenuItem[] => {
    if (n.kind === "team") {
      const team = n.team!;
      return [
        { label: "Add seat…", run: () => addTo(n) },
        {
          label: "Remove team",
          run: () => void sendNow({ kind: "remove-team", team: team.id }, `Remove ${team.name}`, `Removed ${team.name}.`),
        },
      ];
    }
    const seat = n.seat!;
    return [
      { label: "Open", run: () => open(n) },
      { label: "Add seat…", run: () => addTo(n) },
      { label: "Move to…", run: () => setShown({ kind: "move", seat }) },
      {
        label: "Duplicate…",
        run: () => void sendNow({ kind: "duplicate-seat", seat: seat.id }, `Duplicate ${seat.name}`, `Duplicated ${seat.name}.`),
      },
      { label: "Remove…", run: () => setShown({ kind: "remove", seat }) },
    ];
  };

  const menu = (node: ChartNode, x: number, y: number) => {
    if (editing !== undefined) setShown({ kind: "menu", node, x, y });
  };

  /** N, ⌥↑, ⌥↓ and the menu key on the card `n`; whether it took the key. */
  const onKey = (event: KeyboardEvent, n: ChartNode, siblings: ChartNode[]): boolean => {
    if (editing === undefined || event.metaKey || event.ctrlKey) return false;
    if (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey)) {
      const box = (event.target as HTMLElement).getBoundingClientRect();
      menu(n, box.left + box.width / 2, box.top + box.height / 2);
      return true;
    }
    if (!event.altKey) {
      if (event.key !== "n" && event.key !== "N") return false;
      if (!event.repeat) addTo(n);
      return true;
    }
    if (n.seat === null || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return false;
    // A held key would move the seat again before the chart shows the first move.
    if (event.repeat) return true;
    const ids = [...new Set(siblings.flatMap((s) => (s.seat === null ? [] : [s.seat.id])))];
    const to = event.key === "ArrowUp" ? moveUp(org, n.seat) : moveDown(ids, n.seat.id);
    const under = org.seats.find((s) => s.id === to?.under);
    if (under !== undefined) moveUnder(n.seat, under);
    else say(event.key === "ArrowUp" ? `${n.seat.name} is already at the top.` : `${n.seat.name} has no seat beside it to move under.`);
    return true;
  };

  /** Whether the seat `id` may be dropped on `n`. */
  const takes = (id: string, n: ChartNode): boolean => {
    const seat = org.seats.find((s) => s.id === id);
    if (seat === undefined) return false;
    if (n.kind === "team") return n.team!.id !== seat.team;
    return !isUnder(org, n.seat!, id) && managerOf(org, seat)?.id !== n.seat!.id;
  };
  const drop = (id: string, n: ChartNode) => {
    const seat = org.seats.find((s) => s.id === id);
    if (seat === undefined || !takes(id, n)) return;
    if (n.kind === "team") moveToTeam(seat, n.team!);
    else moveUnder(seat, n.seat!);
  };

  const overlay = (): ReactNode => {
    if (editing === undefined || shown === null) return null;
    switch (shown.kind) {
      case "add-seat":
        return (
          <AddSeat
            api={editing.api}
            under={shown.under}
            team={shown.team}
            send={(change) => {
              const name = change.kind === "create-seat" ? change.name.trim() : "";
              return send(change, `Create ${name}`, `Added ${name}.`);
            }}
            onClose={close}
            onAccounts={editing.onAccounts}
          />
        );
      case "add-team":
        return (
          <AddTeam
            send={(change) => {
              const name = change.kind === "add-team" ? change.name.trim() : "";
              return send(change, `Add ${name}`, `Added ${name}.`);
            }}
            onClose={close}
          />
        );
      case "move":
        return (
          <MoveTo
            org={org}
            seat={shown.seat}
            onPick={(to) => {
              close();
              if ("under" in to) moveUnder(shown.seat, to.under);
              else moveToTeam(shown.seat, to.team);
            }}
            onClose={close}
          />
        );
      case "remove": {
        const { seat } = shown;
        const manager = managerOf(org, seat);
        return (
          <RemoveSeat
            api={editing.api}
            seat={seat}
            send={(change) =>
              send(change, `Remove ${seat.name}`, `Removed ${seat.name}.`, manager === null ? `team:${seat.team}` : `seat:${manager.id}`)
            }
            onClose={close}
          />
        );
      }
      case "menu":
        return (
          <CardMenu
            name={shown.node.team?.name ?? shown.node.seat!.name}
            x={shown.x}
            y={shown.y}
            items={itemsOf(shown.node)}
            onClose={() => {
              // The card has the focus again before a popover opens from it.
              focusCard(shown.node.id);
              close();
            }}
          />
        );
    }
  };

  return {
    enabled: editing !== undefined,
    made,
    addTo,
    addTeam: () => setShown({ kind: "add-team" }),
    menu,
    onKey,
    takes,
    drop,
    overlay: overlay(),
  };
}
