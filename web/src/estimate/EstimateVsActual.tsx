// Epic org-seats-ui story 7 (mockups/key-workflow-run.html §3): a finished
// run's estimate beside what it cost, with the verdict. A run that did not
// succeed gets none: it did only part of what was estimated.
import type { LastRunDto } from "../api/generated/LastRunDto";
import { actualWords, rangeWords, verdictWords } from "./estimate";
import "./estimate.css";

const ENDED: Record<string, string> = { failed: "Failed", cancelled: "Cancelled" };

export function EstimateVsActual({ run, locale }: { run: LastRunDto; locale?: string | undefined }) {
  const { estimate, actualMicro, currency } = run;
  const known = actualMicro !== null && currency !== null;
  const parts: string[] = [];
  if (run.status !== "succeeded") parts.push(ENDED[run.status] ?? run.status);
  if (estimate !== null) parts.push(`Estimate ${rangeWords(estimate, locale)}`);
  parts.push(known ? actualWords(actualMicro, currency, locale) : "Actual not known");
  const verdict =
    run.status === "succeeded" && known && estimate !== null && estimate.currency === currency
      ? verdictWords(estimate, actualMicro, locale)
      : null;
  return (
    <>
      <p className="estimate-actual">{parts.join(" · ")}</p>
      {verdict !== null && <p className="estimate-verdict">{verdict}</p>}
    </>
  );
}
