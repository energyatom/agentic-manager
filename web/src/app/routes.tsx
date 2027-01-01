// Story 5.1: the route table and the sidebar's entries. A later story adds
// its page here (one `ROUTES` entry, its `NAV` entry gets a `path`) and one
// Page route in crates/am-server/src/routes.rs.
import type { ReactNode } from "react";
import type { Api } from "../api/client";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { ConfigHoldDto } from "../api/generated/ConfigHoldDto";
import type { OrgDto } from "../api/generated/OrgDto";
import type { OutsideDto } from "../api/generated/OutsideDto";
import type { TokenWaiter } from "../confirm/confirm";
import type { EventBus } from "../api/events";
import { Costs } from "../costs/Costs";
import { AccountsPage } from "../pages/AccountsPage";
import { HistoryPage } from "../pages/HistoryPage";
import { HoldPage } from "../pages/HoldPage";
import type { OpenTarget } from "../pages/OrgPage";
import { OrgRoute } from "../pages/OrgRoute";
import { WorkflowsPage } from "../pages/WorkflowsPage";
import type { EditsStore } from "../sheet/edits";
import { type Stop, stoppedUntil } from "../stop/StopEverything";
import type { ConfigUpdateDto } from "../api/generated/ConfigUpdateDto";
import { ConfigUpdatePage, type ConfigUpdatePageProps, type Held, type Lost } from "../update/ConfigUpdatePage";

export interface RouteContext {
  /** Story 5.25: what the banner shows (null when it could not be read). */
  outside: OutsideDto | null;
  /** Story 5.3: the edit session the sheet, the toast and History share. */
  edits: EditsStore;
  /**
   * Story 5.3: Return on the chart. A seat opens its sheet over the page
   * (`#seat=<id>`; Back and Esc close it); a team's sheet is a later story.
   */
  openSheet(target: OpenTarget): void;
  org: OrgDto;
  /** Story 5.2: the events socket's frames other than confirm tokens. */
  bus: EventBus;
  /** Story 5.20: the hold as last read (null when it could not be read). */
  hold: ConfigHoldDto | null;
  api: Api;
  /** Story 5.20: the confirm tokens this page holds, in memory only. */
  waiter: TokenWaiter;
  navigate(path: string): void;
  /** Story 5.20: reads the hold again; `then` is where to go after. False when it could not be read. */
  refreshHold(then?: string): Promise<boolean>;
  /** Story 5.33: the config files that wait for an update, and what the held page says of one just done. */
  update: ConfigUpdateDto | null;
  /** Story 5.33: whether files wait could not be read. */
  unread: boolean;
  /** Story 5.33: why the last update did not go through. */
  trouble: ConfigUpdatePageProps["trouble"];
  onTrouble: ConfigUpdatePageProps["onTrouble"];
  /** Story 5.33: what an update came to while the files could not be read after it. */
  lost: Lost | null;
  onLost(held: Held, lost: Lost): void;
  updateSaid: string;
  readAgain: ConfigUpdatePageProps["readAgain"];
  onRead: ConfigUpdatePageProps["onRead"];
  /** Story 5.6: what the meter last read, and whether it was just pressed. */
  budgets: BudgetsDto | null;
  toCosts: boolean;
  onAtCosts(): void;
  /** Whether Stop everything holds, and how to read that again. */
  stop: Pick<Stop, "state" | "reread">;
}

const namesOf = (list: Array<{ id: string; name: string }>) => new Map(list.map((one) => [one.id, one.name]));

export interface AppRoute {
  path: string;
  /** The sidebar entry and the breadcrumb's words. */
  label: string;
  render(context: RouteContext): ReactNode;
}

/** What the held page shows when the hold is clear (or was not read as held). */
const NOT_HELD: ConfigHoldDto = { held: false, firstLoad: false, widenings: [], changedFiles: [], words: "" };

export const ROUTES: AppRoute[] = [
  {
    path: "/",
    label: "Org",
    render: ({ org, api, bus, edits, openSheet, navigate, refreshHold }) => (
      <OrgRoute
        org={org}
        api={api}
        bus={bus}
        edits={edits}
        onOpen={openSheet}
        onAccounts={() => navigate("/models")}
        onHold={() => void refreshHold()}
      />
    ),
  },
  // Epic org-seats-ui story 7: the Workflows list, with Run now and its estimate.
  {
    path: "/workflows",
    label: "Workflows",
    render: ({ api, bus, waiter, edits, outside, org, stop, navigate }) => (
      <WorkflowsPage
        api={api}
        bus={bus}
        waiter={waiter}
        revision={`${edits.getSnapshot().revision} ${edits.getSnapshot().saves} ${outside?.files.join() ?? ""}`}
        teams={namesOf(org.teams)}
        seats={namesOf(org.seats)}
        stoppedUntil={stoppedUntil(stop.state)}
        onResumed={stop.reread}
        navigate={navigate}
      />
    ),
  },
  // Story 5.5a: Models & Costs, whose first section is Accounts.
  {
    path: "/models",
    label: "Models & Costs",
    // Read again after a Reload, and when a file changed or was put back.
    // Story 5.6: then Costs.
    render: ({ api, waiter, edits, outside, refreshHold, org, budgets, toCosts, onAtCosts }) => (
      <>
        <AccountsPage
          api={api}
          waiter={waiter}
          onHold={() => refreshHold()}
          revision={`${edits.getSnapshot().revision} ${outside?.files.join() ?? ""}`}
        />
        <Costs
          api={api}
          budgets={budgets}
          names={{ seats: namesOf(org.seats), teams: namesOf(org.teams) }}
          focus={toCosts}
          onFocused={onAtCosts}
        />
      </>
    ),
  },
  // Story 5.3: Settings, whose first page is History (config changes, Undo, Restore).
  {
    path: "/settings/history",
    label: "Settings",
    render: ({ api, edits }) => <HistoryPage api={api} edits={edits} />,
  },
  // Story 5.20: the held-project page; reached from the hold, not the sidebar.
  {
    path: "/hold",
    label: "Held project",
    render: ({ hold, api, waiter, navigate, refreshHold, update, trouble, onTrouble, lost, unread, updateSaid, readAgain, onRead, onLost }) =>
      update !== null ? (
        <ConfigUpdatePage
          update={update}
          trouble={trouble}
          onTrouble={onTrouble}
          lost={lost}
          onLost={onLost}
          api={api}
          waiter={waiter}
          readAgain={readAgain}
          onRead={onRead}
        />
      ) : (
        <HoldPage
          hold={hold ?? NOT_HELD}
          said={updateSaid}
          unread={unread}
          api={api}
          waiter={waiter}
          navigate={navigate}
          onConfirmed={() => refreshHold("/")}
          onRefresh={() => refreshHold()}
        />
      ),
  },
];

/** The route for an address; Org (home) for any other. */
export function routeFor(pathname: string): AppRoute {
  return ROUTES.find((route) => route.path === pathname) ?? ROUTES[0]!;
}

export interface NavEntry {
  label: string;
  glyph: string;
  /** Present once the entry's page is built; until then it is drawn but disabled. */
  path?: string;
}

/** EXPERIENCE.md, Information Architecture › Sidebar. */
export const NAV: NavEntry[] = [
  { label: "Org", glyph: "◎", path: "/" },
  { label: "Inbox", glyph: "▤" },
  { label: "Runs", glyph: "▷" },
  { label: "Workflows", glyph: "≡", path: "/workflows" },
  { label: "Tables", glyph: "▦" },
  { label: "Connectors", glyph: "⇄" },
  { label: "Dashboards", glyph: "◫" },
  { label: "Models & Costs", glyph: "¤", path: "/models" },
  { label: "Settings", glyph: "⚙", path: "/settings/history" },
];
