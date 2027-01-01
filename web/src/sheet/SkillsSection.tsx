// Story 5.17 (EXPERIENCE "Skills"; AD-38): the seat's skills. A skill adds
// instructions; the first one also lets the seat read the skill's own files.
// A tool a skill asks for is shown as granted or not, and giving it is a change
// of its own in Tools & connectors. S or the button opens the project's skills;
// Return attaches; Delete detaches.
import { useId, useRef, useState } from "react";
import type { SkillCardDto } from "../api/generated/SkillCardDto";
import { Section, useFloating } from "./Section";

export interface SkillsSectionProps {
  skills: SkillCardDto[];
  attaching: boolean;
  onAttaching(open: boolean): void;
  onChange(skill: SkillCardDto, on: boolean): void;
  /** Opens the tools library. */
  onAddTool(): void;
}

const filesWords = (n: number) => (n === 1 ? "1 reference file" : `${n} reference files`);

export function SkillsSection({ skills, attaching, onAttaching, onChange, onAddTool }: SkillsSectionProps) {
  const button = useRef<HTMLButtonElement>(null);
  const attached = skills.filter((s) => s.attached);
  const rest = skills.filter((s) => !s.attached);
  const lacking = attached.some((s) => s.asks.some((a) => !a.granted));

  const close = () => {
    onAttaching(false);
    button.current?.focus();
  };
  const detach = (skill: SkillCardDto) => {
    button.current?.focus();
    onChange(skill, false);
  };

  return (
    <Section
      name="Skills"
      group="powers"
      summary={attached.length === 0 ? "No skills · Attach…" : null}
      open={attaching}
    >
      {attached.length > 0 && (
        <ul className="card-rows" aria-label="Attached skills">
          {attached.map((skill) => (
            <li
              key={skill.id}
              className="card-row"
              aria-label={skill.name}
              onKeyDown={(event) => {
                if (event.key !== "Backspace" && event.key !== "Delete") return;
                event.preventDefault();
                detach(skill);
              }}
            >
              <div className="model-line">
                <span className="model-name">{skill.name}</span>
                {skill.references > 0 && <span className="sheet-hint">{filesWords(skill.references)}</span>}
                <button
                  type="button"
                  className="card-text-button"
                  aria-label={`Detach ${skill.name}`}
                  aria-keyshortcuts="Backspace"
                  onClick={() => detach(skill)}
                >
                  Detach
                </button>
              </div>
              <p className="sheet-hint">{skill.description}</p>
              {skill.asks.length > 0 && (
                <div className="model-line">
                  <span className="sheet-hint">Asks for</span>
                  {skill.asks.map((ask) => (
                    <span key={ask.tool} className="model-chip" data-reads={ask.granted ? "native" : "no"}>
                      {`${ask.tool} ${ask.granted ? "granted" : "not granted"}`}
                    </span>
                  ))}
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
      {lacking && (
        <button type="button" className="button-secondary model-alone" onClick={onAddTool}>
          Add in Tools & connectors…
        </button>
      )}
      <div className="model-slot">
        <button
          ref={button}
          type="button"
          className="tool-add"
          aria-haspopup="dialog"
          aria-expanded={attaching}
          aria-keyshortcuts="S"
          onPointerDown={(event) => attaching && event.nativeEvent.stopPropagation()}
          onClick={() => (attaching ? close() : onAttaching(true))}
        >
          Attach skill…
        </button>
        {attaching && (
          <SkillPicker
            skills={rest}
            onPick={(skill) => {
              close();
              onChange(skill, true);
            }}
            onClose={close}
            onLeave={() => onAttaching(false)}
          />
        )}
      </div>
      <p className="sheet-hint">
        A skill adds instructions. The first one also lets this seat read the skill's own files.
      </p>
    </Section>
  );
}

interface SkillPickerProps {
  skills: SkillCardDto[];
  onPick(skill: SkillCardDto): void;
  onClose(): void;
  onLeave(): void;
}

/** The filter keeps the focus and names the active skill, as the tools library does. */
function SkillPicker({ skills, onPick, onClose, onLeave }: SkillPickerProps) {
  const base = `skills-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const floating = useFloating(onLeave);
  const [filter, setFilter] = useState("");
  const [active, setActive] = useState(0);
  const wanted = filter.trim().toLowerCase();
  const shown = skills.filter((s) => `${s.name} ${s.description}`.toLowerCase().includes(wanted));
  const at = Math.min(active, shown.length - 1);

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (shown.length > 0) setActive((at + (event.key === "ArrowDown" ? 1 : -1) + shown.length) % shown.length);
    } else if (event.key === "Enter") {
      event.preventDefault();
      const skill = shown[at];
      if (skill !== undefined) onPick(skill);
    }
  };

  return (
    <div
      ref={floating.ref}
      className="model-picker"
      role="dialog"
      aria-label="Skills of this project"
      tabIndex={-1}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.stopPropagation();
        onClose();
      }}
      onBlur={floating.onBlur}
    >
      <input
        className="sheet-input"
        type="text"
        role="combobox"
        aria-label="Filter skills"
        aria-expanded="true"
        aria-controls={`${base}-list`}
        aria-autocomplete="list"
        aria-activedescendant={at >= 0 ? `${base}-${at}` : undefined}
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
      <div id={`${base}-list`} className="model-list" role="listbox" aria-label="Skills">
        {shown.map((skill, i) => (
          <div
            key={skill.id}
            id={`${base}-${i}`}
            className="model-option"
            role="option"
            aria-selected={i === at}
            data-active={i === at}
            onMouseMove={() => setActive(i)}
            onClick={() => onPick(skill)}
          >
            <span className="model-name">{skill.name}</span>
            <span className="model-cost">{skill.description}</span>
            {skill.asks.length > 0 && (
              <span className="model-cost">{`Asks for ${skill.asks.map((a) => a.tool).join(", ")}`}</span>
            )}
          </div>
        ))}
      </div>
      {shown.length === 0 && (
        <p className="sheet-note">
          {skills.length === 0 ? "This project has no other skill." : "No skill matches."}
        </p>
      )}
    </div>
  );
}
