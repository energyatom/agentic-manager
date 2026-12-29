// Story 5.9 (EXPERIENCE "Tools library"; key-seat-sheet.html §1): the
// floating list of what a seat can be given. The filter keeps the focus and
// names the active option (the ARIA combobox pattern, as the model picker);
// Return or a click picks it, and a row can be dragged onto the section.
// Every name and sentence is drawn as text.
import { useEffect, useId, useRef, useState } from "react";
import type { LibraryRowDto } from "../api/generated/LibraryRowDto";

const GROUPS: Array<{ id: string; name: string }> = [
  { id: "built-in", name: "Built-in" },
  { id: "connectors", name: "Connectors" },
  { id: "readers", name: "Readers" },
];

/** A tool's class, in words. */
export function classWords(id: string): string {
  switch (id) {
    case "read":
      return "Reads";
    case "local-write":
      return "Writes on this Mac";
    default:
      return "Acts outside, asks each time";
  }
}

export interface ToolsLibraryProps {
  rows: LibraryRowDto[];
  onPick(row: LibraryRowDto): void;
  onClose(): void;
  /** The row being dragged, null when the drag ends. */
  onDrag(row: LibraryRowDto | null): void;
}

export function ToolsLibrary({ rows, onPick, onClose, onDrag }: ToolsLibraryProps) {
  const base = `tools-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const panel = useRef<HTMLDivElement>(null);
  const [filter, setFilter] = useState("");
  const [active, setActive] = useState(0);

  const wanted = filter.trim().toLowerCase();
  const shown = GROUPS.map((group) => ({
    group,
    options: rows.filter((r) => r.group === group.id && `${r.name} ${r.words}`.toLowerCase().includes(wanted)),
  })).filter(({ options }) => options.length > 0);
  const flat = shown.flatMap(({ options }) => options);
  const at = Math.min(active, flat.length - 1);
  const optionId = (index: number) => `${base}-option-${index}`;

  useEffect(() => {
    document.getElementById(`${base}-option-${at}`)?.scrollIntoView?.({ block: "nearest" });
  }, [base, at]);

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
      const row = flat[at];
      if (row !== undefined) onPick(row);
    }
  };

  let index = -1;
  return (
    <div
      ref={panel}
      className="model-picker"
      role="dialog"
      aria-label="Tools library"
      // A press on a row (which may start a drag) keeps the focus in here.
      tabIndex={-1}
      onKeyDown={(event) => {
        // Escape closes the library; the sheet stays open.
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
        aria-label="Filter tools"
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
      <div id={`${base}-list`} className="model-list" role="listbox" aria-label="Tools">
        {shown.map(({ group, options }) => (
          <div key={group.id} className="model-group" role="group" aria-label={group.name}>
            <div className="model-group-head">
              <span className="model-group-name">{group.name}</span>
            </div>
            {options.map((row) => {
              index += 1;
              const here = index;
              return (
                <div
                  key={row.id}
                  id={optionId(here)}
                  className="model-option"
                  role="option"
                  aria-selected={here === at}
                  data-active={here === at}
                  draggable
                  onDragStart={(event) => {
                    event.dataTransfer.setData("text/plain", row.name);
                    event.dataTransfer.effectAllowed = "copy";
                    onDrag(row);
                  }}
                  onDragEnd={() => onDrag(null)}
                  onMouseMove={() => setActive(here)}
                  onClick={() => onPick(row)}
                >
                  <span className="model-line">
                    <span className="model-name">{row.name}</span>
                    {row.price !== null && <span className="model-cost">{row.price}</span>}
                  </span>
                  <span className="model-cost">{row.words}</span>
                  <span className="model-cost">{classWords(row.class)}</span>
                </div>
              );
            })}
          </div>
        ))}
      </div>
      {flat.length === 0 && (
        <p className="sheet-note">{wanted === "" ? "This seat has every tool there is." : "No tool matches."}</p>
      )}
    </div>
  );
}
