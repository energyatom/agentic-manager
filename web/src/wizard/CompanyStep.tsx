// Story 5.16: step 1 of the first-run wizard. The timezone and the currency
// start as this Mac's own settings; what the Mac does not say is left for the
// owner to choose, never guessed. Continue writes company.yaml; a refusal
// keeps what was typed.
import { type FormEvent, useId, useState } from "react";
import type { Api } from "../api/client";
import type { CreateCompanyBody } from "../api/generated/CreateCompanyBody";
import type { ProjectStatusDto } from "../api/generated/ProjectStatusDto";
import type { WizardDto } from "../api/generated/WizardDto";
import { wizardWords } from "./words";

export const COMPANY_PATH = "/api/v1/wizard/company";

/** The timezones the browser knows, with this Mac's own among them. */
function knownZones(mine: string | null): string[] {
  const all = new Set(Intl.supportedValuesOf("timeZone"));
  if (mine !== null) all.add(mine);
  return [...all].sort();
}

/** Where the timezone and the currency shown come from. */
function source({ timezone, currency }: WizardDto): string {
  if (timezone === null && currency === null) return "This Mac does not say which you use. Choose them here.";
  if (timezone === null) {
    return "The currency is from this Mac's settings. This Mac does not give a timezone: choose it here.";
  }
  if (currency === null) {
    return "The timezone is from this Mac's settings. This Mac does not give a currency: choose it here.";
  }
  return "From this Mac's settings. Change them if you need to.";
}

function currencyName(code: string): string {
  const name = new Intl.DisplayNames(undefined, { type: "currency" }).of(code);
  return name === undefined || name === code ? code : `${code} · ${name}`;
}

export interface CompanyStepProps {
  api: Api;
  facts: WizardDto;
  onStatus(status: ProjectStatusDto): void;
}

export function CompanyStep({ api, facts, onStatus }: CompanyStepProps) {
  const id = useId();
  const [name, setName] = useState("");
  const [timezone, setTimezone] = useState(facts.timezone ?? "");
  const [currency, setCurrency] = useState(facts.currency ?? "");
  const [zones] = useState(() => knownZones(facts.timezone));
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const create = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setError(null);
    const body: CreateCompanyBody = { name, timezone, currency };
    const answer = await api.post<ProjectStatusDto>(COMPANY_PATH, body);
    setBusy(false);
    if (answer.ok) onStatus(answer.data);
    else setError(wizardWords(answer.error));
  };

  return (
    <form className="wizard-step" onSubmit={(event) => void create(event)}>
      <h1 className="wizard-title">Name your company</h1>
      <p className="panel-text">This is the top of your org chart. You can rename it any time.</p>
      <div className="wizard-field">
        <label htmlFor={`${id}-name`}>Company name</label>
        <input
          id={`${id}-name`}
          className="field"
          value={name}
          required
          autoFocus
          autoComplete="off"
          onChange={(event) => setName(event.target.value)}
        />
      </div>
      <div className="wizard-pair">
        <div className="wizard-field">
          <label htmlFor={`${id}-zone`}>Timezone</label>
          <input
            id={`${id}-zone`}
            className="field"
            value={timezone}
            required
            list={`${id}-zones`}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => setTimezone(event.target.value)}
          />
          <datalist id={`${id}-zones`}>
            {zones.map((zone) => (
              <option key={zone} value={zone} />
            ))}
          </datalist>
        </div>
        <div className="wizard-field">
          <label htmlFor={`${id}-currency`}>Currency</label>
          <select
            id={`${id}-currency`}
            className="field"
            value={currency}
            required
            onChange={(event) => setCurrency(event.target.value)}
          >
            <option value="" disabled>
              Choose a currency
            </option>
            {facts.currencies.map((code) => (
              <option key={code} value={code}>
                {currencyName(code)}
              </option>
            ))}
          </select>
        </div>
      </div>
      <p className="wizard-note">{source(facts)}</p>
      <p className="wizard-note">
        Saved to <code className="wizard-path">{facts.companyFile}</code>. Plain files you can read and version.
      </p>
      {error !== null && (
        <p className="refusal" role="alert">
          {error}
        </p>
      )}
      <div className="wizard-foot">
        <span />
        <button type="submit" className="button-primary" disabled={busy}>
          Continue
        </button>
      </div>
    </form>
  );
}
