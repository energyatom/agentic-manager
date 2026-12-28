// Story 5.6 (R11; EXPERIENCE "Cost meter"; mockups/key-org.html §3-4): what
// the toolbar's meter says for the budgets the server gave, which changes it
// announces and how often it reads. Spend is settled plus reserved, never
// projected; an amount that is not known is said to be so, never shown as zero.
import type { BudgetsDto } from "../api/generated/BudgetsDto";

/** One unit of a currency, in micro-units. */
const UNIT = 1_000_000;
/** From this percent of the cap on the meter is amber. */
const AMBER_FROM = 80;
/** The least time between two figures. */
const TICK_MS = 1000;

/** `micro` in `currency` with `fractionMax` decimals at most: none when whole, else two at least. */
function money(micro: number, currency: string, fractionMax: number, locale?: string): string {
  const amount = micro / UNIT;
  try {
    return new Intl.NumberFormat(locale, {
      style: "currency",
      currency,
      currencyDisplay: "narrowSymbol",
      minimumFractionDigits: micro % UNIT === 0 ? 0 : 2,
      maximumFractionDigits: fractionMax,
    }).format(amount);
  } catch {
    return `${amount} ${currency}`;
  }
}

/** An amount with everything it holds, for the Costs view. */
export const exactMoney = (micro: number, currency: string, locale?: string) => money(micro, currency, 6, locale);

export interface Meter {
  kind: "unknown" | "rest" | "amber" | "stopped";
  running: boolean;
  /** Settled plus reserved; null when part of it is not known in the company currency. */
  spentMicro: number | null;
  /** The company's weekly cap; null when it has none. */
  capMicro: number | null;
  currency: string;
  /** Of the cap, rounded down; 0 with no cap. */
  percent: number;
}

const UNKNOWN: Meter = { kind: "unknown", running: false, spentMicro: null, capMicro: null, currency: "", percent: 0 };

/** The meter for `budgets` (null: they could not be read). */
export function meterOf(budgets: BudgetsDto | null, running: boolean): Meter {
  if (budgets === null) return UNKNOWN;
  const { currency, settledMicro, reservedMicro, unchecked } = budgets.companyWeek;
  const cap = budgets.caps.find((c) => c.scope === "company_week" && c.period === budgets.week);
  const capMicro = cap?.capMicro ?? null;
  const spentMicro = unchecked > 0 ? null : settledMicro + reservedMicro;
  const reached = spentMicro !== null && capMicro !== null && spentMicro >= capMicro;
  const percent =
    spentMicro === null || capMicro === null ? 0 : reached ? 100 : Math.floor((spentMicro * 100) / capMicro);
  const known = { running, spentMicro, capMicro, currency, percent };
  if (budgets.companyAsk !== null || reached) return { kind: "stopped", ...known, percent: 100 };
  if (spentMicro === null) return { ...UNKNOWN, running };
  return { kind: percent >= AMBER_FROM ? "amber" : "rest", ...known };
}

/** "₹486 of ₹600", or null when either is not known. */
function ofCap(meter: Meter, locale?: string): string | null {
  if (meter.spentMicro === null || meter.capMicro === null) return null;
  return `${money(meter.spentMicro, meter.currency, 2, locale)} of ${money(meter.capMicro, meter.currency, 2, locale)}`;
}

/** The meter's words: `strong` first, then `rest`. */
export function meterWords(meter: Meter, locale?: string): { strong: string; rest: string } {
  const of = ofCap(meter, locale);
  if (meter.kind === "stopped") return { strong: "Stopped at budget", rest: of === null ? "" : ` · ${of}` };
  if (meter.kind === "unknown" || meter.spentMicro === null) return { strong: "Spend not known", rest: "" };
  const strong = money(meter.spentMicro, meter.currency, 2, locale);
  if (of === null) return { strong, rest: meter.running ? " this week · running" : " this week" };
  const tail = meter.kind === "amber" ? ` · ${meter.percent}%` : meter.running ? " · running" : " this week";
  return { strong, rest: `${of.slice(strong.length)}${tail}` };
}

/**
 * What a screen reader hears as the meter changes: a change to stopped, and
 * 80% once for a week's cap (again for a higher one, as the server's alert),
 * nothing else, and never what the page opened with. A failed read is passed
 * over.
 */
export class Announcer {
  #before: Meter = UNKNOWN;
  #week = "";
  /** The highest cap of `#week` whose 80% was passed. */
  #passed = -1;

  hear(after: Meter, week: string, locale?: string): string | null {
    if (after.kind === "unknown") return null;
    const before = this.#before;
    this.#before = after;
    if (week !== this.#week) {
      this.#week = week;
      this.#passed = -1;
    }
    const cap = after.capMicro ?? -1;
    // The spend itself: an ask can stop the company below 80%.
    const used = after.spentMicro !== null && after.spentMicro * 100 >= cap * AMBER_FROM;
    const news = used && cap > this.#passed;
    if (news) this.#passed = cap;
    if (before.kind === "unknown") return null;
    const of = ofCap(after, locale);
    if (after.kind === "stopped" && before.kind !== "stopped") {
      return of === null ? "Stopped at budget." : `Stopped at budget: ${of} this week.`;
    }
    return after.kind === "amber" && news ? `80% of this week's budget is used: ${of}.` : null;
  }
}

/**
 * Reads when asked to, and again and again while something runs (`read`
 * answers whether it does), with at least a second between the end of one
 * read and the next, so nothing it shows changes more than once a second.
 */
export class Ticker {
  #read: () => Promise<boolean>;
  #timer: ReturnType<typeof setTimeout> | null = null;
  #busy = false;
  #wanted = false;
  #stopped = false;

  constructor(read: () => Promise<boolean>) {
    this.#read = read;
  }

  ask(): void {
    this.#wanted = true;
    void this.#next();
  }

  stop(): void {
    this.#stopped = true;
    if (this.#timer !== null) clearTimeout(this.#timer);
  }

  async #next(): Promise<void> {
    if (this.#busy || this.#stopped || !this.#wanted) return;
    this.#busy = true;
    this.#wanted = false;
    let running = false;
    try {
      running = await this.#read();
    } catch {
      // What `read` could not read it shows itself; the next ask reads again.
    }
    if (running) this.#wanted = true;
    if (this.#stopped) return;
    this.#timer = setTimeout(() => {
      this.#busy = false;
      void this.#next();
    }, TICK_MS);
  }
}
