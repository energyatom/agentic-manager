// Epic org-seats-ui story 7 (R12; EXPERIENCE "Estimate line"): what a run may
// cost, in words, and how its actual compares. The server works out the range;
// here it is only rounded, outwards, so the words never promise less than it.
import type { CapWarningDto } from "../api/generated/CapWarningDto";
import type { EstimateDto } from "../api/generated/EstimateDto";

/** One unit of a currency, and its hundredth, in micro-units. */
const UNIT = 1_000_000;
const CENT = UNIT / 100;
/** From this many units up a range is shown in whole units. */
const WHOLE_FROM = 10;

function format(micro: number, currency: string, locale?: string): Intl.NumberFormatPart[] {
  const amount = micro / UNIT;
  const fraction = micro % UNIT === 0 ? 0 : 2;
  const digits = { minimumFractionDigits: fraction, maximumFractionDigits: fraction };
  try {
    const style = { style: "currency", currency, currencyDisplay: "narrowSymbol" } as const;
    return new Intl.NumberFormat(locale, { ...style, ...digits }).formatToParts(amount);
  } catch {
    // Not a code this browser knows.
    return [
      ...new Intl.NumberFormat(locale, digits).formatToParts(amount),
      { type: "literal", value: " " },
      { type: "currency", value: currency },
    ];
  }
}

const joined = (parts: Intl.NumberFormatPart[]) => parts.map((p) => p.value).join("");
const bare = (parts: Intl.NumberFormatPart[]) => joined(parts.filter((p) => p.type !== "currency")).trim();

/** One amount: none is ever shown as nothing. */
function amountWords(micro: number, currency: string, locale?: string): string {
  if (micro > 0 && micro < CENT) return `less than ${joined(format(CENT, currency, locale))}`;
  return joined(format(micro, currency, locale));
}

/** The range as it is shown: its low rounded down, its high rounded up. */
function shown({ lowMicro, highMicro }: EstimateDto): { low: number; high: number } {
  const step = highMicro >= WHOLE_FROM * UNIT ? UNIT : CENT;
  return { low: Math.floor(lowMicro / step) * step, high: Math.ceil(highMicro / step) * step };
}

/** "₹80–120", the sign said once. */
export function rangeWords(estimate: EstimateDto, locale?: string): string {
  const { low, high } = shown(estimate);
  const [from, to] = [format(low, estimate.currency, locale), format(high, estimate.currency, locale)];
  if (low === high) return joined(to);
  const signFirst = to.findIndex((p) => p.type === "currency") < to.findIndex((p) => p.type === "integer");
  return signFirst ? `${joined(from)}–${bare(to)}` : `${bare(from)}–${joined(to)}`;
}

export function estimateWords(estimate: EstimateDto, locale?: string): { range: string; basis: string } {
  const runs = estimate.basedOnRuns;
  const nothing = estimate.highMicro === 0;
  const from = nothing ? "no model spend" : runs === 0 ? "rough, no history" : `based on your last ${runs} runs`;
  // Story 12.25: a paid tool the run may use is not in the range.
  const only = !estimate.modelCallsOnly ? "" : nothing ? "; paid tools are not counted" : "; model calls only";
  return { range: `About ${rangeWords(estimate, locale)}`, basis: from + only };
}

const PERIODS: Record<string, string> = { week: "weekly", month: "monthly" };

/** The cap a run may stop at; what is left of it, when it is not one run's own. */
export function capWords(
  warning: CapWarningDto,
  currency: string,
  seats: ReadonlyMap<string, string>,
  locale?: string,
): string {
  const { scope, key, capMicro, leftMicro } = warning;
  const cap = amountWords(capMicro, currency, locale);
  if (scope === "run") return `May stop at the ${cap} run cap.`;
  const [owner = "", period = ""] = scope.split("_");
  const whose =
    owner === "seat" ? `${seats.get(key) ?? key}'s` : owner === "workflow" ? "this workflow's" : "the company's";
  if (period === "run") return `May stop at ${whose} ${cap} run cap.`;
  // Rounded down: never more than is left.
  const left = amountWords(leftMicro < CENT ? leftMicro : Math.floor(leftMicro / CENT) * CENT, currency, locale);
  return `May stop at ${whose} ${cap} ${PERIODS[period] ?? period} cap (${left} left).`;
}

export const actualWords = (micro: number, currency: string, locale?: string) =>
  `Actual ${amountWords(micro, currency, locale)}`;

/** The actual against the range as it was shown, with no tolerance. */
export function verdictWords(estimate: EstimateDto, actualMicro: number, locale?: string): string {
  const { low, high } = shown(estimate);
  if (actualMicro >= low && actualMicro <= high) return "Inside the range.";
  const above = actualMicro > high;
  const off = amountWords(above ? actualMicro - high : low - actualMicro, estimate.currency, locale);
  return `${off.charAt(0).toUpperCase()}${off.slice(1)} ${above ? "above" : "below"} the range.`;
}
