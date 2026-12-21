// Story 5.1, review round 2 (owner check, 2026-12-21): the shell says plainly
// when the project is held (not confirmed on this Mac), so the app does not
// look broken while nothing runs. It only says so: the confirmation (what the
// project would be allowed to do, and the two-step confirm) is story 5.20's
// page, which extends this slot. The widening sentences are model-influenced
// text (`UntrustedTextDto`), so they are not shown here; 5.20 shows them as
// untrusted data. Plain text: no action, no link.
import type { Answer } from "../api/client";
import type { ConfigHoldDto } from "../api/generated/ConfigHoldDto";

export type HoldView =
  | { kind: "clear" }
  | { kind: "held"; firstLoad: boolean }
  | { kind: "unknown"; message: string; fix?: string };

/** What the shell shows for `GET /api/v1/config/hold`'s answer. */
export function holdViewOf(answer: Answer<ConfigHoldDto>): HoldView {
  if (!answer.ok) {
    const { message, fix } = answer.error;
    return fix ? { kind: "unknown", message, fix } : { kind: "unknown", message };
  }
  return answer.data.held ? { kind: "held", firstLoad: answer.data.firstLoad } : { kind: "clear" };
}

export function HoldBanner({ hold }: { hold: HoldView }) {
  if (hold.kind === "clear") return null;
  if (hold.kind === "unknown") {
    return (
      <section className="hold-box" aria-label="Project hold">
        <p className="hold-text">
          <strong>Could not tell whether this project is held.</strong> {hold.message}
          {hold.fix !== undefined && <> {hold.fix}</>}
        </p>
      </section>
    );
  }
  return (
    <section className="hold-box" aria-label="Project hold">
      <p className="hold-text">
        <strong>This project is held.</strong>{" "}
        {hold.firstLoad
          ? "It was opened from its files for the first time on this Mac."
          : "Its files changed outside the app and give more access than you last approved on this Mac."}{" "}
        Nothing runs until it is confirmed. The page to review and confirm it is not built yet.
      </p>
    </section>
  );
}
