// Story 5.1 (mockups/key-org.html §1): the sidebar and the toolbar around the
// content. Extension points for later stories are the `data-slot` elements:
// `hold-banner` (a plain held notice since the round-2 owner check; story
// 5.20 extends it with a link to the held-project page), `toolbar-actions` (the cost meter,
// Search, Assistant and Stop everything), `content` and the dialog root.
import * as Separator from "@radix-ui/react-separator";
import * as VisuallyHidden from "@radix-ui/react-visually-hidden";
import type { ReactNode } from "react";
import type { OrgDto } from "../api/generated/OrgDto";
import { showBanner } from "../confirm/confirm";
import { DialogRoot } from "./DialogRoot";
import { HoldBanner, type HoldView } from "./HoldBanner";
import { type AppRoute, NAV } from "./routes";
import { seatWords } from "./words";

function Sidebar({ org, route, navigate }: { org: OrgDto; route: AppRoute; navigate(path: string): void }) {
  return (
    <aside className="sidebar" data-slot="sidebar">
      <nav aria-label="Main">
        <ul className="nav-list">
          {NAV.map((entry) => (
            <li key={entry.label}>
              {entry.path !== undefined ? (
                <a
                  className="nav-item"
                  href={entry.path}
                  title={entry.label}
                  aria-current={entry.path === route.path ? "page" : undefined}
                  onClick={(event) => {
                    // A page load would drop the in-memory sign-in: move
                    // inside the page (story 5.20); already here, stay.
                    event.preventDefault();
                    if (entry.path !== undefined && entry.path !== route.path) navigate(entry.path);
                  }}
                >
                  <span className="nav-glyph" aria-hidden="true">
                    {entry.glyph}
                  </span>
                  <span className="nav-label">{entry.label}</span>
                </a>
              ) : (
                // Drawn, dimmed and saying so on screen (not only in a tooltip),
                // but not a link and not in the tab order.
                <span
                  className="nav-item nav-item-disabled"
                  aria-disabled="true"
                  title={`${entry.label}: not built yet`}
                >
                  <span className="nav-glyph" aria-hidden="true">
                    {entry.glyph}
                  </span>
                  <span className="nav-text">
                    <span className="nav-label">{entry.label}</span>
                    <span className="nav-note" data-slot="not-built">
                      not built yet
                    </span>
                  </span>
                </span>
              )}
            </li>
          ))}
        </ul>
      </nav>
      <Separator.Root className="sidebar-rule" decorative />
      <nav className="sidebar-teams" aria-label="Teams">
        <div className="sidebar-heading">Teams</div>
        <ul className="nav-list">
          {org.teams.map((team) => (
            <li key={team.id} className="nav-item">
              <span className="nav-label">{team.name}</span>
              <span className="nav-badge" aria-hidden="true">
                {team.seatCount}
              </span>
              <VisuallyHidden.Root>{seatWords(team.seatCount)}</VisuallyHidden.Root>
            </li>
          ))}
        </ul>
      </nav>
    </aside>
  );
}

/** DESIGN "Toolbar": the company's name, the meter, the breadcrumb, then the actions at the end. */
function Toolbar({ company, route, meter, actions }: { company: string; route: AppRoute; meter: ReactNode; actions: ReactNode }) {
  return (
    <header className="toolbar" data-slot="toolbar">
      <span className="company-name" data-slot="company-name">
        {company}
      </span>
      {meter}
      <nav aria-label="Breadcrumb">
        <ol className="breadcrumb">
          <li aria-current="page">{route.label}</li>
        </ol>
      </nav>
      <div className="toolbar-actions" data-slot="toolbar-actions">
        {actions}
      </div>
    </header>
  );
}

export interface ShellProps {
  org: OrgDto;
  /** The hold as last read; the banner shows on every route but `/hold`. */
  hold: HoldView;
  /** Story 5.33: config files from an earlier version wait on `/hold`. */
  updateWaits: boolean;
  route: AppRoute;
  /** Story 5.20: moves to a route inside the page. */
  navigate(path: string): void;
  /** Story 5.6: the toolbar's cost meter and Offline pill, after the company's name. */
  meter?: ReactNode;
  /** Story 5.6: Stop everything, at the toolbar's end. */
  actions?: ReactNode;
  /** Under the hold banner: Stop everything's (5.6), then the changed-on-disk one (5.3). */
  banner?: ReactNode;
  children: ReactNode;
}

export function Shell({ org, hold, updateWaits, route, navigate, meter, actions, banner, children }: ShellProps) {
  return (
    <div className="app">
      <a className="skip-link" href="#main">
        Skip to content
      </a>
      <Sidebar org={org} route={route} navigate={navigate} />
      <div className="main-column">
        <Toolbar company={org.company} route={route} meter={meter} actions={actions} />
        <div className="hold-banner" data-slot="hold-banner">
          {showBanner(hold.kind !== "clear", route.path) && (
            <HoldBanner hold={hold} updateWaits={updateWaits} navigate={navigate} />
          )}
        </div>
        {banner}
        <main id="main" className="content" data-slot="content" tabIndex={-1}>
          {children}
        </main>
      </div>
      <DialogRoot />
    </div>
  );
}
