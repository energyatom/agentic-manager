// Story 5.1: the route table and the sidebar's entries. A later story adds
// its page here (one `ROUTES` entry, its `NAV` entry gets a `path`) and one
// Page route in crates/am-server/src/routes.rs.
import type { ReactNode } from "react";
import type { OrgDto } from "../api/generated/OrgDto";
import { OrgPage } from "../pages/OrgPage";

export interface RouteContext {
  org: OrgDto;
}

export interface AppRoute {
  path: string;
  /** The sidebar entry and the breadcrumb's words. */
  label: string;
  render(context: RouteContext): ReactNode;
}

export const ROUTES: AppRoute[] = [{ path: "/", label: "Org", render: ({ org }) => <OrgPage org={org} /> }];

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
