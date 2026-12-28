// Story 5.6 (R11, R14; EXPERIENCE "Cost meter"; DESIGN `cost-meter`): the
// toolbar's meter and the reads behind it. One read gives both what the
// company spent and what runs (`GET /api/v1/stop`), so the meter goes on by
// itself only while something runs.
import * as VisuallyHidden from "@radix-ui/react-visually-hidden";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { EventBus } from "../api/events";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { StopStateDto } from "../api/generated/StopStateDto";
import { Announcer, meterOf, meterWords, Ticker } from "./meter";
import "./costs.css";

export interface Spending {
  budgets: BudgetsDto | null;
  running: boolean;
  /** What a stop would end now, and whether one holds, as last read; null until it was read. */
  stop: StopStateDto | null;
  /** Whether the last read of `stop` succeeded: if not, its counts may be old. */
  stopRead: boolean;
  /** Reads `stop` again, at once. */
  readStop(): Promise<void>;
  /** Reads everything again, at most once a second. */
  refresh(): void;
}

/** The events after which the spend, the runs or the ask may be others. */
const MOVES = ['"run.updated"', '"step.updated"', '"inbox.updated"'];

/** Reads the week's spend and what runs; again when `revision` (the config's) moves. */
export function useSpending(api: Api, bus: EventBus, revision: number): Spending {
  const [shown, setShown] = useState<{ budgets: BudgetsDto | null; running: boolean }>({ budgets: null, running: false });
  const [stop, setStop] = useState<StopStateDto | null>(null);
  const [stopRead, setStopRead] = useState(false);
  /** Counts the reads: an older answer never replaces a newer one. */
  const reads = useRef({ asked: 0, shown: 0 });
  const ticker = useRef<Ticker | null>(null);

  const read = useCallback(async (): Promise<StopStateDto | null> => {
    reads.current.asked += 1;
    const mine = reads.current.asked;
    const answer = await api.get<StopStateDto>("/api/v1/stop");
    if (mine > reads.current.shown) {
      reads.current.shown = mine;
      setStopRead(answer.ok);
      // A failed read keeps the last state: the banner of a stop stays.
      if (answer.ok) setStop(answer.data);
    }
    return answer.ok ? answer.data : null;
  }, [api]);

  const readStop = useCallback(async () => {
    await read();
  }, [read]);
  const refresh = useCallback(() => ticker.current?.ask(), []);

  useEffect(() => {
    /** As last read: a failed read does not end a run. */
    let running = false;
    const own = new Ticker(async () => {
      const [answer, state] = await Promise.all([api.get<BudgetsDto>("/api/v1/budgets"), read()]);
      if (state !== null) running = state.runningWorkflows > 0;
      const now = { budgets: answer.ok ? answer.data : null, running };
      // The same figures stay the same object, so nothing reads again for them.
      setShown((last) => {
        const same = JSON.stringify(last.budgets) === JSON.stringify(now.budgets);
        return same && last.running === running ? last : { ...now, budgets: same ? last.budgets : now.budgets };
      });
      return running;
    });
    ticker.current = own;
    const ask = () => own.ask();
    const off = bus.subscribe((raw) => {
      if (typeof raw === "string" && MOVES.some((kind) => raw.includes(kind))) ask();
    });
    const offReconnect = bus.subscribeReconnect(ask);
    window.addEventListener("focus", ask);
    return () => {
      own.stop();
      off();
      offReconnect();
      window.removeEventListener("focus", ask);
    };
  }, [api, bus, read]);

  useEffect(() => ticker.current?.ask(), [revision, api, bus, read]);

  return { ...shown, stop, stopRead, readStop, refresh };
}

export function CostMeter({ spending, onOpen }: { spending: Spending; onOpen(): void }) {
  const { budgets, running } = spending;
  const meter = meterOf(budgets, running);
  const words = meterWords(meter);
  const [said, setSaid] = useState("");
  const [announcer] = useState(() => new Announcer());
  useEffect(() => {
    if (budgets === null) return;
    const next = announcer.hear(meterOf(budgets, running), budgets.week);
    if (next !== null) setSaid(next);
  }, [announcer, budgets, running]);

  return (
    <>
      <button
        type="button"
        className="cost-meter"
        data-testid="cost-meter"
        data-kind={meter.kind}
        data-running={meter.running}
        title="Open Costs"
        onClick={onOpen}
      >
        <svg className="cost-ring" viewBox="0 0 16 16" aria-hidden="true">
          <circle className="cost-ring-track" cx="8" cy="8" r="6" />
          {meter.percent > 0 && (
            <circle className="cost-ring-used" cx="8" cy="8" r="6" pathLength={100} strokeDasharray={`${meter.percent} 100`} />
          )}
        </svg>
        <span>
          <strong>{words.strong}</strong>
          {words.rest}
        </span>
      </button>
      <VisuallyHidden.Root>
        <span aria-live="polite" data-testid="cost-meter-said">
          {said}
        </span>
      </VisuallyHidden.Root>
    </>
  );
}
