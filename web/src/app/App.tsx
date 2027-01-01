// Story 5.1: sign in, read the org, show the shell. The sign-in runs once per
// page load (a launch code is single use). The hold is read with the org,
// and the shell says so when the project is held (5.1 review round 2).
//
// Story 5.20 (AD-16): while the project is held the shell opens the
// held-project page first and the other routes show the banner, which links
// to it; the session's events WebSocket brings its confirm tokens, held in a
// `TokenWaiter` in memory only. Moving between routes stays inside the page
// (a page load would drop the in-memory sign-in).
//
// Story 5.3: the seat sheet (`#seat=<id>`, Esc closes), the Undo toast,
// Cmd+Z and Shift+Cmd+Z, and the banner for a config file that changed
// outside the app. The server has no push for it, so the page asks
// `GET /api/v1/config/outside` at sign-in, every few seconds, when the window
// regains focus and after an undo or a Reload.
//
// Story 5.16 (AD-32): before the org the page asks `GET /api/v1/status`. A
// folder with no company yet shows the first-run wizard, or why it cannot
// hold one; the wizard gives way to the shell once its last step is done.
// Story 5.19: a project that stays closed shows what its person can decide.
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { type Api, createApi, getHold, getOrg } from "../api/client";
import { connectEvents, EventBus, type EventSocket } from "../api/events";
import type { OrgDto } from "../api/generated/OrgDto";
import type { OutsideDto } from "../api/generated/OutsideDto";
import type { ProjectStatusDto } from "../api/generated/ProjectStatusDto";
import { pairWithCode, type SignInEnv, type SignInResult, signInFromLocation } from "../api/session";
import {
  confirmReview,
  keepCurrentAccess,
  landingPath,
  type Refusal as ConfirmRefusal,
  reloadOutside,
  TokenWaiter,
} from "../confirm/confirm";
import { WideningDialog } from "../confirm/WideningDialog";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";
import { CostMeter, useSpending } from "../costs/CostMeter";
import { DecisionPage } from "../decision/DecisionPage";
import { useOffline } from "../org/network";
import type { OpenTarget } from "../pages/OrgPage";
import { DirectionSheet } from "../sheet/DirectionSheet";
import { EditsStore, inTextField, shortcutOf } from "../sheet/edits";
import { SeatSheet } from "../sheet/SeatSheet";
import { UndoToast } from "../sheet/UndoToast";
import { StopBanner, StopButton, StopDialogs, StopToast, useStop } from "../stop/StopEverything";
import type { Held, Lost } from "../update/ConfigUpdatePage";
import { readUpdate, type Trouble } from "../update/update";
import type { ConfigUpdateDto } from "../api/generated/ConfigUpdateDto";
import { FolderRefused, STATUS_PATH, Wizard } from "../wizard/Wizard";
import { ConfigBanner } from "./ConfigBanner";
import { type HoldView, holdViewOf } from "./HoldBanner";
import { PairingForm, type Refusal } from "./PairingForm";
import { routeFor } from "./routes";
import { Shell } from "./Shell";

type State =
  | { kind: "signing-in" }
  | { kind: "needs-pairing"; refusal: Refusal | null }
  | { kind: "loading-org" }
  | { kind: "first-run"; api: Api; status: ProjectStatusDto }
  | { kind: "org-failed"; refusal: Refusal }
  /** `orgMark`: the `EditsStore.chartMark` that `org` was asked for at (5.49). */
  | { kind: "ready"; org: OrgDto; orgMark: number; api: Api; edits: EditsStore; outside: OutsideDto | null };

/** How often the page asks whether a config file changed outside the app. */
export const OUTSIDE_POLL_MS = 4000;

/** `am_api::EVENT_PROJECT_UPDATED`. */
const PROJECT_UPDATED = "project.updated";

/** An event frame's kind; null for anything else. */
function kindOf(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  try {
    const frame: unknown = JSON.parse(raw);
    if (typeof frame !== "object" || frame === null || !("kind" in frame)) return null;
    return typeof frame.kind === "string" ? frame.kind : null;
  } catch {
    return null;
  }
}

/** The sheets the address names: a seat's own, and the owner's two of story 5.8. */
const SHEET_HASH = /^#(seat|goals|guidance)=(.+)$/;

interface OpenSheet {
  kind: "seat" | "goals" | "guidance";
  /** The seat's id. */
  id: string;
}

function sheetOfHash(hash: string): OpenSheet | null {
  const found = SHEET_HASH.exec(hash);
  if (found === null || found[2] === undefined) return null;
  try {
    return { kind: found[1] as OpenSheet["kind"], id: decodeURIComponent(found[2]) };
  } catch {
    return null;
  }
}

/** What Reload is waiting on: a widening to confirm (the held page's dialog, reused). */
interface Review {
  requestId: string;
  sentences: UntrustedTextDto[];
  words: string;
  sourceIdsToType: string[];
}

interface ReadyProps {
  org: OrgDto;
  orgMark: number;
  /** Reads the org again and shows it; the same function at every render. */
  readOrgOf(api: Api, edits: EditsStore): Promise<void>;
  api: Api;
  edits: EditsStore;
  initialOutside: OutsideDto | null;
  hold: HoldView;
  path: string;
  navigate(path: string): void;
  bus: EventBus;
  waiter: TokenWaiter;
  /** False when the hold or the waiting files could not be read. */
  refreshHold(then?: string): Promise<boolean>;
  /** Story 5.33: the config files that wait for an update (null: none). */
  update: ConfigUpdateDto | null;
  unread: boolean;
  trouble: Trouble | null;
  onTrouble(trouble: Trouble | null): void;
  lost: Lost | null;
  onLost(held: Held, lost: Lost): void;
  updateSaid: string;
  readAgain(): Promise<Held>;
  onRead(held: Held, words: string, written: boolean, failed: boolean): void;
}

function Ready({
  org,
  orgMark,
  readOrgOf,
  api,
  edits,
  initialOutside,
  hold,
  path,
  navigate,
  bus,
  waiter,
  refreshHold: readHoldAgain,
  update,
  unread,
  trouble,
  onTrouble,
  lost,
  onLost,
  updateSaid,
  readAgain,
  onRead,
}: ReadyProps) {
  const route = routeFor(path);
  const snap = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
  const [outside, setOutside] = useState<OutsideDto | null>(initialOutside);
  const [sheet, setSheet] = useState<OpenSheet | null>(null);
  /** The card the sheet was opened from, when it is not the seat's first (5.8). */
  const card = useRef<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const [review, setReview] = useState<Review | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [dialogRefusal, setDialogRefusal] = useState<ConfirmRefusal | null>(null);
  const lastRevision = useRef(snap.revision);
  // Story 5.6: the week's spend, what runs, and Stop everything.
  const spending = useSpending(api, bus, snap.revision);
  const stop = useStop(api, spending.stop, spending.stopRead, spending.readStop);
  const offline = useOffline();
  const [toCosts, setToCosts] = useState(false);
  const onAtCosts = useCallback(() => setToCosts(false), []);
  const openCosts = () => {
    setToCosts(true);
    navigate("/models");
  };
  const { refresh } = spending;

  const readOutside = useCallback(async () => {
    const answer = await api.get<OutsideDto>("/api/v1/config/outside");
    setOutside(answer.ok ? answer.data : null);
  }, [api]);

  const readOrg = useCallback(() => readOrgOf(api, edits), [readOrgOf, api, edits]);

  // Story 5.49: the chart is drawn (a child's effects run first), so a key that waited for it can act.
  useEffect(() => edits.chartShows(orgMark), [edits, org, orgMark]);

  // The page asks again every few seconds and when the window is looked at,
  // and then reads the org too: a goal or note may have ended meanwhile (5.8).
  useEffect(() => {
    const timer = setInterval(() => {
      void readOutside();
      // A stop or a release from the terminal sends no event of its own, nor
      // does a new week; and a figure that could not be read comes back.
      refresh();
    }, OUTSIDE_POLL_MS);
    const onFocus = () => {
      void readOutside();
      void readOrg();
    };
    window.addEventListener("focus", onFocus);
    return () => {
      clearInterval(timer);
      window.removeEventListener("focus", onFocus);
    };
  }, [readOutside, readOrg, refresh]);

  // An undo, a redo, a Reload or a saved goal or note moved the config: ask again.
  useEffect(() => {
    if (snap.revision === lastRevision.current) return;
    lastRevision.current = snap.revision;
    void readOutside();
    void readOrg();
  }, [snap.revision, readOutside, readOrg]);

  // Story 5.17: a name, a role, a tint or a model saved in the sheet is on the
  // card behind it at once.
  const lastSaves = useRef(snap.saves);
  useEffect(() => {
    if (snap.saves === lastSaves.current) return;
    lastSaves.current = snap.saves;
    void readOrg();
  }, [snap.saves, readOrg]);

  // Cmd+Z and Shift+Cmd+Z act on the config from anywhere but a text field,
  // which keeps its own undo.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const shortcut = shortcutOf(event);
      if (shortcut === null) return;
      if (inTextField(event.target as Element | null) || inTextField(document.activeElement)) return;
      event.preventDefault();
      void (shortcut === "undo" ? edits.undo() : edits.redo());
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [edits]);

  // Back and Forward move the sheet with the address.
  useEffect(() => {
    const sync = () => setSheet(sheetOfHash(window.location.hash));
    window.addEventListener("popstate", sync);
    window.addEventListener("hashchange", sync);
    return () => {
      window.removeEventListener("popstate", sync);
      window.removeEventListener("hashchange", sync);
    };
  }, []);

  /** Story 5.36 (DR-492): while older files wait, a goal or note cannot be saved, so its sheet stays shut. */
  const waitsForUpdate = (kind: string) => update !== null && (kind === "goals" || kind === "guidance");

  const openSheet = (target: OpenTarget) => {
    if (waitsForUpdate(target.kind)) {
      edits.warn("This project's config files are waiting for an update. Goals and notes can be changed once it is done.");
      navigate("/hold");
      return;
    }
    window.history.pushState(null, "", `#${target.kind}=${encodeURIComponent(target.id)}`);
    card.current = target.card ?? null;
    if (target.kind !== "team") setSheet({ kind: target.kind, id: target.id });
  };

  const closeSheet = () => {
    window.history.replaceState(null, "", window.location.pathname + window.location.search);
    setSheet(null);
    if (sheet === null) return;
    const own = `seat:${sheet.id}`;
    const from = card.current?.startsWith(`${own}/`) ? card.current : own;
    const nodes = [...document.querySelectorAll<HTMLElement>("[data-node-id]")];
    (nodes.find((el) => el.dataset.nodeId === from) ?? nodes.find((el) => el.dataset.nodeId === own))?.focus();
  };

  // Story 5.33: what was read while the files could not be says nothing of them now.
  const refreshHold = async (then?: string) => {
    const read = await readHoldAgain(then);
    if (read && unread) setOutside(null);
    return read;
  };

  const finishReload = () => {
    edits.clearConflicts();
    edits.bump();
    void refreshHold();
  };

  // Answers why nothing was taken in or is to be confirmed, or null: the
  // banner shows it only while a file changed, and the seat sheet asks too.
  const reload = async (): Promise<string | null> => {
    if (busy) return null;
    setBusy(true);
    setRefusal(null);
    const out = await reloadOutside(api, waiter);
    setBusy(false);
    if (out.kind === "taken-in") {
      finishReload();
      return null;
    }
    if (out.kind === "refused") {
      const words = out.fix ? `${out.message} ${out.fix}` : out.message;
      setRefusal(words);
      void readOutside();
      return words;
    }
    const { requestId, sentences, words, sourceIdsToType } = out;
    setDialogRefusal(null);
    setReview({ requestId, sentences, words, sourceIdsToType });
    return null;
  };

  const confirm = async (typed: string[]) => {
    if (review === null || confirming) return;
    setConfirming(true);
    const done = await confirmReview(api, waiter, review.requestId, typed);
    setConfirming(false);
    if (done.ok) {
      setReview(null);
      return finishReload();
    }
    setDialogRefusal(done.fix === undefined ? { message: done.message } : { message: done.message, fix: done.fix });
    void readOutside();
  };

  const keep = () => {
    keepCurrentAccess(waiter);
    setReview(null);
    setDialogRefusal(null);
  };

  const current = hold.kind === "held" ? hold.hold : null;
  // Over the Workflows list too: a model changed there moves its estimates.
  const overSheet = route.path === "/" || route.path === "/workflows";
  const showSheet = overSheet && !(sheet !== null && waitsForUpdate(sheet.kind)) ? sheet : null;

  return (
    <Shell
      org={org}
      hold={hold}
      updateWaits={update !== null && lost === null}
      route={route}
      navigate={navigate}
      meter={
        <>
          <CostMeter spending={spending} onOpen={openCosts} />
          {offline && <span className="offline-pill">Offline</span>}
        </>
      }
      actions={<StopButton stop={stop} />}
      banner={
        <>
          <StopBanner stop={stop} />
          {/* Story 5.33: files that wait for their update are not broken ones,
              nor known to be while a held project's files cannot be read. */}
          <ConfigBanner
            outside={hold.kind === "held" && (update !== null || unread) ? null : outside}
            conflicts={snap.conflicts}
            busy={busy}
            refusal={refusal}
            onReload={() => void reload()}
          />
        </>
      }
    >
      {route.render({
        org,
        bus,
        hold: current,
        api,
        waiter,
        navigate,
        refreshHold,
        edits,
        outside,
        openSheet,
        update,
        unread,
        trouble,
        onTrouble,
        lost,
        onLost: (held, what) => {
          setOutside(null);
          onLost(held, what);
        },
        updateSaid,
        readAgain,
        onRead: (held, words, written, failed) => {
          // What was read while the files waited says nothing of them now.
          if (written || held.update === null) setOutside(null);
          onRead(held, words, written, failed);
        },
        budgets: spending.budgets,
        toCosts,
        onAtCosts,
        stop,
      })}
      {showSheet?.kind === "seat" && (
        <SeatSheet
          key={showSheet.id}
          api={api}
          seatId={showSheet.id}
          edits={edits}
          onClose={closeSheet}
          brain={{ waiter, onReview: reload, onManageAccounts: () => navigate("/models") }}
        />
      )}
      {showSheet !== null && showSheet.kind !== "seat" && (
        <DirectionSheet
          key={showSheet.kind}
          api={api}
          kind={showSheet.kind}
          seatId={showSheet.id}
          org={org}
          edits={edits}
          onClose={closeSheet}
          onSeatSheet={() => openSheet({ kind: "seat", id: showSheet.id, ...(card.current === null ? {} : { card: card.current }) })}
        />
      )}
      <UndoToast edits={edits} />
      <StopToast stop={stop} onOpenWorkflows={() => navigate("/workflows")} />
      <StopDialogs stop={stop} waiter={waiter} />
      {review !== null && (
        <WideningDialog
          open
          sentences={review.sentences}
          words={review.words}
          sourceIdsToType={review.sourceIdsToType}
          pageCount={review.sentences.length}
          busy={confirming}
          refusal={dialogRefusal}
          onKeep={keep}
          onConfirm={(typed) => void confirm(typed)}
        />
      )}
      {/* Story 5.10: an undo, a redo or a change of the chart to confirm. */}
      {snap.review !== null && (
        <WideningDialog
          open
          sentences={snap.review.sentences}
          words={snap.review.words}
          sourceIdsToType={[]}
          pageCount={snap.review.sentences.length}
          busy={snap.review.busy}
          refusal={null}
          confirmWords={snap.review.confirmWords}
          flag={snap.review.flag}
          // A copy of a seat may widen nothing and is confirmed all the same.
          oneLead="This can widen what the project's seats can touch, so it needs your confirmation."
          onKeep={() => edits.keepCurrent()}
          onConfirm={() => void edits.confirmReview()}
        />
      )}
    </Shell>
  );
}

export function App({ env }: { env: SignInEnv }) {
  const [state, setState] = useState<State>({ kind: "signing-in" });
  const [held, setHeld] = useState<Held>({ hold: { kind: "clear" }, update: null });
  /** Story 5.33: what the held page says of an update just made. */
  const [updateSaid, setUpdateSaid] = useState("");
  const [trouble, setTrouble] = useState<Trouble | null>(null);
  const [lost, setLost] = useState<Lost | null>(null);
  const [path, setPath] = useState(env.pathname);
  const started = useRef(false);
  const waiter = useRef(new TokenWaiter());
  const bus = useRef(new EventBus());
  const socket = useRef<EventSocket | null>(null);
  /** The wizard is over, or there was none: it does not come back. */
  const inShell = useRef(false);
  // The Inbox item `agentic open --item` named; the Inbox story shows it.
  const pendingItem = useRef<string | null>(null);

  /** Counts the reads of the org: an older answer never replaces a newer one. */
  const orgReads = useRef({ asked: 0, shown: 0 });
  const readOrgOf = useCallback(async (api: Api, edits: EditsStore) => {
    const reads = orgReads.current;
    reads.asked += 1;
    const mine = reads.asked;
    const orgMark = edits.chartMark();
    const answer = await getOrg(api);
    if (!answer.ok && mine === reads.asked) edits.chartUnread();
    if (!answer.ok || mine < reads.shown) return;
    reads.shown = mine;
    setState((now) => (now.kind === "ready" ? { ...now, org: answer.data, orgMark } : now));
  }, []);

  const here = useRef(env.pathname);
  here.current = path;
  const navigate = (to: string) => {
    if (to === here.current) return;
    here.current = to;
    env.pushUrl?.(to);
    setPath(to);
    setUpdateSaid("");
  };

  // Story 5.33: the hold and, while held, the config files that wait for an
  // update. What cannot be read stays as `last` had it.
  const readHeld = async (api: Api, last: Held["update"]): Promise<Held> => {
    const hold = holdViewOf(await getHold(api));
    if (hold.kind === "clear") return { hold, update: null };
    const update = hold.kind === "unknown" ? "failed" : await readUpdate(api);
    return update === "failed" ? { hold, update: last, unread: true } : { hold, update };
  };

  const signedIn = async (result: SignInResult) => {
    pendingItem.current = result.pendingItem;
    if (result.kind === "needs-pairing") return setState({ kind: "needs-pairing", refusal: null });
    if (result.kind === "failed") {
      const refusal: Refusal = result.fix ? { message: result.message, fix: result.fix } : { message: result.message };
      return setState({ kind: "needs-pairing", refusal });
    }
    setState({ kind: "loading-org" });
    const api = createApi(env.fetch, result.csrf);
    if (env.openSocket !== undefined && env.eventsUrl !== undefined && socket.current === null) {
      socket.current = connectEvents(env.openSocket, env.eventsUrl, result.csrf, waiter.current, bus.current);
    }
    await readStatus(api);
  };

  /** Story 5.16: shows the wizard, the folder's refusal or the org. */
  const showStatus = (api: Api, status: ProjectStatusDto) => {
    if (inShell.current) return;
    if (status.project !== "not-open" && status.step === null) {
      inShell.current = true;
      setState({ kind: "loading-org" });
      void openOrg(api);
    } else setState({ kind: "first-run", api, status });
  };

  /** A status that cannot be read leaves it to the org's own answer. */
  const readStatus = async (api: Api) => {
    const read = await api.get<ProjectStatusDto>(STATUS_PATH);
    showStatus(api, read.ok ? read.data : { project: "open", folder: null, refusal: null, step: null, decision: null });
  };

  // Another page may have finished a step: the server says when a project
  // opened, and what a dropped socket missed is read again.
  const waiting = state.kind === "first-run" ? state.api : null;
  useEffect(() => {
    if (waiting === null) return;
    const again = async () => {
      const read = await waiting.get<ProjectStatusDto>(STATUS_PATH);
      if (read.ok) showStatus(waiting, read.data);
    };
    const offEvents = bus.current.subscribe((raw) => {
      if (kindOf(raw) === PROJECT_UPDATED) void again();
    });
    const offReconnect = bus.current.subscribeReconnect(() => void again());
    return () => {
      offEvents();
      offReconnect();
    };
  }, [waiting]);

  const openOrg = async (api: Api) => {
    const [answer, read, outside] = await Promise.all([
      getOrg(api),
      readHeld(api, null),
      api.get<OutsideDto>("/api/v1/config/outside"),
    ]);
    if (!answer.ok) {
      const { message, fix } = answer.error;
      return setState({ kind: "org-failed", refusal: fix ? { message, fix } : { message } });
    }
    setHeld(read);
    const landing = landingPath(read.hold.kind === "held", env.pathname);
    if (landing !== env.pathname) env.replaceUrl(landing);
    here.current = landing;
    setPath(landing);
    setState({
      kind: "ready",
      org: answer.data,
      orgMark: 0,
      api,
      edits: new EditsStore(api, waiter.current),
      outside: outside.ok ? outside.data : null,
    });
  };

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void signInFromLocation(env).then(signedIn);
  }, []); // once per page load

  useEffect(() => {
    const back = () => setPath(window.location.pathname);
    window.addEventListener("popstate", back);
    return () => {
      window.removeEventListener("popstate", back);
      socket.current?.close();
      waiter.current.clear();
    };
  }, []);

  switch (state.kind) {
    case "signing-in":
    case "loading-org":
      return (
        <p className="centered" role="status">
          {state.kind === "signing-in" ? "Signing in…" : "Loading…"}
        </p>
      );
    case "needs-pairing":
      return (
        <PairingForm
          refusal={state.refusal}
          onSubmit={(code) => void pairWithCode(env, code, pendingItem.current).then(signedIn)}
        />
      );
    case "first-run": {
      const { api, status } = state;
      const why = status.decision ?? null;
      if (why !== null) {
        return (
          <DecisionPage
            api={api}
            waiter={waiter.current}
            why={why}
            folder={status.folder ?? ""}
            onStatus={(next) => showStatus(api, next)}
          />
        );
      }
      if (status.step === null) return <FolderRefused words={status.refusal ?? "No company can be opened here."} />;
      return (
        <Wizard
          api={api}
          waiter={waiter.current}
          step={status.step}
          onStatus={(next) => showStatus(api, next)}
        />
      );
    }
    case "org-failed":
      return (
        <main className="panel-page">
          <div className="panel" role="alert">
            <h1 className="panel-title">The teams cannot be shown</h1>
            <p className="panel-text">
              {state.refusal.message}
              {state.refusal.fix !== undefined && <span className="refusal-fix"> {state.refusal.fix}</span>}
            </p>
          </div>
        </main>
      );
    case "ready": {
      // While files wait, the org can lack what they hold: it is read again
      // once they are written, or the last one was put right by hand.
      const show = (read: Held, written: boolean) => {
        setHeld(read);
        if (read.unread !== true) {
          setLost(null);
          // With no file left to update, the page that says it is gone.
          if (read.update === null) setTrouble(null);
        }
        const waited = held.update !== null || held.unread === true;
        // Story 5.36: what was written moves the config, and the revision that
        // `onRead` bumps reads the org; a second read here would repeat it.
        if (written) return;
        if (!(waited && read.update === null && read.unread !== true)) return;
        void readOrgOf(state.api, state.edits);
      };
      const refreshHold = async (then?: string) => {
        const read = await readHeld(state.api, held.update);
        show(read, false);
        if (then !== undefined) navigate(then);
        return read.unread !== true;
      };
      const onRead = (read: Held, words: string, written: boolean, failed: boolean) => {
        show(read, written);
        if (written) {
          state.edits.clearConflicts();
          state.edits.bump();
        }
        if (read.update !== null) return;
        if (read.hold.kind !== "clear") return setUpdateSaid(words);
        navigate("/");
        if (failed) state.edits.warn(words);
        else state.edits.tell(words);
        document.getElementById("main")?.focus();
      };
      return (
        <Ready
          org={state.org}
          orgMark={state.orgMark}
          readOrgOf={readOrgOf}
          api={state.api}
          edits={state.edits}
          initialOutside={state.outside}
          hold={held.hold}
          path={path}
          navigate={navigate}
          bus={bus.current}
          waiter={waiter.current}
          refreshHold={refreshHold}
          update={held.update}
          unread={held.unread === true}
          trouble={trouble}
          onTrouble={setTrouble}
          lost={lost}
          onLost={(read, what) => {
            setHeld(read);
            setLost(what);
          }}
          updateSaid={updateSaid}
          readAgain={() => readHeld(state.api, held.update)}
          onRead={onRead}
        />
      );
    }
  }
}
