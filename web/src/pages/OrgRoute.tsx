// Story 5.2 (D3, D4): the Org route's data. The page reads the runs that are
// running when it opens (so a page opened mid-run starts right), follows the
// events socket for step status, and re-reads the budgets when a step or run
// moves. A read that fails leaves the chart with what it has: idle seats and
// dashes, never a made-up figure.
import { useEffect, useMemo, useRef, useState } from "react";
import { ACCOUNTS_PATH } from "../accounts/calls";
import type { Api } from "../api/client";
import type { EventBus } from "../api/events";
import type { AccountsDto } from "../api/generated/AccountsDto";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { OrgDto } from "../api/generated/OrgDto";
import { IgnoreOffer } from "../decision/IgnoreOffer";
import { countOpen, type OpenItems, opensOf } from "../org/hats";
import { applyEvent, applyRead, EMPTY_LIVE, endRunningBefore, type LiveState } from "../org/live";
import { cloudSeats, useOffline } from "../org/network";
import type { EditsStore } from "../sheet/edits";
import { OrgPage, type OpenTarget } from "./OrgPage";

/** How long after an event the budgets are read again (events come in bursts). */
const REFRESH_AFTER_MS = 500;

function isMovement(raw: unknown): boolean {
  if (typeof raw !== "string") return false;
  return raw.includes('"step.updated"') || raw.includes('"run.updated"');
}

/** The steps of the runs that are running now; null when the read failed (then nothing is concluded from it). */
async function runningSteps(api: Api): Promise<unknown[] | null> {
  const runs = await api.get<Array<{ id?: unknown; status?: unknown }>>("/api/v1/runs");
  if (!runs.ok || !Array.isArray(runs.data)) return null;
  const ids = runs.data.filter((r) => r.status === "running" && typeof r.id === "string").map((r) => r.id as string);
  const details = await Promise.all(ids.map((id) => api.get<{ steps?: unknown }>(`/api/v1/runs/${encodeURIComponent(id)}`)));
  if (details.some((d) => !d.ok)) return null;
  return details.flatMap((d) => (d.ok && Array.isArray(d.data.steps) ? (d.data.steps as unknown[]) : []));
}

function stepId(step: unknown): string | null {
  const id = typeof step === "object" && step !== null ? (step as { id?: unknown }).id : undefined;
  return typeof id === "string" ? id : null;
}

export interface OrgRouteProps {
  org: OrgDto;
  api: Api;
  bus: EventBus;
  /** Story 5.10: with it, seats and teams are added, moved and removed here. */
  edits?: EditsStore;
  onOpen(target: OpenTarget): void;
  /** Where Accounts are added and managed. */
  onAccounts?(): void;
  /** Story 5.11: reads again whether the project is held, after an import. */
  onHold?(): void;
}

export function OrgRoute({ org, api, bus, edits, onOpen, onAccounts = () => {}, onHold = () => {} }: OrgRouteProps) {
  const [live, setLive] = useState<LiveState>(EMPTY_LIVE);
  const [budgets, setBudgets] = useState<BudgetsDto | null>(null);
  const [items, setItems] = useState<OpenItems | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    let open = true;
    const readBudgets = () => {
      void api.get<BudgetsDto>("/api/v1/budgets").then((answer) => {
        if (open && answer.ok) setBudgets(answer.data);
      });
    };
    // `latest` is the state the page shows. A read that starts now stands at its `seq`,
    // so an event that arrives while the read is out (a larger `seq`) is kept over it.
    let latest = EMPTY_LIVE;
    const show = (next: LiveState) => {
      latest = next;
      setLive(next);
    };
    const readRunning = () => {
      const floor = latest.seq;
      void runningSteps(api).then((steps) => {
        if (!open || steps === null) return;
        const ids = steps.map(stepId).filter((id): id is string => id !== null);
        show(endRunningBefore(applyRead(latest, steps, floor), ids, floor));
      });
    };
    readBudgets();
    readRunning();
    // The socket was down for a while: events in between were missed, so read again.
    const offReconnect = bus.subscribeReconnect(() => {
      readRunning();
      readBudgets();
    });
    const off = bus.subscribe((raw) => {
      show(applyEvent(latest, raw));
      if (isMovement(raw) && timer.current === null) {
        timer.current = setTimeout(() => {
          timer.current = null;
          readBudgets();
        }, REFRESH_AFTER_MS);
      }
    });
    return () => {
      open = false;
      off();
      offReconnect();
      if (timer.current !== null) clearTimeout(timer.current);
      timer.current = null;
    };
  }, [api, bus]);

  // Story 5.8: what the Reviewer and Developer hats count, read only when one
  // of them is declared. Of two reads out at once only the later is taken.
  const counted = org.hats.some((hat) => opensOf(hat) === "later");
  useEffect(() => {
    if (!counted) return;
    let latest = 0;
    const read = () => {
      latest += 1;
      const mine = latest;
      void api.get<unknown>("/api/v1/inbox").then((answer) => {
        if (mine === latest && answer.ok) setItems(countOpen(answer.data));
      });
    };
    read();
    const offReconnect = bus.subscribeReconnect(read);
    const off = bus.subscribe((raw) => {
      if (typeof raw === "string" && raw.includes('"inbox.updated"')) read();
    });
    return () => {
      latest = -1;
      off();
      offReconnect();
    };
  }, [api, bus, counted]);

  // Story 5.6: which Accounts are on this Mac, read once the browser is offline.
  const offline = useOffline();
  const [accounts, setAccounts] = useState<AccountsDto | null>(null);
  useEffect(() => {
    if (!offline) return;
    let open = true;
    void api.get<AccountsDto>(ACCOUNTS_PATH).then((answer) => {
      if (open && answer.ok) setAccounts(answer.data);
    });
    return () => {
      open = false;
    };
  }, [api, offline]);
  const waiting = useMemo(
    () => (offline ? cloudSeats(org.seats, accounts) : undefined),
    [offline, org.seats, accounts],
  );

  return (
    <>
      <IgnoreOffer api={api} />
      <OrgPage
        org={org}
        live={live}
        waiting={waiting}
        budgets={budgets}
        items={items}
        editor={edits === undefined ? undefined : { api, edits, onAccounts, onHold }}
        onOpen={onOpen}
      />
    </>
  );
}
