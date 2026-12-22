// Story 5.1: the route table and the sidebar's entries. A later story adds
// its page here (one `ROUTES` entry, its `NAV` entry gets a `path`) and one
// Page route in crates/am-server/src/routes.rs.
import type { ReactNode } from "react";
import type { Api } from "../api/client";
import type { ConfigHoldDto } from "../api/generated/ConfigHoldDto";
import type { OrgDto } from "../api/generated/OrgDto";
import type { TokenWaiter } from "../confirm/confirm";
import type { EventBus } from "../api/events";
import { HoldPage } from "../pages/HoldPage";
import type { OpenTarget } from "../pages/OrgPage";
import { OrgRoute } from "../pages/OrgRoute";

/**
 * Story 5.2 (plan D7): the seat and team sheets are later stories, so Return
 * on the chart sets the address fragment they will read (`#seat=<id>`,
 * `#team=<id>`), and Back undoes it. No server route is involved.
 */
function openSheet(target: OpenTarget): void {
  window.history.pushState(null, "", `#${target.kind}=${encodeURIComponent(target.id)}`);
}

export interface RouteContext {
  org: OrgDto;
  /** Story 5.2: the events socket's frames other than confirm tokens. */
  bus: EventBus;
  /** Story 5.20: the hold as last read (null when it could not be read). */
  hold: ConfigHoldDto | null;
  api: Api;
  /** Story 5.20: the confirm tokens this page holds, in memory only. */
  waiter: TokenWaiter;
  navigate(path: string): void;
  /** Story 5.20: reads the hold again; `then` is where to go after. */
  refreshHold(then?: string): void;
}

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
    render: ({ org, api, bus }) => <OrgRoute org={org} api={api} bus={bus} onOpen={openSheet} />,
  },
  // Story 5.20: the held-project page; reached from the hold, not the sidebar.
  {
    path: "/hold",
    label: "Held project",
    render: ({ hold, api, waiter, navigate, refreshHold }) => (
        <HoldPage
          hold={hold ?? NOT_HELD}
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
  { label: "Workflows", glyph: "≡" },
  { label: "Tables", glyph: "▦" },
  { label: "Connectors", glyph: "⇄" },
  { label: "Dashboards", glyph: "◫" },
  { label: "Models & Costs", glyph: "¤" },
  { label: "Settings", glyph: "⚙" },
];
