// Epic org-seats-ui story 7 (R12; EXPERIENCE "Estimate line"): the line under
// a Run button: a range with its basis and, when its top passes one, the cap
// the run may stop at. It informs; it blocks nothing.
import type { CapWarningDto } from "../api/generated/CapWarningDto";
import type { EstimateDto } from "../api/generated/EstimateDto";
import { capWords, estimateWords } from "./estimate";
import "./estimate.css";

export interface EstimateLineProps {
  /** For the Run button's `aria-describedby`. */
  id: string;
  estimate: EstimateDto | null;
  warning: CapWarningDto | null;
  /** Each seat's name, by id. */
  seats: ReadonlyMap<string, string>;
  /** For tests; the browser's own when absent. */
  locale?: string | undefined;
}

export function EstimateLine({ id, estimate, warning, seats, locale }: EstimateLineProps) {
  if (estimate === null) {
    return (
      <p id={id} className="estimate-line" data-testid="estimate-line">
        No estimate for this run.
      </p>
    );
  }
  const { range, basis } = estimateWords(estimate, locale);
  return (
    <p id={id} className="estimate-line" data-testid="estimate-line">
      <span className="estimate-range">{range}</span>
      {` · ${basis}`}
      {warning !== null && (
        <>
          {" "}
          <span className="estimate-cap">{capWords(warning, estimate.currency, seats, locale)}</span>
        </>
      )}
    </p>
  );
}
