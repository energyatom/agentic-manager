// Story 5.4 (EXPERIENCE "Account › Model picker"; key-seat-sheet.html §3): the
// one floating, grouped menu the Model and Fallback slots share. The filter
// keeps the focus and names the active option (the ARIA combobox pattern);
// every row can be chosen, and what a model may lack is said in words on it.
import { useEffect, useId, useRef, useState } from "react";
import type { ModelChipDto } from "../api/generated/ModelChipDto";
import type { ModelGroupDto } from "../api/generated/ModelGroupDto";
import type { ModelRefDto } from "../api/generated/ModelRefDto";
import type { ModelRowDto } from "../api/generated/ModelRowDto";

const MARKS: Record<string, string> = { known: "○", tested: "✓" };

/** A model's chips: ○ known, ✓ tested, each mark naming its source. */
export function Chips({ chips, files }: { chips: ModelChipDto[]; files: string | null }) {
  return (
    <span className="model-chips">
      {chips.map((chip) => (
        <span key={chip.words} className="model-chip" data-mark={chip.mark} title={chip.source}>
          {chip.words}{" "}
          <span role="img" aria-label={chip.source}>
            {MARKS[chip.mark] ?? ""}
          </span>
        </span>
      ))}
      {files !== null && <span className="model-chip">{files}</span>}
    </span>
  );
}

/** An option: a model of the list, or the name typed for a server's own model. */
type Option = { choice: ModelRefDto; row: ModelRowDto | null };

export interface ModelPickerProps {
  groups: ModelGroupDto[];
  /** The slot's model now, marked "✓ current". */
  current: ModelRefDto | null;
  onPick(choice: ModelRefDto): void;
  onClose(): void;
  onAddAccount(): void;
  onManageAccounts(): void;
}

export function ModelPicker({ groups, current, onPick, onClose, onAddAccount, onManageAccounts }: ModelPickerProps) {
  const base = `picker-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const panel = useRef<HTMLDivElement>(null);
  const [filter, setFilter] = useState("");
  const isCurrent = (c: ModelRefDto) => current?.account === c.account && current.model === c.model;

  const typed = filter.trim();
  const wanted = typed.toLowerCase();
  const shown = groups
    .map((group) => {
      const whole = group.label.toLowerCase().includes(wanted);
      const rows = group.rows.filter((r) => whole || r.model.toLowerCase().includes(wanted));
      const options: Option[] = rows.map((row) => ({ choice: { account: row.account, model: row.model }, row }));
      if (group.typed && typed !== "" && !group.rows.some((r) => r.model === typed)) {
        options.push({ choice: { account: group.account, model: typed }, row: null });
      }
      return { group, options };
    })
    .filter(({ options }) => typed === "" || options.length > 0);
  const flat = shown.flatMap(({ options }) => options);
  const [active, setActive] = useState(() => Math.max(0, flat.findIndex((o) => isCurrent(o.choice))));
  // The list may shrink under the active option (an Account was added or left).
  const at = Math.min(active, flat.length - 1);
  const optionId = (index: number) => `${base}-option-${index}`;

  useEffect(() => {
    document.getElementById(`${base}-option-${at}`)?.scrollIntoView?.({ block: "nearest" });
  }, [base, at]);

  // A press outside closes the picker (its options never take the focus).
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const press = (event: Event) => {
      if (!panel.current?.contains(event.target as Node)) close.current();
    };
    document.addEventListener("pointerdown", press);
    return () => document.removeEventListener("pointerdown", press);
  }, []);

  const onKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (flat.length === 0) return;
      setActive((at + (event.key === "ArrowDown" ? 1 : -1) + flat.length) % flat.length);
    } else if (event.key === "Enter") {
      event.preventDefault();
      const option = flat[at];
      if (option !== undefined) onPick(option.choice);
    }
  };

  let index = -1;
  return (
    <div
      ref={panel}
      className="model-picker"
      role="dialog"
      aria-label="Choose a model"
      onKeyDown={(event) => {
        // Escape closes the picker; the sheet stays open.
        if (event.key !== "Escape") return;
        event.stopPropagation();
        onClose();
      }}
      onBlur={(event) => {
        const to = event.relatedTarget as Node | null;
        if (to !== null && !event.currentTarget.contains(to)) onClose();
      }}
    >
      <input
        className="sheet-input"
        type="text"
        role="combobox"
        aria-label="Filter models"
        aria-expanded="true"
        aria-controls={`${base}-list`}
        aria-autocomplete="list"
        aria-activedescendant={at >= 0 ? optionId(at) : undefined}
        placeholder="Type to filter"
        autoComplete="off"
        spellCheck={false}
        autoFocus
        value={filter}
        onChange={(event) => {
          setFilter(event.target.value);
          setActive(0);
        }}
        onKeyDown={onKeyDown}
      />
      <div id={`${base}-list`} className="model-list" role="listbox" aria-label="Models">
        {shown.map(({ group, options }) => (
          <div
            key={group.account}
            className="model-group"
            role="group"
            aria-label={group.onThisMac ? `${group.label}, on this Mac` : group.label}
          >
            <div className="model-group-head">
              <span className="model-group-name">{group.label}</span>
              {group.onThisMac && <span className="model-badge">On this Mac</span>}
            </div>
            {group.words !== null && <p className="sheet-note">{group.words}</p>}
            {options.map(({ choice, row }) => {
              index += 1;
              const here = index;
              return (
                <div
                  key={row === null ? "typed" : `model:${row.model}`}
                  id={optionId(here)}
                  className="model-option"
                  role="option"
                  aria-selected={isCurrent(choice)}
                  data-active={here === at}
                  onMouseDown={(event) => event.preventDefault()}
                  onMouseMove={() => setActive(here)}
                  onClick={() => onPick(choice)}
                >
                  {row === null ? (
                    <span className="model-name">{`Use "${choice.model}"`}</span>
                  ) : (
                    <>
                      <span className="model-line">
                        <span className="model-name">{row.model}</span>
                        {row.recommended !== null && <span className="model-badge">{row.recommended}</span>}
                        {isCurrent(choice) && <span className="model-current">✓ current</span>}
                      </span>
                      <span className="model-line">
                        <Chips chips={row.chips} files={row.files} />
                        <span className="model-cost">{row.cost}</span>
                      </span>
                      {row.warnings.map((words) => (
                        <span key={words} className="model-warning">
                          {words}
                        </span>
                      ))}
                    </>
                  )}
                </div>
              );
            })}
          </div>
        ))}
      </div>
      {flat.length === 0 && <p className="sheet-note">{typed === "" ? "No model to choose yet." : "No model matches."}</p>}
      <div className="model-foot">
        <button type="button" className="button-secondary" onClick={onAddAccount}>
          Add Account…
        </button>
        <span className="sheet-hint">○ known from metadata · ✓ tested on this Mac</span>
        <button type="button" className="button-secondary" onClick={onManageAccounts}>
          Manage Accounts…
        </button>
      </div>
    </div>
  );
}
