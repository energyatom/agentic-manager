// Story 5.2 (mockups/key-org.html §1-2; EXPERIENCE.md Org chart, Team box,
// Seat card, Screen reader): the org chart as an ARIA tree. Collapsed teams
// are boxes, expanded teams are containers of seat cards; Space, the
// Teams/Seats control and Shift+Cmd+E expand them, arrows walk the tree,
// Return opens the sheet route, Cmd+0/+/- fit and zoom.
//
// Names and roles come from the project's config and are drawn as plain text
// (React escapes them); nothing here renders Markdown or HTML.
//
// Story 5.10: with `editor`, seats and teams are added, moved and removed here
// (org/useOrgEditor.tsx): N, ⌥↑ and ⌥↓, a drag, a card's menu, + Add seat.
import { type CSSProperties, type DragEvent, type KeyboardEvent, type MouseEvent, type ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { OrgDto } from "../api/generated/OrgDto";
import type { SeatDto } from "../api/generated/SeatDto";
import { buildChart, type ChartNode, firstCardId, initialsOf, visibleOrder } from "../org/chart";
import { arrange, type Box, CONTAINER_HEADER } from "../org/geometry";
import { daysWords, hatFact, hatFactName, type OpenItems, opensOf, withDays } from "../org/hats";
import { fitZoom, GAP_ROW, ZOOM_MAX, ZOOM_MIN, zoomBy } from "../org/layout";
import { type LiveState, moneyWords, seatSpend, seatStatus, type Status, teamSpend, teamStatus } from "../org/live";
import { type OrgEditing, useOrgEditor } from "../org/useOrgEditor";
import { seatWords } from "../app/words";
import "../org/org.css";

export interface OpenTarget {
  /** Story 5.8: `goals` and `guidance` are the owner's two sheets; `id` is then the owner's seat. */
  kind: "seat" | "team" | "goals" | "guidance";
  id: string;
  /** The card it was opened from, when that is not the seat's or team's own: focus goes back to it. */
  card?: string;
}

export interface OrgPageProps {
  org: OrgDto;
  live: LiveState;
  /** Story 5.6: the seats whose calls wait for the network, by id. */
  waiting?: ReadonlySet<string> | undefined;
  budgets: BudgetsDto | null;
  /** Story 5.8: the open Inbox items the hats count; null until they were read. */
  items?: OpenItems | null;
  /** Where the expanded teams are kept (page state; `localStorage` in the page). */
  storage?: Storage;
  /** Story 5.10: with it, the chart can be changed. */
  editor?: OrgEditing | undefined;
  /** Return on a seat or team: the sheet route (a later story). */
  onOpen(target: OpenTarget): void;
}

const TINTS = ["slate", "steel", "sage", "stone", "plum", "clay"];
const AVATAR_STRIP = 5;

function storageKey(company: string): string {
  return `am.org.expanded.${company}`;
}

function readExpanded(storage: Storage | undefined, org: OrgDto): Set<string> {
  const valid = new Set(org.teams.map((t) => t.id));
  try {
    const raw = storage?.getItem(storageKey(org.company));
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    if (Array.isArray(parsed)) return new Set(parsed.filter((id): id is string => typeof id === "string" && valid.has(id)));
  } catch {
    // An unreadable value is as good as none.
  }
  return new Set();
}

function pageStorage(): Storage | undefined {
  try {
    return window.localStorage;
  } catch {
    return undefined;
  }
}

function statusDot(kind: Status["kind"]): ReactNode {
  return <span data-testid="status-dot" className={`status-dot status-${kind}`} aria-hidden="true" />;
}

function Avatar({ seat, small }: { seat: SeatDto; small?: boolean }) {
  const tint = seat.tint !== null && TINTS.includes(seat.tint) ? seat.tint : "slate";
  return (
    <span
      className={`avatar${small ? " avatar-small" : ""}${seat.human ? " avatar-human" : ""}`}
      style={seat.human ? undefined : { backgroundColor: `var(--avatar-${tint})` }}
      aria-hidden="true"
    >
      {seat.human ? "Y" : initialsOf(seat.name)}
    </span>
  );
}

/** The whole "model · account" text of a seat card: its tooltip, so a cut model loses nothing. */
function occupantText(seat: SeatDto): string {
  if (seat.model === null) return "Company default model";
  return seat.account === null ? seat.model : `${seat.model} · ${seat.account}`;
}

function modelWords(seat: SeatDto): string {
  if (seat.model === null) return "company default model";
  return seat.account === null ? seat.model : `${seat.model} on ${seat.account}`;
}

export function OrgPage({ org, live, waiting, budgets, items = null, storage = pageStorage(), editor, onOpen }: OrgPageProps) {
  const [expanded, setExpanded] = useState<Set<string>>(() => readExpanded(storage, org));
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [zoom, setZoom] = useState(1);
  const [note, setNote] = useState("");
  const viewport = useRef<HTMLDivElement>(null);
  const pageRef = useRef<HTMLElement>(null);
  const plane = useRef<HTMLDivElement>(null);
  const scrollTo = useRef<string | null>(null);
  /** Story 5.10: the card the focus goes to once it is drawn. */
  const focusTo = useRef<string | null>(null);
  /** The focus was last in the chart: a card drawn elsewhere takes it along. */
  const inChart = useRef(false);
  const [entering, setEntering] = useState<string | null>(null);
  const dragged = useRef<string | null>(null);
  const [dropOn, setDropOn] = useState<string | null>(null);

  const seatsOf = useMemo(() => {
    const map = new Map<string, SeatDto[]>();
    for (const s of org.seats) map.set(s.team, [...(map.get(s.team) ?? []), s]);
    return map;
  }, [org]);
  const chart = useMemo(() => buildChart(org, expanded), [org, expanded]);
  const order = useMemo(() => visibleOrder(chart), [chart]);
  const geometry = useMemo(() => arrange(chart, GAP_ROW), [chart]);
  const meta = useMemo(() => {
    const map = new Map<string, { parent: ChartNode | null; siblings: ChartNode[] }>();
    const walk = (n: ChartNode, parent: ChartNode | null, siblings: ChartNode[]) => {
      map.set(n.id, { parent, siblings });
      n.inner.forEach((c) => walk(c, n, n.inner));
      n.children.forEach((c) => walk(c, n, n.children));
    };
    chart.forEach((n) => walk(n, null, chart));
    return map;
  }, [chart]);

  // The teams that have seats to show, which are the ones that can expand.
  const expandable = useMemo(
    () => order.filter((n) => n.kind === "team" && (seatsOf.get(n.team!.id)?.length ?? 0) > 0).map((n) => n.team!.id),
    [order, seatsOf],
  );
  const allOpen = expandable.length > 0 && expandable.every((id) => expanded.has(id));
  const noneOpen = !expandable.some((id) => expanded.has(id));

  const selected = order.find((n) => n.id === selectedId) ?? order[0] ?? null;

  const commit = useCallback(
    (next: Set<string>) => {
      setExpanded(next);
      try {
        storage?.setItem(storageKey(org.company), JSON.stringify([...next]));
      } catch {
        // Storage may be full or refused: the chart still works.
      }
    },
    [storage, org.company],
  );

  const selectTeamOf = (id: string, next: Set<string>) => {
    // A seat inside a team that just closed is no longer there: the team takes the selection.
    const node = order.find((n) => n.id === id);
    if (node?.kind === "seat" && node.seat !== null && !next.has(node.seat.team)) {
      const team = order.find((n) => n.kind === "team" && n.team!.id === node.seat!.team);
      if (team !== undefined) setSelectedId(team.id);
    }
  };

  const nodeElement = (id: string): HTMLElement | undefined =>
    [...(plane.current?.querySelectorAll<HTMLElement>("[data-node-id]") ?? [])].find((el) => el.dataset.nodeId === id);

  const toggleTeam = (teamId: string) => {
    if (!expandable.includes(teamId)) return;
    const next = new Set(expanded);
    if (next.has(teamId)) next.delete(teamId);
    else {
      next.add(teamId);
      scrollTo.current = `team:${teamId}`;
    }
    if (selected !== null) selectTeamOf(selected.id, next);
    commit(next);
  };

  const setAll = (open: boolean) => {
    const next = open ? new Set([...expanded, ...expandable]) : new Set<string>();
    if (open) scrollTo.current = selected?.id ?? null;
    if (selected !== null) selectTeamOf(selected.id, next);
    commit(next);
  };

  const fit = useCallback(() => {
    const el = viewport.current;
    if (el === null || el.clientWidth <= 0 || el.clientHeight <= 0) return setZoom(1);
    setZoom(fitZoom({ width: geometry.width, height: geometry.height }, { width: el.clientWidth, height: el.clientHeight }));
  }, [geometry.width, geometry.height]);

  useEffect(() => {
    // Fit once when the chart first shows; later changes keep the zoom the owner chose.
    fit();
  }, []); // eslint-disable-line

  useEffect(() => {
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey)) return;
      // Only from the chart (or with nothing focused): never from a field, dialog or other
      // widget outside it, where ⌘0 and ⌘+ belong to the browser and ⇧⌘E to that widget.
      const target = event.target;
      const outside =
        target instanceof Node &&
        target !== document &&
        target !== document.body &&
        target !== document.documentElement &&
        !(pageRef.current?.contains(target) ?? false);
      if (outside) return;
      const key = event.key;
      if (event.shiftKey && (key === "e" || key === "E")) {
        event.preventDefault();
        setAll(!allOpen);
      } else if (!event.shiftKey || key === "+") {
        if (key === "0") {
          event.preventDefault();
          fit();
        } else if (key === "+" || key === "=") {
          event.preventDefault();
          setZoom((z) => zoomBy(z, 1));
        } else if (key === "-" || key === "_") {
          event.preventDefault();
          setZoom((z) => zoomBy(z, -1));
        }
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  });

  // An expanded team scrolls into view.
  useEffect(() => {
    if (scrollTo.current !== null) {
      const el = nodeElement(scrollTo.current);
      scrollTo.current = null;
      el?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    }
  });

  const nodeOf = (target: EventTarget | null): ChartNode | null => {
    const el = (target as HTMLElement | null)?.closest?.("[role='treeitem']");
    const id = el?.getAttribute("data-node-id");
    return id === null || id === undefined ? null : (order.find((n) => n.id === id) ?? null);
  };

  const open = (n: ChartNode) => {
    // Story 5.3 built the seat sheet; a team's sheet is a later story.
    if (n.kind === "team") {
      setNote("The sheet for this opens here once it is built.");
      return onOpen({ kind: "team", id: n.team!.id });
    }
    const opens = opensOf(n.hat);
    if (opens === "later") return setNote(`The ${n.hat!.name} page opens here once it is built.`);
    setNote("");
    const own = n.id === firstCardId(n);
    onOpen({ kind: opens, id: n.seat!.id, ...(own ? {} : { card: n.id }) });
  };

  const edit = useOrgEditor({
    org,
    editing: editor,
    say: setNote,
    // Two lost keys say it once.
    sayToo: (words) => setNote((said) => (said === "" ? words : said.endsWith(words) ? said : `${said} ${words}`)),
    siblingsOf: (id) => meta.get(id)?.siblings ?? [],
    focusCard: (id) => nodeElement(id)?.focus(),
    open,
  });

  // Story 5.10: the chart shows a change made here. Its card is selected and
  // has the focus, its team opened first; a card that is gone gives the focus
  // to the selected one. Story 5.49: a moved card is drawn anew, so the focus is
  // given back in the same step (a layout effect): a key pressed right after
  // the chart changed still reaches a card.
  useLayoutEffect(() => {
    const made = edit.made.current;
    const seat = org.seats.find((s) => made?.id === `seat:${s.id}`);
    if (made !== null && (seat !== undefined || org.teams.some((t) => made.id === `team:${t.id}`))) {
      edit.made.current = null;
      if (seat !== undefined && !expanded.has(seat.team)) commit(new Set([...expanded, seat.team]));
      setSelectedId(made.id);
      setEntering(made.fresh ? made.id : null);
      focusTo.current = made.id;
    } else if (inChart.current && document.activeElement === document.body && selected !== null) {
      focusTo.current = selected.id;
    }
  }, [org]); // eslint-disable-line
  useLayoutEffect(() => {
    const el = focusTo.current === null ? undefined : nodeElement(focusTo.current);
    if (el === undefined) return;
    focusTo.current = null;
    el.focus();
  });
  useEffect(() => {
    const onFocus = (event: FocusEvent) => {
      inChart.current = event.target instanceof Node && (plane.current?.contains(event.target) ?? false);
    };
    document.addEventListener("focusin", onFocus);
    return () => document.removeEventListener("focusin", onFocus);
  }, []);

  const onContextMenu = (event: MouseEvent) => {
    const n = nodeOf(event.target);
    if (n === null || !edit.enabled) return;
    event.preventDefault();
    setSelectedId(n.id);
    edit.menu(n, event.clientX, event.clientY);
  };

  const onDragStart = (event: DragEvent) => {
    dragged.current = nodeOf(event.target)?.seat?.id ?? null;
    event.dataTransfer.effectAllowed = "move";
    // Some browsers start no drag without data.
    event.dataTransfer.setData("text/plain", "");
  };
  const onDragOver = (event: DragEvent) => {
    const n = nodeOf(event.target);
    const ok = n !== null && dragged.current !== null && edit.takes(dragged.current, n);
    if (ok) event.preventDefault();
    setDropOn(ok ? n.id : null);
  };
  const onDragEnd = () => {
    dragged.current = null;
    setDropOn(null);
  };
  const onDrop = (event: DragEvent) => {
    const n = nodeOf(event.target);
    const id = dragged.current;
    onDragEnd();
    if (n === null || id === null) return;
    event.preventDefault();
    edit.drop(id, n);
  };

  const onClick = (event: MouseEvent) => {
    const n = nodeOf(event.target);
    if (n === null) return;
    setSelectedId(n.id);
    if (event.metaKey && edit.enabled) return edit.menu(n, event.clientX, event.clientY);
    if ((event.target as HTMLElement).closest("[data-add]") !== null) return edit.addTo(n);
    if ((event.target as HTMLElement).closest("[data-toggle]") !== null && n.kind === "team") toggleTeam(n.team!.id);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const n = nodeOf(event.target);
    const here = n === null ? undefined : meta.get(n.id);
    if (n !== null && edit.onKey(event, n)) return event.preventDefault();
    if (n === null || event.metaKey || event.ctrlKey || event.altKey) return;
    let to: ChartNode | undefined;
    switch (event.key) {
      case "ArrowDown": {
        // What hangs below a person hangs below the first of their hats.
        const first = order.find((c) => c.id === firstCardId(n)) ?? n;
        to = first.inner[0] ?? first.children[0];
        break;
      }
      case "ArrowUp":
        to = here?.parent ?? undefined;
        break;
      case "ArrowRight":
      case "ArrowLeft": {
        const list = here?.siblings ?? [];
        to = list[list.indexOf(n) + (event.key === "ArrowRight" ? 1 : -1)];
        break;
      }
      case " ":
        event.preventDefault();
        if (n.kind === "team") toggleTeam(n.team!.id);
        return;
      case "Enter":
        event.preventDefault();
        open(n);
        return;
      default:
        return;
    }
    event.preventDefault();
    if (to !== undefined) {
      // Focus moves now, not after the next render, so a quick second arrow starts from here.
      nodeElement(to.id)?.focus();
      setSelectedId(to.id);
    }
  };

  const labelOf = (n: ChartNode): string => {
    if (n.kind === "seat") {
      const s = n.seat!;
      if (s.human) {
        const fact = n.hat === null ? null : hatFactName(n.hat, org, items);
        return [s.name, s.role, "you", n.hat?.name, fact].filter((part) => part != null).join(", ");
      }
      const spend = moneyWords(seatSpend(budgets, s.id));
      return `${s.name}, ${s.role}, ${modelWords(s)}, ${seatStatus(s, live, waiting).words}, ${spend} this week`;
    }
    const team = n.team!;
    const seats = seatsOf.get(team.id) ?? [];
    const status = teamStatus(seats, live, waiting);
    const guidance = n.note === null ? "" : `, ${withDays(`${n.note.label}: ${n.note.text}`, n.note)}`;
    if (seats.length === 0) return `${team.name}, ${status.words}${guidance}`;
    const you = seats.filter((s) => s.human).length;
    const youWords = you > 0 ? `, ${you} ${you === 1 ? "is" : "are"} you` : "";
    const spend = moneyWords(teamSpend(budgets, seats.map((s) => s.id)));
    return `${team.name}, ${status.words}, ${seatWords(seats.length)}${youWords}, ${spend} this week${guidance}`;
  };

  const card = (n: ChartNode): ReactNode => {
    if (n.kind === "seat") {
      const s = n.seat!;
      const status = seatStatus(s, live, waiting);
      const fact = n.hat === null ? null : hatFact(n.hat, org, items);
      return (
        <div className={`node-card seat-card${s.human ? " seat-card-human" : ""}`}>
          <div className="seat-top">
            <Avatar seat={s} />
            <div className="seat-id">
              <div className="seat-name">{s.name}</div>
              <div className="seat-role">{s.role}</div>
            </div>
          </div>
          {s.human ? (
            <>
              <div className="seat-occupant">
                <span className="you-badge">You</span>
                {n.hat !== null && <span className="hat-chip">{n.hat.name}</span>}
              </div>
              {fact !== null && <div className="hat-fact">{fact}</div>}
            </>
          ) : (
            <>
              <div className="seat-occupant" title={occupantText(s)}>
                {s.model === null ? (
                  "Company default model"
                ) : (
                  <>
                    <span className="occ-model">{s.model}</span>
                    {s.account !== null && (
                      <>
                        <span className="occ-dot"> · </span>
                        <span className="occ-account">{s.account}</span>
                      </>
                    )}
                  </>
                )}
              </div>
              <div className="seat-status">
                <span className="seat-status-words">
                  {statusDot(status.kind)}
                  {status.words}
                </span>
                <span className="figure">{moneyWords(seatSpend(budgets, s.id))}</span>
              </div>
            </>
          )}
        </div>
      );
    }
    const team = n.team!;
    const seats = seatsOf.get(team.id) ?? [];
    const status = teamStatus(seats, live, waiting);
    // The glyph that opens or closes a team is drawn by the tree item (CSS), not here.
    const room = seats.length > 0 ? " has-toggle" : "";
    if (n.expanded) {
      return (
        <div className="node-card team-container">
          <div className={`team-label${room}`} style={{ height: CONTAINER_HEADER }}>
            {statusDot(status.kind)}
            <span className="team-label-words">
              {team.name} · {seatWords(seats.length)} · {moneyWords(teamSpend(budgets, seats.map((s) => s.id)))} this week
            </span>
            {n.note !== null && <span className="note-pill">{withDays(`◇ ${n.note.label}`, n.note)}</span>}
            {edit.enabled && <span className="team-add">+ Add seat</span>}
          </div>
        </div>
      );
    }
    const you = seats.filter((s) => s.human).length;
    return (
      <div className="node-card team-box">
        <div className={`team-head${room}`}>
          <span className="team-name">{team.name}</span>
          <span className="figure">{seats.length === 0 ? "" : moneyWords(teamSpend(budgets, seats.map((s) => s.id)))}</span>
        </div>
        <div className="team-status">
          {statusDot(status.kind)}
          {status.words}
        </div>
        {seats.length > 0 && (
          <div className="team-strip">
            {seats.slice(0, AVATAR_STRIP).map((s) => (
              <Avatar key={s.id} seat={s} small />
            ))}
            <span className="team-count">
              {seatWords(seats.length)}
              {you > 0 && ` · ${you} ${you === 1 ? "is" : "are"} you`}
            </span>
          </div>
        )}
        {seats.length === 0 && edit.enabled && <div className="team-add">+ Add a seat from a role template</div>}
        {/* A long note is cut; its days left never are. */}
        {n.note !== null && (
          <div className="note-strip">
            <span className="note-text">◇ {n.note.text}</span>
            {n.note.daysLeft !== null && <span className="note-days"> · {daysWords(n.note)}</span>}
          </div>
        )}
      </div>
    );
  };

  const render = (n: ChartNode, parent: Box, level: number): ReactNode => {
    const box = geometry.boxes.get(n.id);
    if (box === undefined) return null;
    const isTeam = n.kind === "team";
    const hasGroup = n.inner.length + n.children.length > 0;
    return (
      <li
        key={n.id}
        role="treeitem"
        data-node-id={n.id}
        aria-level={level}
        aria-label={labelOf(n)}
        aria-selected={selected?.id === n.id}
        aria-expanded={isTeam && expandable.includes(n.team!.id) ? n.expanded : undefined}
        tabIndex={selected?.id === n.id ? 0 : -1}
        draggable={edit.enabled && !isTeam ? true : undefined}
        data-drop={dropOn === n.id ? "" : undefined}
        className={`tree-node tree-node-${n.kind}${n.expanded ? " is-container" : ""}`}
        style={{ left: box.x - parent.x, top: box.y - parent.y, width: box.width, height: box.height }}
      >
        {isTeam && expandable.includes(n.team!.id) && (
          <span className="team-toggle" data-toggle="" data-testid={`toggle-${n.team!.id}`} title={n.expanded ? "Collapse" : "Expand"} />
        )}
        {isTeam && edit.enabled && (n.expanded || !expandable.includes(n.team!.id)) && (
          <span
            className="team-add-target"
            data-add=""
            data-testid={`add-seat-${n.team!.id}`}
            title="Add a seat (N)"
            style={n.expanded ? { top: 0, height: CONTAINER_HEADER } : { bottom: 0, height: CONTAINER_HEADER }}
          />
        )}
        {hasGroup && (
          <ul role="group" className="tree-group">
            {n.inner.map((c) => render(c, box, level + 1))}
            {n.children.map((c) => render(c, box, level + 1))}
          </ul>
        )}
      </li>
    );
  };

  const zoomed = { width: geometry.width * zoom, height: geometry.height * zoom };
  const origin: Box = { x: 0, y: 0, width: 0, height: 0 };

  /** Where a new card slides from: its parent's place. */
  const slideFrom = (id: string): CSSProperties => {
    const box = geometry.boxes.get(id);
    const parent = geometry.boxes.get(meta.get(id)?.parent?.id ?? "");
    if (box === undefined || parent === undefined) return {};
    return { "--from-x": `${parent.x - box.x}px`, "--from-y": `${parent.y - box.y}px` } as CSSProperties;
  };

  return (
    <section className="page org-page" ref={pageRef}>
      <div className="org-bar">
        <h1 className="page-title">Org</h1>
        <div className="org-controls">
          {edit.enabled && (
            <button type="button" className="button-secondary" aria-haspopup="dialog" onClick={edit.addTeam}>
              Add team
            </button>
          )}
          {edit.enabled && (
            <button type="button" className="button-secondary" aria-haspopup="dialog" onClick={edit.importDepartment}>
              Import department…
            </button>
          )}
          <div className="segmented" role="group" aria-label="Show">
            <button type="button" className="segment" aria-pressed={noneOpen} onClick={() => setAll(false)}>
              Teams
            </button>
            <button type="button" className="segment" aria-pressed={allOpen} onClick={() => setAll(true)}>
              Seats
            </button>
          </div>
          <div className="zoom-controls" role="group" aria-label="Zoom">
            <button type="button" className="tool" aria-label="Zoom out" disabled={zoom <= ZOOM_MIN} onClick={() => setZoom((z) => zoomBy(z, -1))}>
              −
            </button>
            <button type="button" className="tool" aria-label="Fit" onClick={fit}>
              Fit
            </button>
            <button type="button" className="tool" aria-label="Zoom in" disabled={zoom >= ZOOM_MAX} onClick={() => setZoom((z) => zoomBy(z, 1))}>
              +
            </button>
          </div>
        </div>
      </div>
      {org.teams.length === 0 ? (
        <p className="empty-state">No teams yet</p>
      ) : (
        <div className="chart-viewport" ref={viewport}>
          <div className="chart-scale" data-testid="chart-scale" data-zoom={zoom} style={zoomed}>
            <div
              className="chart-plane"
              ref={plane}
              style={{ width: geometry.width, height: geometry.height, transform: `scale(${zoom})` }}
            >
              <svg className="chart-lines" width={geometry.width} height={geometry.height} aria-hidden="true" focusable="false">
                {geometry.lines.map((line) => (
                  <path key={line.key} className="reporting-line" d={line.d} />
                ))}
              </svg>
              {/* What the eye reads. It is a layer of its own, under the tree: the tree items carry
                  the words (their names), so the visible text is not read twice and a tree item holds
                  no text of its own (WCAG 2.5.3, label in name). */}
              <div className="chart-cards" aria-hidden="true">
                {order.map((n) => {
                  const box = geometry.boxes.get(n.id);
                  return box === undefined ? null : (
                    <div
                      key={n.id}
                      className={`card-slot${entering === n.id ? " is-new" : ""}`}
                      data-card-id={n.id}
                      style={{ left: box.x, top: box.y, width: box.width, height: box.height, ...(entering === n.id ? slideFrom(n.id) : {}) }}
                    >
                      {card(n)}
                    </div>
                  );
                })}
              </div>
              <ul role="tree" aria-label="Org chart" className="chart-tree" onClick={onClick} onDoubleClick={(e) => {
                const n = nodeOf(e.target);
                if (n !== null) open(n);
              }} onKeyDown={onKeyDown} onContextMenu={onContextMenu} onDragStart={onDragStart} onDragOver={onDragOver} onDragEnd={onDragEnd} onDrop={onDrop}>
                {chart.map((n) => render(n, origin, 1))}
              </ul>
            </div>
          </div>
        </div>
      )}
      <p className="org-hint" role="status">
        {note === ""
          ? `Space expands the selected team · ⇧⌘E expands all · Return opens${edit.enabled ? " · N adds a seat · ⌥↑ ⌥↓ move it" : ""}`
          : note}
      </p>
      {edit.overlay}
    </section>
  );
}
