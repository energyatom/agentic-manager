// Story 5.1: sign in, read the org, show the shell. The sign-in runs once per
// page load (a launch code is single use). The hold is read with the org,
// and the shell says so when the project is held (5.1 review round 2).
//
// Story 5.20 (AD-16): while the project is held the shell opens the
// held-project page first and the other routes show the banner, which links
// to it; the session's events WebSocket brings its confirm tokens, held in a
// `TokenWaiter` in memory only. Moving between routes stays inside the page
// (a page load would drop the in-memory sign-in).
import { useEffect, useRef, useState } from "react";
import { type Api, createApi, getHold, getOrg } from "../api/client";
import { connectEvents, EventBus, type EventSocket } from "../api/events";
import type { OrgDto } from "../api/generated/OrgDto";
import { pairWithCode, type SignInEnv, type SignInResult, signInFromLocation } from "../api/session";
import { landingPath, TokenWaiter } from "../confirm/confirm";
import { type HoldView, holdViewOf } from "./HoldBanner";
import { PairingForm, type Refusal } from "./PairingForm";
import { routeFor } from "./routes";
import { Shell } from "./Shell";

type State =
  | { kind: "signing-in" }
  | { kind: "needs-pairing"; refusal: Refusal | null }
  | { kind: "loading-org" }
  | { kind: "org-failed"; refusal: Refusal }
  | { kind: "ready"; org: OrgDto; api: Api };

export function App({ env }: { env: SignInEnv }) {
  const [state, setState] = useState<State>({ kind: "signing-in" });
  const [hold, setHold] = useState<HoldView>({ kind: "clear" });
  const [path, setPath] = useState(env.pathname);
  const started = useRef(false);
  const waiter = useRef(new TokenWaiter());
  const bus = useRef(new EventBus());
  const socket = useRef<EventSocket | null>(null);
  // The Inbox item `agentic open --item` named; the Inbox story shows it.
  const pendingItem = useRef<string | null>(null);

  const here = useRef(env.pathname);
  here.current = path;
  const navigate = (to: string) => {
    if (to === here.current) return;
    here.current = to;
    env.pushUrl?.(to);
    setPath(to);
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
    const [answer, read] = await Promise.all([getOrg(api), getHold(api)]);
    if (!answer.ok) {
      const { message, fix } = answer.error;
      return setState({ kind: "org-failed", refusal: fix ? { message, fix } : { message } });
    }
    const view = holdViewOf(read);
    setHold(view);
    const landing = landingPath(view.kind === "held", env.pathname);
    if (landing !== env.pathname) env.replaceUrl(landing);
    here.current = landing;
    setPath(landing);
    setState({ kind: "ready", org: answer.data, api });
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
      const route = routeFor(path);
      const refreshHold = (then?: string) => {
        void getHold(state.api).then((read) => {
          setHold(holdViewOf(read));
          if (then !== undefined) navigate(then);
        });
      };
      const current = hold.kind === "held" ? hold.hold : null;
      return (
        <Shell org={state.org} hold={hold} route={route} navigate={navigate}>
          {route.render({ org: state.org, bus: bus.current, hold: current, api: state.api, waiter: waiter.current, navigate, refreshHold })}
        </Shell>
      );
    }
  }
}
