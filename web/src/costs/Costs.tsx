// Story 5.6 (R11; mockups/key-models-doctor-history.html §1): Models & Costs ›
// Costs. What the seats, teams, weeks and runs cost, from the sums `agentic
// status` prints, against the caps the server checks. The view only reads; it
// works out no week and converts no amount. An amount that was not recorded in
// the company currency is a dash.
import { type ReactNode, useEffect, useRef, useState } from "react";
import { errorWords } from "../accounts/calls";
import type { Api } from "../api/client";
import type { BudgetLineDto } from "../api/generated/BudgetLineDto";
import type { BudgetsDto } from "../api/generated/BudgetsDto";
import type { CostsDto } from "../api/generated/CostsDto";
import type { SourceSpendDto } from "../api/generated/SourceSpendDto";
import type { SpendDto } from "../api/generated/SpendDto";
import type { SpendLineDto } from "../api/generated/SpendLineDto";
import { exactMoney } from "./meter";
import "../org/org.css";
import "./costs.css";

const USD = "USD";
const DASH = "—";
/** The key of the calls that recorded none. */
const NONE = "-";
/** How often the view reads by itself while it is open. */
const POLL_MS = 4000;

type Tab = "week" | "month" | "runs";
const TABS: Array<[Tab, string]> = [
  ["week", "This week"],
  ["month", "This month"],
  ["runs", "Runs"],
];

/** "₹", or the code itself where the currency has no sign of its own. */
function symbolOf(currency: string, locale?: string): string {
  try {
    const parts = new Intl.NumberFormat(locale, { style: "currency", currency, currencyDisplay: "narrowSymbol" }).formatToParts(0);
    return parts.find((p) => p.type === "currency")?.value ?? currency;
  } catch {
    return currency;
  }
}

function timeWords(millis: number | null): string {
  if (millis === null) return DASH;
  const seconds = Math.round(millis / 1000);
  const of = (big: number, bigUnit: string, small: number, smallUnit: string) =>
    small === 0 ? `${big}${bigUnit}` : `${big}${bigUnit} ${small}${smallUnit}`;
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return of(Math.floor(seconds / 60), "m", seconds % 60, "s");
  return of(Math.floor(seconds / 3600), "h", Math.floor((seconds % 3600) / 60), "m");
}

/** A calendar day as the server names it (`2026-12-28`), in the page's words. */
function dayWords(day: string, locale?: string): string {
  const at = new Date(`${day}T00:00:00Z`);
  if (Number.isNaN(at.getTime())) return "Not recorded";
  return new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeZone: "UTC" }).format(at);
}

interface Look {
  /** Amounts in USD instead of the company currency. */
  usd: boolean;
  currency: string;
  locale: string | undefined;
}

function amountWords(spend: SpendDto, { usd, currency, locale }: Look): string {
  if (usd) return exactMoney(spend.usdMicro, USD, locale);
  const parts = spend.company.map((c) => exactMoney(c.micro, c.currency, locale));
  if (spend.unknown) parts.push(DASH);
  return parts.length === 0 ? exactMoney(0, currency, locale) : parts.join(" + ");
}

const tokensWords = (tokens: number, locale?: string) => `${tokens.toLocaleString(locale)} tokens`;

/** A dash when every call was a paid service's, which has no tokens. */
const usedTokens = (spend: SpendDto, locale?: string) =>
  spend.calls > 0 && spend.calls === spend.serviceCalls
    ? DASH
    : tokensWords(spend.inputTokens + spend.outputTokens, locale);

/** "₹30 above what was reserved"; nothing when a service kept to it. */
function excessWords(line: SourceSpendDto, { usd, locale }: Look): string | null {
  if (line.excessMicroUsd === 0 && line.excess.length === 0) return null;
  const parts =
    usd || line.excess.length === 0
      ? [exactMoney(line.excessMicroUsd, USD, locale)]
      : line.excess.map((e) => exactMoney(e.micro, e.currency, locale));
  return `${parts.join(" + ")} above what was reserved`;
}

/** Story 12.25: what paid services cost, by the Source that used them. */
function SourcesTable({ caption, sources, look }: { caption: string; sources: SourceSpendDto[]; look: Look }) {
  return (
    <div className="costs-scroll">
      <table className="costs-table">
        <caption>{caption}</caption>
        <thead>
          <tr>
            {["Source", "Service", "Used", "Spent"].map((title) => (
              <th key={title} scope="col">
                {title}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {sources.map((line) => {
            const excess = excessWords(line, look);
            return (
              <tr key={`${line.source} ${line.service} ${line.unit}`}>
                <th scope="row">{line.source}</th>
                <td>{line.service}</td>
                <td>{`${line.units.toLocaleString(look.locale)} ${line.unit}`}</td>
                <td>
                  {amountWords(line.spend, look)}
                  {excess !== null && <span className="costs-here"> {excess}</span>}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

interface Row {
  key: string;
  name: string;
  spend: SpendDto;
  /** What stands between the name and the amount. */
  facts?: ReactNode;
  cap?: BudgetLineDto | undefined;
}

function CapCells({ cap, locale }: { cap: BudgetLineDto | undefined; locale: string | undefined }) {
  if (cap === undefined) {
    return (
      <>
        <td>{DASH}</td>
        <td>{DASH}</td>
      </>
    );
  }
  const used = cap.settledMicro + cap.reservedMicro;
  const percent = used >= cap.capMicro ? 100 : Math.floor((used * 100) / cap.capMicro);
  return (
    <>
      <td>{exactMoney(cap.capMicro, cap.currency, locale)}</td>
      <td>
        {cap.unchecked > 0 ? (
          DASH
        ) : (
          <span className="costs-used">
            <span className="costs-bar" aria-hidden="true">
              <span className="costs-bar-used" style={{ width: `${percent}%` }} />
            </span>
            <span>{percent}%</span>
          </span>
        )}
      </td>
    </>
  );
}

function CostsTable({
  caption,
  head,
  rows,
  look,
  caps = false,
}: {
  caption: string;
  /** The first columns, the row's name first. */
  head: string[];
  rows: Row[];
  look: Look;
  caps?: boolean;
}) {
  return (
    <div className="costs-scroll">
      <table className="costs-table">
        <caption>{caption}</caption>
        <thead>
          <tr>
            {[...head, "Spent", "Tokens", "Time", ...(caps ? ["Cap", "Used"] : [])].map((title) => (
              <th key={title} scope="col">
                {title}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row) => (
            <tr key={row.key}>
              <th scope="row">{row.name}</th>
              {row.facts}
              <td>{amountWords(row.spend, look)}</td>
              <td>{usedTokens(row.spend, look.locale)}</td>
              <td>
                {timeWords(row.spend.millis)}
                {row.spend.local && <span className="costs-here"> on this Mac</span>}
              </td>
              {caps && <CapCells cap={row.cap} locale={look.locale} />}
            </tr>
          ))}
        </tbody>
      </table>
      {rows.length === 0 && <p className="costs-note">Nothing was spent.</p>}
    </div>
  );
}

export interface CostsProps {
  api: Api;
  /** As the meter last read them; the view reads its own sums again with each. */
  budgets: BudgetsDto | null;
  /** Each seat's and team's name, by id. */
  names: { seats: ReadonlyMap<string, string>; teams: ReadonlyMap<string, string> };
  /** The meter was pressed: show this week, and take the focus. */
  focus?: boolean;
  onFocused?(): void;
  /** For tests; the browser's own when absent. */
  locale?: string;
}

export function Costs({ api, budgets, names, focus = false, onFocused, locale }: CostsProps) {
  /** The sums, with the budgets that were read before them. */
  const [read, setRead] = useState<{ costs: CostsDto; budgets: BudgetsDto | null } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>("week");
  const [usd, setUsd] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const reads = useRef({ asked: 0, shown: 0 });

  useEffect(() => {
    const counts = reads.current;
    const ask = () => {
      counts.asked += 1;
      const mine = counts.asked;
      void api.get<CostsDto>("/api/v1/costs").then((answer) => {
        if (mine < counts.shown) return;
        counts.shown = mine;
        setError(answer.ok ? null : errorWords(answer.error));
        setRead(answer.ok ? { costs: answer.data, budgets } : null);
      });
    };
    ask();
    // A free call and a run's end move no budget; and a failed read comes back.
    const timer = setInterval(ask, POLL_MS);
    return () => clearInterval(timer);
  }, [api, budgets]);

  useEffect(() => {
    if (!focus) return;
    setTab("week");
    heading.current?.focus();
    onFocused?.();
  }, [focus, onFocused]);

  const ask = budgets?.companyAsk ?? null;
  const costs = read?.costs ?? null;
  const currency = costs?.currency ?? USD;
  const look: Look = { usd: usd && currency !== USD, currency, locale };

  return (
    <section className="costs" aria-labelledby="costs-heading">
      <div className="costs-head">
        <h2 id="costs-heading" ref={heading} className="accounts-heading" tabIndex={-1}>
          Costs
        </h2>
        {costs !== null && (
          <>
            <div className="segmented" role="group" aria-label="Period">
              {TABS.map(([key, label]) => (
                <button key={key} type="button" className="segment" aria-pressed={tab === key} onClick={() => setTab(key)}>
                  {label}
                </button>
              ))}
            </div>
            {currency !== USD && (
              <div className="segmented" role="group" aria-label="Currency">
                {[false, true].map((inUsd) => {
                  const code = inUsd ? USD : currency;
                  const symbol = symbolOf(code, locale);
                  return (
                    <button
                      key={code}
                      type="button"
                      className="segment"
                      aria-pressed={usd === inUsd}
                      onClick={() => setUsd(inUsd)}
                    >
                      {symbol === code ? code : `${symbol} ${code}`}
                    </button>
                  );
                })}
              </div>
            )}
          </>
        )}
      </div>
      {ask !== null && (
        <section className="costs-ask" aria-label="Stopped at budget">
          <h3 className="costs-ask-title">{ask.title}</h3>
          <p>{ask.body}</p>
          <p>
            Stop <code>agentic serve</code> first, then answer it in the terminal: <code>agentic gate {ask.id}</code>
          </p>
        </section>
      )}
      {error !== null && (
        <p className="widening-refusal" role="alert">
          {error}
        </p>
      )}
      {read === null && error === null && <p className="hold-note">Reading what was spent…</p>}
      {read !== null && <Period costs={read.costs} budgets={read.budgets} tab={tab} names={names} look={look} />}
    </section>
  );
}

function Period({
  costs,
  budgets,
  tab,
  names,
  look,
}: {
  costs: CostsDto;
  budgets: BudgetsDto | null;
  tab: Tab;
  names: CostsProps["names"];
  look: Look;
}) {
  const { locale } = look;
  if (tab === "runs") {
    // The server lists the newest runs only (DR-495) and says how many there are.
    const runs = costs.runs;
    const started = new Intl.DateTimeFormat(locale, { dateStyle: "medium", timeStyle: "short" });
    return (
      <>
        <CostsTable
          caption="By run"
          head={["Workflow", "Started", "Status"]}
          rows={runs.map((run) => ({
            key: run.id,
            name: run.workflow,
            spend: run.spend,
            facts: (
              <>
                <td>{started.format(new Date(run.createdAt))}</td>
                <td>{run.status.replaceAll("_", " ")}</td>
              </>
            ),
          }))}
          look={look}
        />
        {costs.runsTotal > runs.length && (
          <p className="costs-note">{`The newest ${runs.length.toLocaleString(locale)} of ${costs.runsTotal.toLocaleString(locale)} runs.`}</p>
        )}
      </>
    );
  }

  const week = tab === "week";
  const period = week ? costs.thisWeek : costs.thisMonth;
  const when = week ? "this week" : "this month";
  const caps = (budgets?.caps ?? []).filter((c) => c.period === (week ? costs.week : costs.month));
  const companyCap = caps.find((c) => c.scope === "company_week");
  const capOf = (seat: string) => caps.find((c) => c.scope === (week ? "seat_week" : "seat_month") && c.key === seat);
  const workflowCaps = caps.filter((c) => c.scope === (week ? "workflow_week" : "workflow_month"));
  const nameOf = (map: ReadonlyMap<string, string>, key: string) => (key === NONE ? "Not recorded" : (map.get(key) ?? key));
  const rowsOf = (lines: SpendLineDto[], map: ReadonlyMap<string, string>): Row[] =>
    lines.map((line) => ({ key: line.key, name: nameOf(map, line.key), spend: line.spend }));

  // The company's week also counts what no run made; the month is the runs' alone.
  const company = week && budgets?.week === costs.week ? budgets.companyWeek : null;
  const inCompany = (micro: number) => exactMoney(micro, company?.currency ?? look.currency, locale);
  const runsMicro = period.total.unknown
    ? null
    : (period.total.company.find((c) => c.currency === look.currency)?.micro ?? 0);
  const spent =
    company === null || (company.unchecked > 0 && !look.usd)
      ? amountWords(period.total, look)
      : look.usd
        ? exactMoney(company.settledMicroUsd, USD, locale)
        : inCompany(company.settledMicro);
  const extra =
    company === null || company.unchecked > 0 || runsMicro === null
      ? 0
      : look.usd
        ? company.settledMicroUsd - period.total.usdMicro
        : company.settledMicro - runsMicro;
  const reserved = company === null ? 0 : look.usd ? company.reservedMicroUsd : company.reservedMicro;
  const inLook = (micro: number) => (look.usd ? exactMoney(micro, USD, locale) : inCompany(micro));
  const here = period.seats.filter((line) => line.spend.local).map((line) => line.spend);
  const hereTokens = here.reduce((sum, s) => sum + s.inputTokens + s.outputTokens, 0);

  return (
    <>
      <div className="costs-cards">
        <div className="costs-card" data-testid="costs-spent">
          <span className="costs-card-label">{week ? "Spent this week" : "Spent by runs this month"}</span>
          <span className="costs-card-figure">{spent}</span>
          {companyCap !== undefined && (
            <span className="costs-card-note">
              of {exactMoney(companyCap.capMicro, companyCap.currency, locale)} company budget
            </span>
          )}
        </div>
        {here.length > 0 && (
          <div className="costs-card">
            <span className="costs-card-label">Local</span>
            <span className="costs-card-figure">{tokensWords(hereTokens, locale)}</span>
            <span className="costs-card-note">by the seats that ran only on this Mac</span>
          </div>
        )}
      </div>
      <CostsTable
        caption={`By seat, ${when}`}
        head={["Seat"]}
        rows={rowsOf(period.seats, names.seats).map((row) => ({ ...row, cap: capOf(row.key) }))}
        look={look}
        caps
      />
      {extra > 0 && <p className="costs-note">{inLook(extra)} more went on checking models and on the Assistant.</p>}
      {reserved > 0 && <p className="costs-note">{inLook(reserved)} more is held for calls that are not finished.</p>}
      <CostsTable caption={`By team, ${when}`} head={["Team"]} rows={rowsOf(period.teams, names.teams)} look={look} />
      {period.sources.length > 0 && <SourcesTable caption={`By Source, ${when}`} sources={period.sources} look={look} />}
      {workflowCaps.length > 0 && (
        <div className="costs-scroll">
          <table className="costs-table">
            <caption>{`Workflow caps, ${when}`}</caption>
            <thead>
              <tr>
                {["Workflow", "Cap", "Used"].map((title) => (
                  <th key={title} scope="col">
                    {title}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {workflowCaps.map((cap) => (
                <tr key={cap.key}>
                  <th scope="row">{cap.key}</th>
                  <CapCells cap={cap} locale={locale} />
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {!week && (
        <CostsTable
          caption="By week"
          head={["Week from"]}
          rows={costs.weeks.map((line) => ({ key: line.key, name: dayWords(line.key, locale), spend: line.spend }))}
          look={look}
        />
      )}
      <p className="costs-note">A cap stops the call before it is made.</p>
    </>
  );
}
