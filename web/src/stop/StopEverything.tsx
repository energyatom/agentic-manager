// Story 5.6 (R14; EXPERIENCE "Stop everything"; mockups/key-org.html §5;
// DR-248, DR-332): the toolbar's Stop everything and Cmd+., the popover that
// says what will stop, the banner while it holds, Resume schedules and
// Release. Each is the person's own command to the server; nothing here
// resumes a schedule by itself, and no button resumes them all.
import { type ReactNode, useCallback, useEffect, useId, useRef, useState } from "react";
import type { Answer, Api } from "../api/client";
import type { ScheduleDto } from "../api/generated/ScheduleDto";
import type { StopStateDto } from "../api/generated/StopStateDto";
import { errorWords } from "../accounts/calls";
import { DialogPortal } from "../app/DialogRoot";
import type { TokenWaiter } from "../confirm/confirm";
import { PAUSED_STOP, useResume } from "./resume";
import "../confirm/confirm.css";
import "../sheet/sheet.css";
import "./stop.css";

const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/**
 * What has to happen before anything starts on its own again, to follow
 * "once" or "until"; `null` while nothing is stopped. Story 12.32: a stop
 * that could not be saved ends only with a restart, whatever is released.
 */
export function stoppedUntil(state: StopStateDto | null): string | null {
  if (state === null || !(state.held || state.heldUntilRestart)) return null;
  if (!state.heldUntilRestart) return "you release Stop everything";
  return state.held ? "you release Stop everything and the server restarts" : "the server restarts";
}

/** What Stop all does now, in words (DR-248: the runs that wait for a person too); `null`: not read. */
export function willStop(state: StopStateDto | null): string {
  if (state === null) {
    return "Stops every running workflow, cancels the runs that wait for you and pauses every schedule. Nothing is deleted; you resume each schedule yourself.";
  }
  const { runningWorkflows, branchesInFlight, approvedCalls, waitingRuns, interruptedRuns, activeSchedules, queuedRuns } =
    state;
  const parts: string[] = [];
  if (runningWorkflows > 0) {
    const branches =
      branchesInFlight === 0
        ? ""
        : ` (${branchesInFlight} parallel ${branchesInFlight === 1 ? "branch" : "branches"} in flight)`;
    parts.push(`stops ${count(runningWorkflows, "running workflow")}${branches}`);
  }
  if (approvedCalls > 0) parts.push(`interrupts ${count(approvedCalls, "approved action")}`);
  if (waitingRuns === 1) parts.push("cancels 1 run that waits for you (its Inbox item closes as run cancelled)");
  if (waitingRuns > 1) {
    parts.push(`cancels ${waitingRuns} runs that wait for you (their Inbox items close as run cancelled)`);
  }
  // Story 12.65 (DR-648).
  if (interruptedRuns === 1) parts.push("cancels 1 interrupted run whose hand-off waits for an AI review");
  if (interruptedRuns > 1) {
    parts.push(`cancels ${interruptedRuns} interrupted runs whose hand-offs wait for an AI review`);
  }
  // Story 12.46 (DR-628): a hand-off's queued run too, which no schedule owns
  // (story 12.65: and a hand-off that made none yet).
  if (queuedRuns > 0) parts.push(`cancels ${count(queuedRuns, "queued run")}`);
  if (activeSchedules > 0) parts.push(`pauses ${count(activeSchedules, "schedule")}`);
  const last = parts.pop();
  if (last === undefined) {
    const restart = state.heldUntilRestart ? " and the server restarts" : "";
    return `Nothing is running now. Nothing starts on its own until you release it${restart}.`;
  }
  const all = parts.length === 0 ? last : `${parts.join(", ")} and ${last}`;
  const after = activeSchedules > 0 ? "Nothing is deleted; you resume each schedule yourself." : "Nothing is deleted.";
  return `${all.charAt(0).toUpperCase()}${all.slice(1)}. ${after}`;
}

type Kind = "stop" | "resume" | "release";

export interface Stop {
  api: Api;
  /** As last read. */
  state: StopStateDto | null;
  /** Whether the last read succeeded: if not, `state` may be old. */
  known: boolean;
  /** Reads `state` again. */
  reread(): Promise<void>;
  open: Kind | null;
  show(kind: Kind): void;
  /** Closes the dialog of `kind`; another one, opened since, stays. */
  close(kind: Kind): void;
  /** The person released it, and has not dismissed the words that say so. */
  released: boolean;
  setReleased(released: boolean): void;
}

/** Which of the dialogs is open; Cmd+. (or Ctrl+.) opens the first from anywhere, a text field too. */
export function useStop(api: Api, state: StopStateDto | null, known: boolean, reread: () => Promise<void>): Stop {
  const [open, setOpen] = useState<Kind | null>(null);
  const [released, setReleased] = useState(false);
  const latest = useRef(reread);
  latest.current = reread;
  const show = useCallback((kind: Kind) => {
    // What it says it will stop is what runs now.
    void latest.current();
    setOpen(kind);
  }, []);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "." || !(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
      event.preventDefault();
      if (!event.repeat) show("stop");
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [show]);
  const close = useCallback((kind: Kind) => setOpen((now) => (now === kind ? null : now)), []);
  return { api, state, known, reread, open, show, close, released, setReleased };
}

export function StopButton({ stop }: { stop: Stop }) {
  return (
    <button
      type="button"
      className="button-secondary button-stop"
      title="Stop everything (⌘.)"
      aria-keyshortcuts="Meta+. Control+."
      aria-haspopup="dialog"
      onClick={() => stop.show("stop")}
    >
      <span className="stop-glyph" aria-hidden="true" />
      Stop everything
    </button>
  );
}

/** What the banner says of the stop that holds. */
function holdWords({ held, heldUntilRestart, queuedCancelOwed, queuedRuns, interruptedRuns }: StopStateDto): string {
  if (!heldUntilRestart) return "Nothing starts on its own until you release it.";
  // Story 12.42 (DR-621); story 12.65 (DR-648): an interrupted run's too.
  let queued = "";
  if (queuedCancelOwed && queuedRuns > 0) {
    queued += " Runs already in the queue can start after a restart until they are cancelled; the server keeps trying.";
  }
  if (queuedCancelOwed && interruptedRuns > 0) {
    queued +=
      " `agentic resume` can still start an interrupted run again, whose hand-off waits for an AI review, until that run is cancelled; the server keeps trying.";
  }
  if (!held) {
    return `This stop is in force now, but it could not be saved, so it will not hold after a restart. Nothing starts on its own until the server restarts; Release cannot end it.${queued}`;
  }
  return `Nothing starts on its own until you release Stop everything and the server restarts: an earlier stop could not be saved, and only a restart ends that one.${queued}`;
}

export function StopBanner({ stop }: { stop: Stop }) {
  if (stop.state === null || stoppedUntil(stop.state) === null) return null;
  return (
    <section className="config-banner stop-banner" aria-label="Everything is stopped">
      <p className="config-banner-text">
        <strong>Everything is stopped.</strong> {holdWords(stop.state)} A run you start yourself still runs.
      </p>
      <div className="config-banner-actions">
        {stop.state.stoppedSchedules > 0 && (
          <button type="button" className="button-secondary" aria-haspopup="dialog" onClick={() => stop.show("resume")}>
            Resume schedules…
          </button>
        )}
        {stop.state.held && (
          <button type="button" className="button-secondary" aria-haspopup="dialog" onClick={() => stop.show("release")}>
            Release…
          </button>
        )}
      </div>
    </section>
  );
}

/** After a release: what is still paused, with the way to where it is resumed, until it is dismissed. */
export function StopToast({ stop, onOpenWorkflows }: { stop: Stop; onOpenWorkflows(): void }) {
  if (!stop.released || stop.state?.held !== false) return null;
  const paused = stop.state.stoppedSchedules;
  const still =
    paused === 1
      ? " 1 schedule is still paused. Resume it in Workflows."
      : ` ${paused} schedules are still paused. Resume them in Workflows.`;
  const open = () => {
    stop.setReleased(false);
    onOpenWorkflows();
  };
  return (
    <div className="undo-toast stop-toast" role="status">
      <span>
        {stop.state.heldUntilRestart
          ? "The saved stop is released, but an earlier stop that could not be saved still holds until the server restarts."
          : "Stop everything is released."}
        {paused > 0 && still}
      </span>
      {paused > 0 && (
        <button type="button" className="undo-toast-button" onClick={open}>
          Open Workflows
        </button>
      )}
      <button type="button" className="undo-toast-button" onClick={() => stop.setReleased(false)}>
        Dismiss
      </button>
    </div>
  );
}

export function StopDialogs({ stop, waiter }: { stop: Stop; waiter: TokenWaiter }) {
  if (stop.open === "stop") return <StopDialog stop={stop} />;
  if (stop.open === "resume") return <ResumeDialog stop={stop} waiter={waiter} />;
  if (stop.open === "release") return <ReleaseDialog stop={stop} />;
  return null;
}

/** A native modal dialog; `[data-first]` has the focus, and Escape is `onClose`. */
export function Popover({ title, onClose, children }: { title: string; onClose(): void; children: ReactNode }) {
  const titleId = `stop-${useId().replace(/[^A-Za-z0-9]/g, "")}-title`;
  const opener = useRef<Element | null>(null);
  const attach = useCallback((d: HTMLDialogElement | null) => {
    if (d === null || d.open) return;
    opener.current = document.activeElement;
    if (typeof d.showModal === "function") d.showModal();
    else d.setAttribute("open", "");
    d.querySelector<HTMLElement>("[data-first]")?.focus();
  }, []);
  useEffect(
    () => () => {
      // Its button may have gone with the banner.
      const back = opener.current;
      if (back instanceof HTMLElement && back.isConnected && back !== document.body) back.focus();
      else document.getElementById("main")?.focus();
    },
    [],
  );
  return (
    <DialogPortal>
      <dialog
        ref={attach}
        className="widening-dialog"
        aria-labelledby={titleId}
        onCancel={(event) => {
          event.preventDefault();
          onClose();
        }}
      >
        <h2 id={titleId} className="widening-title">
          {title}
        </h2>
        {children}
      </dialog>
    </DialogPortal>
  );
}

export const Refused = ({ words }: { words: string | null }) =>
  words === null ? null : (
    <p className="widening-refusal" role="alert">
      {words}
    </p>
  );

/**
 * One command to the server at a time; `failed` holds why the last did not go
 * through. `leave` closes the dialog, but not while a command is on its way:
 * it cannot be called back, and its answer has to be seen.
 */
function useCommand(stop: Stop, kind: Kind) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const sent = useRef(false);
  const send = async (path: string): Promise<boolean> => {
    if (sent.current) return false;
    sent.current = true;
    setBusy(true);
    setFailed(null);
    try {
      let answer: Answer<unknown>;
      try {
        answer = await stop.api.post<unknown>(path, {});
      } catch {
        // The answer came but could not be read (DR-495): what the server did
        // is not known, so say that, read what stands, and let it be tried again.
        setFailed(
          `It is not known whether ${kind === "release" ? "the release" : "Stop everything"} went through. The page shows what stands now; try again if it is not what you wanted.`,
        );
        await stop.reread().catch(() => undefined);
        return false;
      }
      // Also after a refusal: part of it may be done.
      await stop.reread();
      if (!answer.ok) setFailed(errorWords(answer.error));
      return answer.ok;
    } finally {
      sent.current = false;
      setBusy(false);
    }
  };
  const leave = () => {
    if (!sent.current) stop.close(kind);
  };
  return { busy, failed, send, leave };
}

function StopDialog({ stop }: { stop: Stop }) {
  const { busy, failed, send, leave } = useCommand(stop, "stop");
  const stopAll = async () => {
    if (!(await send("/api/v1/stop"))) return;
    stop.setReleased(false);
    stop.close("stop");
  };
  return (
    <Popover title="Stop everything?" onClose={leave}>
      <p className="widening-lead">{willStop(stop.known ? stop.state : null)}</p>
      <Refused words={failed} />
      <div className="widening-actions">
        <button type="button" className="button-secondary" aria-disabled={busy} onClick={leave}>
          Cancel
        </button>
        <button type="button" className="button-primary button-stop-all" data-first aria-disabled={busy} onClick={() => void stopAll()}>
          Stop all
        </button>
      </div>
    </Popover>
  );
}

function ReleaseDialog({ stop }: { stop: Stop }) {
  const { busy, failed, send, leave } = useCommand(stop, "release");
  // What stands now, said only as far as it was read.
  const stands = !stop.known
    ? "It could not be released."
    : stop.state?.held === true
      ? "It could not be released, so everything is still stopped."
      : stop.state?.heldUntilRestart === true
        ? "A stop that could not be saved still holds until the server restarts."
        : "Nothing is stopped any more.";
  const release = async () => {
    if (!(await send("/api/v1/stop/release"))) return;
    stop.setReleased(true);
    stop.close("release");
  };
  const paused = stop.state?.stoppedSchedules ?? 0;
  const stay =
    paused === 0
      ? ""
      : ` No schedule is resumed for you: ${paused === 1 ? "1 stays paused until you resume it." : `${paused} stay paused until you resume each one.`}`;
  const after =
    stop.state?.heldUntilRestart === true
      ? "This releases the saved stop only. An earlier stop could not be saved and still holds: nothing starts on its own until the server restarts."
      : "Triggers, and schedules you have resumed, can start runs again.";
  return (
    <Popover title="Release Stop everything?" onClose={leave}>
      <p className="widening-lead">
        {`${after}${stay} Times missed during the stop are skipped, not caught up.`}
      </p>
      <Refused words={failed === null ? null : `${stands} ${failed}`} />
      <div className="widening-actions">
        <button type="button" className="button-primary" data-first aria-disabled={busy} onClick={leave}>
          Keep stopped
        </button>
        <button type="button" className="button-secondary" disabled={busy} onClick={() => void release()}>
          Release
        </button>
      </div>
    </Popover>
  );
}

function ResumeDialog({ stop, waiter }: { stop: Stop; waiter: TokenWaiter }) {
  const { api, reread } = stop;
  const until = stoppedUntil(stop.state);
  const [list, setList] = useState<ScheduleDto[] | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const done = useRef<HTMLButtonElement>(null);

  const read = useCallback(async () => {
    const answer = await api.get<ScheduleDto[]>("/api/v1/schedules");
    if (answer.ok) setList(answer.data.filter((s) => s.state === PAUSED_STOP));
    setUnread(answer.ok ? null : errorWords(answer.error));
  }, [api]);
  useEffect(() => void read(), [read]);
  const { busy, sending, failed, asked, press } = useResume(api, waiter, async () => {
    await Promise.all([read(), reread()]);
    // Its row went, and its button with it.
    done.current?.focus();
  });

  /** Not while a resume is on its way: its answer belongs on its row. */
  const leave = () => {
    if (!sending()) stop.close("resume");
  };

  return (
    <Popover title="Resume schedules" onClose={leave}>
      <p className="widening-lead">
        Each one resumes on its own.
        {until !== null && ` It starts again only after ${until}.`}
      </p>
      <Refused words={unread} />
      {list === null && unread === null && <p className="hold-note">Reading the schedules…</p>}
      {list?.length === 0 && <p className="hold-note">No schedule is paused by Stop everything.</p>}
      {list !== null && list.length > 0 && (
        <ul className="stop-list">
          {list.map((s) => {
            const mine = asked?.id === s.id ? asked : null;
            const label = `${s.workflow}, ${s.words}`;
            return (
              <li key={s.id} className="stop-row">
                <div className="stop-row-line">
                  <span className="stop-row-words">
                    <span className="stop-row-name">{s.workflow}</span>
                    <span className="stop-row-when">{s.words}</span>
                  </span>
                  <button
                    type="button"
                    className="button-secondary"
                    aria-label={mine === null ? `Resume ${label}` : `Yes, resume ${label}`}
                    aria-disabled={busy}
                    onClick={() => void press(s.id)}
                  >
                    {mine === null ? "Resume" : "Yes, resume"}
                  </button>
                </div>
                {mine !== null && (
                  <p className="stop-row-asks" role="status">
                    {mine.words}
                  </p>
                )}
                {failed?.id === s.id && <Refused words={failed.words} />}
              </li>
            );
          })}
        </ul>
      )}
      <div className="widening-actions">
        <button ref={done} type="button" className="button-primary" data-first aria-disabled={busy} onClick={leave}>
          Done
        </button>
      </div>
    </Popover>
  );
}
