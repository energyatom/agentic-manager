// Epic org-seats-ui story 7 (R12; EXPERIENCE "Workflows list"): one row per
// workflow: its team, its schedules in words with the next run, its last run
// against its estimate, and Run now with the estimate under it. A schedule
// that Stop everything paused says so in place of its next run and is resumed
// here, each on its own; there is no Resume all.
//
// Owner, 2026-12-29: Run now starts a run from this window, once per press.
// Cmd+Return goes to a row's Run now and, there, starts it; Cmd+R stays the
// browser's reload.
import { type KeyboardEvent as ReactKeyboardEvent, useCallback, useEffect, useRef, useState } from "react";
import { errorWords } from "../accounts/calls";
import type { Api } from "../api/client";
import type { EventBus } from "../api/events";
import type { RunStartBody } from "../api/generated/RunStartBody";
import type { RunStartDto } from "../api/generated/RunStartDto";
import type { ScheduleDto } from "../api/generated/ScheduleDto";
import type { WorkflowDto } from "../api/generated/WorkflowDto";
import type { TokenWaiter } from "../confirm/confirm";
import { Ticker } from "../costs/meter";
import { EstimateLine } from "../estimate/EstimateLine";
import { EstimateVsActual } from "../estimate/EstimateVsActual";
import { inTextField } from "../sheet/edits";
import { PAUSED_STOP, type Resume, useResume } from "../stop/resume";
import "../confirm/confirm.css";
import "../stop/stop.css";
import "./workflows.css";

export interface WorkflowsPageProps {
  api: Api;
  bus: EventBus;
  waiter: TokenWaiter;
  /** Moves when the config did: the estimates are read again at once. */
  revision: string | number;
  /** Each team's and each seat's name, by id. */
  teams: ReadonlyMap<string, string>;
  seats: ReadonlyMap<string, string>;
  /** What ends the stop that holds, to follow "once"; null while none does. */
  stoppedUntil: string | null;
  /** Reads again what a resume changed outside this page. */
  onResumed(): Promise<void>;
  navigate(path: string): void;
  /** For tests; the browser's own when absent. */
  locale?: string;
}

/** The events after which a row may read otherwise. */
const MOVES = ['"run.updated"', '"step.updated"', '"inbox.updated"'];
/** What no event tells: a schedule changed from the terminal, a new week. */
const POLL_MS = 4000;

const RUN_NOW = "[data-run-now]";

/** Reads one list again and again; an older answer never replaces a newer one. */
function useList<T>(api: Api, path: string) {
  const [list, setList] = useState<T[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const reads = useRef({ asked: 0, shown: 0 });
  const read = useCallback(async (): Promise<T[] | null> => {
    reads.current.asked += 1;
    const mine = reads.current.asked;
    const answer = await api.get<T[]>(path);
    if (mine > reads.current.shown) {
      reads.current.shown = mine;
      // A failed read keeps the rows, and says that they may be old.
      if (answer.ok) setList(answer.data);
      setFailed(answer.ok ? null : errorWords(answer.error));
    }
    return answer.ok ? answer.data : null;
  }, [api, path]);
  return { list, failed, read };
}

export function WorkflowsPage(props: WorkflowsPageProps) {
  const { api, bus, waiter, revision, teams, seats, stoppedUntil, onResumed, navigate, locale } = props;
  const workflows = useList<WorkflowDto>(api, "/api/v1/workflows");
  const schedules = useList<ScheduleDto>(api, "/api/v1/schedules");
  const [readFlows, readSchedules] = [workflows.read, schedules.read];
  const section = useRef<HTMLElement>(null);
  /** The row last worked in: where Cmd+Return goes. */
  const current = useRef<string | null>(null);

  const readAll = useCallback(async () => {
    const [flows] = await Promise.all([readFlows(), readSchedules()]);
    return flows?.some((one) => one.active !== null) ?? false;
  }, [readFlows, readSchedules]);

  useEffect(() => {
    const ticker = new Ticker(readAll);
    const ask = () => ticker.ask();
    const off = bus.subscribe((raw) => {
      if (typeof raw === "string" && MOVES.some((kind) => raw.includes(kind))) ask();
    });
    const offReconnect = bus.subscribeReconnect(ask);
    const timer = setInterval(ask, POLL_MS);
    window.addEventListener("focus", ask);
    return () => {
      ticker.stop();
      off();
      offReconnect();
      clearInterval(timer);
      window.removeEventListener("focus", ask);
    };
  }, [bus, readAll]);
  // Not through the ticker, which may hold a read back for a second.
  useEffect(() => void readAll(), [revision, readAll]);

  const runNowOf = useCallback((id: string | null) => {
    const rows = [...(section.current?.querySelectorAll<HTMLElement>("[data-workflow]") ?? [])];
    const row = rows.find((one) => one.dataset.workflow === id) ?? rows[0];
    return row?.querySelector<HTMLElement>(RUN_NOW) ?? null;
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Enter" || !(event.metaKey || event.ctrlKey) || event.shiftKey || event.altKey) return;
      const at = document.activeElement;
      if (event.defaultPrevented || inTextField(at) || document.querySelector('[role="dialog"]') !== null) return;
      event.preventDefault();
      if (event.repeat) return;
      if (at instanceof HTMLElement && at.matches(RUN_NOW)) at.click();
      else runNowOf(current.current)?.focus();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [runNowOf]);

  const resume = useResume(api, waiter, async (id) => {
    await Promise.all([readSchedules(), onResumed()]);
    // The pressed button went with the pause.
    runNowOf(schedules.list?.find((one) => one.id === id)?.workflow ?? null)?.focus();
  });

  const { list } = workflows;
  const failed = [...new Set([workflows.failed, schedules.failed])].filter((words) => words !== null);
  return (
    <section ref={section} className="workflows-page" aria-labelledby="workflows-title">
      <h1 id="workflows-title" className="page-title">
        Workflows
      </h1>
      {failed.map((words) => (
        <p key={words} className="widening-refusal" role="alert">
          {words}
        </p>
      ))}
      {list === null && failed.length === 0 && <p className="hold-note">Reading the workflows…</p>}
      {list?.length === 0 && (
        <>
          <p className="empty-state">No workflows yet: one added to this company’s files shows here.</p>
          <button type="button" className="button-secondary workflows-empty" onClick={() => navigate("/")}>
            Open Org
          </button>
        </>
      )}
      {list !== null && list.length > 0 && (
        <ul className="workflow-list">
          {list.map((one) => (
            <WorkflowRow
              key={one.id}
              api={api}
              workflow={one}
              team={teams.get(one.team) ?? one.team}
              seats={seats}
              schedules={schedules.list?.filter((s) => s.workflow === one.id) ?? null}
              stoppedUntil={stoppedUntil}
              resume={resume}
              onStarted={readAll}
              onWorkedIn={() => (current.current = one.id)}
              locale={locale}
            />
          ))}
        </ul>
      )}
    </section>
  );
}

interface RowProps {
  api: Api;
  workflow: WorkflowDto;
  team: string;
  seats: ReadonlyMap<string, string>;
  /** Null until they were read. */
  schedules: ScheduleDto[] | null;
  stoppedUntil: string | null;
  resume: Resume;
  onStarted(): Promise<unknown>;
  onWorkedIn(): void;
  locale: string | undefined;
}

/** What a start came to, whether this press or an earlier one with its key made the run. */
function startedWords(status: string): string {
  if (status === "queued") return "Queued behind the run that is going.";
  if (["succeeded", "failed", "cancelled"].includes(status)) return "Started, and it has ended already.";
  return "Started.";
}

/**
 * The key of each workflow's press that no answer has named a run for yet. In
 * the tab's own storage, so leaving or reloading the page keeps it; a key
 * names one press and opens nothing.
 */
const unanswered = {
  at: (workflow: string) => `run-now:${workflow}`,
  memory: new Map<string, string>(),
  get(workflow: string): string | null {
    const kept = this.memory.get(workflow) ?? null;
    try {
      return kept ?? window.sessionStorage.getItem(this.at(workflow));
    } catch {
      return kept;
    }
  },
  set(workflow: string, key: string): void {
    try {
      window.sessionStorage.setItem(this.at(workflow), key);
    } catch {
      this.memory.set(workflow, key);
    }
  },
  drop(workflow: string): void {
    this.memory.delete(workflow);
    try {
      window.sessionStorage.removeItem(this.at(workflow));
    } catch {
      // Storage is off: the key was in memory only.
    }
  },
};

/**
 * Starts a run, one for each press: one request at a time, and the same key
 * until an answer names the run, so a press after a lost answer finds the run
 * the first one started.
 */
function useRunNow(api: Api, workflow: string, last: string | undefined, onStarted: () => Promise<unknown>) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  /** What it came to, and the last run that had ended when it was pressed. */
  const [started, setStarted] = useState<{ words: string; last: string | undefined } | null>(null);
  const sent = useRef(false);

  const start = async () => {
    if (sent.current) return;
    sent.current = true;
    setBusy(true);
    setFailed(null);
    setStarted(null);
    const idempotencyKey = unanswered.get(workflow) ?? crypto.randomUUID();
    unanswered.set(workflow, idempotencyKey);
    try {
      const body: RunStartBody = { workflow, idempotencyKey };
      const answer = await api.post<RunStartDto>("/api/v1/runs", body);
      if (answer.ok) {
        unanswered.drop(workflow);
        setStarted({ words: startedWords(answer.data.status), last });
      } else setFailed(errorWords(answer.error));
    } catch {
      setFailed("The answer could not be read. Press Run now again: it starts no second run.");
    } finally {
      sent.current = false;
      setBusy(false);
    }
    await onStarted();
  };
  return { busy, failed, started, start };
}

function WorkflowRow(props: RowProps) {
  const { api, workflow, team, seats, schedules, stoppedUntil, resume, onStarted, onWorkedIn, locale } = props;
  const { id, name, estimate, problem, capWarning, lastRun, active } = workflow;
  const { busy, failed, started, start } = useRunNow(api, id, lastRun?.id, onStarted);
  const about = `about-${id}`;
  const off = busy || problem !== null;
  // Once a run has ended since, the last run says how things stand.
  const said = started !== null && started.last === lastRun?.id ? started.words : "";
  const onKeyDown = (event: ReactKeyboardEvent) => {
    // A key held down is one press.
    if (event.repeat && event.key === "Enter") event.preventDefault();
  };
  return (
    <li className="workflow-row" data-workflow={id} onFocus={onWorkedIn}>
      <div className="workflow-about">
        <h2 className="workflow-name">{name}</h2>
        <p className="workflow-note">{team}</p>
        {schedules?.length === 0 && <p className="workflow-note">No schedule</p>}
        {schedules?.map((one) => (
          <ScheduleLine
            key={one.id}
            schedule={one}
            name={name}
            stoppedUntil={stoppedUntil}
            resume={resume}
            locale={locale}
          />
        ))}
      </div>
      <div className="workflow-last">
        {active !== null && (
          <p className="workflow-active">{active.status === "queued" ? "Queued" : "Running now"}</p>
        )}
        {lastRun === null ? (
          active === null && <p className="workflow-note">Not run yet</p>
        ) : (
          <>
            {lastRun.finishedAt !== null && (
              <p className="workflow-note">
                Last run <When at={lastRun.finishedAt} locale={locale} />
              </p>
            )}
            <EstimateVsActual run={lastRun} locale={locale} />
          </>
        )}
      </div>
      <div className="workflow-run">
        <button
          type="button"
          className="button-primary"
          data-run-now
          aria-label={`Run now, ${name}`}
          aria-describedby={about}
          aria-disabled={off}
          title="Run now (⌘↩)"
          onKeyDown={onKeyDown}
          onClick={(event) => {
            // The second click of a double-click is the same press.
            if (!off && event.detail < 2) void start();
          }}
        >
          Run now
        </button>
        {problem === null ? (
          <EstimateLine id={about} estimate={estimate} warning={capWarning} seats={seats} locale={locale} />
        ) : (
          <p id={about} className="workflow-problem">
            {problem}
          </p>
        )}
        <p className="workflow-note" role="status">
          {said}
        </p>
        {failed !== null && (
          <p className="widening-refusal" role="alert">
            {failed}
          </p>
        )}
      </div>
    </li>
  );
}

const PAUSED: Record<string, string> = {
  [PAUSED_STOP]: "Paused by Stop everything",
  "paused:budget": "Paused: a budget was used up",
  "paused:invalid-config": "Paused: its settings were not valid",
};

interface ScheduleLineProps {
  schedule: ScheduleDto;
  /** The workflow's name. */
  name: string;
  stoppedUntil: string | null;
  resume: Resume;
  locale: string | undefined;
}

function ScheduleLine({ schedule, name, stoppedUntil, resume, locale }: ScheduleLineProps) {
  const { id, words, state, nextFire } = schedule;
  const paused = state !== "active";
  const asked = resume.asked?.id === id ? resume.asked : null;
  const label = `${name}, ${words}`;
  return (
    <div className="workflow-schedule">
      <p className="workflow-words">{words}</p>
      {paused ? (
        <p className="workflow-note">{PAUSED[state] ?? "Paused"}</p>
      ) : stoppedUntil !== null ? (
        <p className="workflow-note">Starts again once {stoppedUntil}</p>
      ) : (
        nextFire !== null && (
          <p className="workflow-note">
            Next run <When at={nextFire} locale={locale} />
          </p>
        )
      )}
      {paused && (
        <button
          type="button"
          className="button-secondary"
          aria-label={asked === null ? `Resume ${label}` : `Yes, resume ${label}`}
          aria-disabled={resume.busy}
          onClick={() => void resume.press(id)}
        >
          {asked === null ? "Resume" : "Yes, resume"}
        </button>
      )}
      {asked !== null && (
        <p className="stop-row-asks" role="status">
          {asked.words}
        </p>
      )}
      {resume.failed?.id === id && (
        <p className="widening-refusal" role="alert">
          {resume.failed.words}
        </p>
      )}
    </div>
  );
}

function When({ at, locale }: { at: string; locale: string | undefined }) {
  const date = new Date(at);
  const words = Number.isNaN(date.getTime())
    ? at
    : date.toLocaleString(locale, { dateStyle: "medium", timeStyle: "short" });
  return <time dateTime={at}>{words}</time>;
}
