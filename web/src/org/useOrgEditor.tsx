// Story 5.10 (EXPERIENCE "Org chart", "Seat card", "Add-seat popover"): what
// adds, moves and removes seats and teams on the org chart. Every change is one
// POST; the server decides whether it needs the two-step confirmation, which
// `EditsStore.run` waits for. The chart is drawn again from what was written.
import { type KeyboardEvent, type ReactNode, useLayoutEffect, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { OrgChangeDto } from "../api/generated/OrgChangeDto";
import type { OrgChangedDto } from "../api/generated/OrgChangedDto";
import type { OrgDto } from "../api/generated/OrgDto";
import type { SeatDto } from "../api/generated/SeatDto";
import type { TeamDto } from "../api/generated/TeamDto";
import { ImportDialog } from "../imports/ImportDialog";
import type { EditsStore } from "../sheet/edits";
import type { ChartNode } from "./chart";
import { isUnder, managerOf, moveDown, moveUp } from "./moves";
import { AddSeat, AddTeam, CardMenu, type MenuItem, MoveTo, RemoveSeat } from "./OrgDialogs";

const CHANGE_PATH = "/api/v1/org/change";

export interface OrgEditing {
  api: Api;
  edits: EditsStore;
  onAccounts(): void;
  /** Story 5.11: reads again whether the project is held. */
  onHold(): void;
}

/** The card to select once the chart shows the change; `fresh` when it is new. */
export interface Made {
  id: string;
  fresh: boolean;
}

type Shown =
  | { kind: "add-seat"; under: SeatDto | null; team: { id: string; name: string } }
  | { kind: "add-team" }
  | { kind: "import" }
  | { kind: "move"; seat: SeatDto }
  | { kind: "remove"; seat: SeatDto }
  | { kind: "menu"; node: ChartNode; x: number; y: number };

export interface OrgEditorArgs {
  org: OrgDto;
  editing: OrgEditing | undefined;
  /** Says a refusal, or clears the last one. */
  say(words: string): void;
  /** Says `words` after what is said already. */
  sayToo(words: string): void;
  /** The cards beside the card `id`, itself included; none when it is not drawn. */
  siblingsOf(id: string): ChartNode[];
  focusCard(id: string): void;
  open(node: ChartNode): void;
}

export function useOrgEditor({ org, editing, say, sayToo, siblingsOf, focusCard, open }: OrgEditorArgs) {
  const [shown, setShown] = useState<Shown | null>(null);
  const made = useRef<Made | null>(null);
  const close = () => setShown(null);

  const send = async (
    change: OrgChangeDto,
    confirmWords: string,
    said: string,
    select?: string,
    onRefusal?: (words: string) => void,
  ): Promise<string | null> => {
    if (editing === undefined) return null;
    const { edits } = editing;
    say("");
    let refusal: string | null = null;
    await edits.command(async () => {
      const out = await edits.run<OrgChangedDto>(CHANGE_PATH, { change }, confirmWords);
      if (out.kind === "refused") {
        refusal = out.words;
        // Said before what waited for this change says that it is lost.
        onRefusal?.(out.words);
      }
      if (out.kind !== "done") return false;
      const id = select ?? out.data.node;
      made.current = id === null ? null : { id, fresh: select === undefined };
      close();
      edits.did(said);
      return true;
    });
    return refusal;
  };
  /** A change with no popover of its own: a refusal is said under the chart. */
  const sendNow = (change: OrgChangeDto, confirmWords: string, said: string, select?: string) =>
    send(change, confirmWords, said, select, say);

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

  /** ⌥↑ or ⌥↓ on the seat `id`, by the chart as it is drawn now. */
  const step = (id: string, up: boolean, name: string) => {
    const seat = org.seats.find((s) => s.id === id);
    if (seat === undefined) return say(`${name} is no longer on the chart.`);
    const ids = [...new Set(siblingsOf(`seat:${id}`).flatMap((s) => (s.seat === null ? [] : [s.seat.id])))];
    const to = up ? moveUp(org, seat) : moveDown(ids, id);
    const under = org.seats.find((s) => s.id === to?.under);
    if (under !== undefined) moveUnder(seat, under);
    else say(up ? `${seat.name} is already at the top.` : `${seat.name} has no seat beside it to move under.`);
  };
  // Story 5.49 (DR-571): a key may wait for a later chart, and is then judged by that one.
  const latest = useRef(step);
  const here = useRef(true);
  useLayoutEffect(() => {
    latest.current = step;
  });
  useLayoutEffect(() => {
    here.current = true;
    return () => {
      here.current = false;
    };
  }, []);
  const stepOnceCurrent = (edits: EditsStore, seat: SeatDto, up: boolean) => {
    const words = `${seat.name} was not moved by that key, because the chart did not yet show the change before it. Press it again if you still want it.`;
    const lost = () => (here.current ? sayToo(words) : edits.warnToo(words));
    edits.whenChartIsCurrent({
      act: () => {
        if (here.current) latest.current(seat.id, up, seat.name);
        else lost();
        return here.current;
      },
      lost,
    });
  };

  /** N, ⌥↑, ⌥↓ and the menu key on the card `n`; whether it took the key. */
  const onKey = (event: KeyboardEvent, n: ChartNode): boolean => {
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
    stepOnceCurrent(editing.edits, n.seat, event.key === "ArrowUp");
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
      case "import":
        return (
          <ImportDialog
            api={editing.api}
            edits={editing.edits}
            onClose={close}
            onImported={(_, source) => {
              close();
              editing.edits.tell(`Imported "${source}". Any schedule it brings stays paused until you resume it in Workflows.`);
              editing.edits.bump();
              editing.onHold();
            }}
            onStopped={() => {
              editing.edits.bump();
              editing.onHold();
            }}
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
    importDepartment: () => setShown({ kind: "import" }),
    menu,
    onKey,
    takes,
    drop,
    overlay: overlay(),
  };
}
