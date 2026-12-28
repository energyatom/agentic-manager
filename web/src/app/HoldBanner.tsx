// Story 5.1, review round 2 (owner check, 2026-12-21): the shell says plainly
// when the project is held (not confirmed on this Mac), so the app does not
// look broken while nothing runs. Story 5.20 extends it: on every route but
// the held-project page the banner names how many changes wait and links to
// that page, where they are reviewed and confirmed. The widening sentences
// are model-influenced text (`UntrustedTextDto`), so the banner shows only
// their count; the page shows them as text. The banner confirms nothing.
import type { Answer } from "../api/client";
import type { ConfigHoldDto } from "../api/generated/ConfigHoldDto";
import { HOLD_PATH, reviewLabel } from "../confirm/confirm";

export type HoldView =
  | { kind: "clear" }
  | { kind: "held"; hold: ConfigHoldDto }
  | { kind: "unknown"; message: string; fix?: string };

/** What the shell shows for `GET /api/v1/config/hold`'s answer. */
export function holdViewOf(answer: Answer<ConfigHoldDto>): HoldView {
  if (!answer.ok) {
    const { message, fix } = answer.error;
    return fix ? { kind: "unknown", message, fix } : { kind: "unknown", message };
  }
  return answer.data.held ? { kind: "held", hold: answer.data } : { kind: "clear" };
}

/** `updateWaits` (story 5.33): config files from an earlier version wait on the held page. */
export function HoldBanner({
  hold,
  updateWaits,
  navigate,
}: {
  hold: HoldView;
  updateWaits: boolean;
  navigate(path: string): void;
}) {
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
  const count = hold.hold.widenings.length;
  return (
    <section className="hold-box" aria-label="Project hold">
      <p className="hold-text">
        <strong>This project is held.</strong>{" "}
        {updateWaits ? (
          "Its files are from an earlier version of the app. Nothing runs until they are updated."
        ) : (
          <>
            {hold.hold.firstLoad
              ? "It was opened from its files for the first time on this Mac."
              : hold.hold.changedFiles.length > 0
                ? "Its files changed outside the app since you last approved them on this Mac."
                : count > 0
                  ? "What it may do now goes beyond what you last approved on this Mac."
                  : ""}{" "}
            {count === 0 ? "Nothing runs until this is settled." : "Nothing runs until it is confirmed."}
          </>
        )}{" "}
        <a
          className="hold-banner-link"
          href={HOLD_PATH}
          onClick={(event) => {
            event.preventDefault();
            navigate(HOLD_PATH);
          }}
        >
          {updateWaits ? "See the update…" : count === 0 ? "See why…" : reviewLabel(count)}
        </a>
      </p>
    </section>
  );
}
