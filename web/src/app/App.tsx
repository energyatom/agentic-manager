// Story 5.1: sign in, read the org, show the shell. The sign-in runs once per
// page load (a launch code is single use).
import { useEffect, useRef, useState } from "react";
import { createApi, getOrg } from "../api/client";
import type { OrgDto } from "../api/generated/OrgDto";
import { pairWithCode, type SignInEnv, type SignInResult, signInFromLocation } from "../api/session";
import { PairingForm, type Refusal } from "./PairingForm";
import { routeFor } from "./routes";
import { Shell } from "./Shell";

type State =
  | { kind: "signing-in" }
  | { kind: "needs-pairing"; refusal: Refusal | null }
  | { kind: "loading-org" }
  | { kind: "org-failed"; refusal: Refusal }
  | { kind: "ready"; org: OrgDto };

export function App({ env }: { env: SignInEnv }) {
  const [state, setState] = useState<State>({ kind: "signing-in" });
  const started = useRef(false);
  // The Inbox item `agentic open --item` named; the Inbox story shows it.
  const pendingItem = useRef<string | null>(null);

  const signedIn = async (result: SignInResult) => {
    pendingItem.current = result.pendingItem;
    if (result.kind === "needs-pairing") return setState({ kind: "needs-pairing", refusal: null });
    if (result.kind === "failed") {
      const refusal: Refusal = result.fix ? { message: result.message, fix: result.fix } : { message: result.message };
      return setState({ kind: "needs-pairing", refusal });
    }
    setState({ kind: "loading-org" });
    const answer = await getOrg(createApi(env.fetch, result.csrf));
    if (answer.ok) return setState({ kind: "ready", org: answer.data });
    const { message, fix } = answer.error;
    setState({ kind: "org-failed", refusal: fix ? { message, fix } : { message } });
  };

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void signInFromLocation(env).then(signedIn);
  }, []); // once per page load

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
      const route = routeFor(env.pathname);
      return (
        <Shell org={state.org} route={route}>
          {route.render({ org: state.org })}
        </Shell>
      );
    }
  }
}
