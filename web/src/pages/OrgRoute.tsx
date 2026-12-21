// Story 5.2 (D3, D4): the Org route's data. The page reads the runs that are
// running when it opens (so a page opened mid-run starts right), follows the
// events socket for step status, and re-reads the budgets when a step or run
// moves. A read that fails leaves the chart with what it has: idle seats and
// dashes, never a made-up figure.
import { useEffect, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { EventBus } from "../api/events";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { OrgDto } from "../api/generated/OrgDto";
import { applyEvent, applyStep, EMPTY_LIVE, type LiveState } from "../org/live";
import { OrgPage, type OpenTarget } from "./OrgPage";

/** How long after an event the budgets are read again (events come in bursts). */
const REFRESH_AFTER_MS = 500;

function isMovement(raw: unknown): boolean {
  if (typeof raw !== "string") return false;
  return raw.includes('"step.updated"') || raw.includes('"run.updated"');
}

async function runningSteps(api: Api): Promise<unknown[]> {
  const runs = await api.get<Array<{ id?: unknown; status?: unknown }>>("/api/v1/runs");
  if (!runs.ok || !Array.isArray(runs.data)) return [];
  const ids = runs.data.filter((r) => r.status === "running" && typeof r.id === "string").map((r) => r.id as string);
  const details = await Promise.all(ids.map((id) => api.get<{ steps?: unknown }>(`/api/v1/runs/${encodeURIComponent(id)}`)));
  return details.flatMap((d) => (d.ok && Array.isArray(d.data.steps) ? (d.data.steps as unknown[]) : []));
}

export function OrgRoute({ org, api, bus, onOpen }: { org: OrgDto; api: Api; bus: EventBus; onOpen(target: OpenTarget): void }) {
  const [live, setLive] = useState<LiveState>(EMPTY_LIVE);
  const [budgets, setBudgets] = useState<BudgetsDto | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    let open = true;
    const readBudgets = () => {
      void api.get<BudgetsDto>("/api/v1/budgets").then((answer) => {
        if (open && answer.ok) setBudgets(answer.data);
      });
    };
    readBudgets();
    void runningSteps(api).then((steps) => {
      if (open) setLive((state) => steps.reduce<LiveState>(applyStep, state));
    });
    const off = bus.subscribe((raw) => {
      setLive((state) => applyEvent(state, raw));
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
      if (timer.current !== null) clearTimeout(timer.current);
      timer.current = null;
    };
  }, [api, bus]);

  return <OrgPage org={org} live={live} budgets={budgets} onOpen={onOpen} />;
}
