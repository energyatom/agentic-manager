// Story 5.17 (EXPERIENCE "Capabilities"; key-seat-sheet.html §1–2): the
// capabilities as one row of chips. On is filled with a check, off is an
// outline. One switched on waits for its review: drawn off, amber, with a
// dot. A chip's arrow (or Alt+Return) opens what it lets the seat do and who
// runs it; for Folder access that is the linked folders.
import { useRef, useState } from "react";
import type { CapabilityChipDto } from "../api/generated/CapabilityChipDto";
import type { SeatCardDto } from "../api/generated/SeatCardDto";
import type { SeatChangeDto } from "../api/generated/SeatChangeDto";
import { FolderPopover, type FolderActions } from "./FolderPopover";
import { Section, useFloating } from "./Section";

/** The value of the provider menu's last line, which is no Account's id. */
const ADD = "+";

export interface CapabilityChipsProps {
  card: SeatCardDto;
  /** The change of a capability that waits for the review. */
  waits(id: string): SeatChangeDto | undefined;
  onOff(id: string): void;
  onWait(change: SeatChangeDto, name: string, action: string): void;
  onDrop(id: string): void;
  onAddAccount?: (() => void) | undefined;
  folders: FolderActions;
}

export function CapabilityChips(props: CapabilityChipsProps) {
  const { card, waits, onOff, onWait, onDrop } = props;
  const [open, setOpen] = useState<string | null>(null);
  const arrows = useRef<Record<string, HTMLButtonElement | null>>({});
  const on = card.capabilities.filter((c) => c.on).length;
  const shown = card.capabilities.find((c) => c.id === open);

  const close = (back = true) => {
    if (back && open !== null) arrows.current[open]?.focus();
    setOpen(null);
  };
  const press = (chip: CapabilityChipDto) => {
    if (waits(chip.id) !== undefined) onDrop(chip.id);
    else if (chip.on) onOff(chip.id);
    else onWait({ kind: "capability", capability: chip.id, on: true }, chip.name, `Switch on ${chip.name}`);
  };
  const noteOf = (chip: CapabilityChipDto): string | null => {
    if (chip.id === "folder_access" && card.folders.length > 0) {
      return card.folders.length === 1 ? "1 folder" : `${card.folders.length} folders`;
    }
    return chip.on ? chip.provider : null;
  };

  return (
    <Section name="Capabilities" group="powers" note={`${on} of ${card.capabilities.length} on`}>
      <div className="model-slot">
        <ul className="cap-chips" aria-label="Capabilities">
          {card.capabilities.map((chip) => {
            const waiting = waits(chip.id) !== undefined;
            const note = noteOf(chip);
            return (
              <li key={chip.id} className="cap-chip" data-on={chip.on} data-waiting={waiting || undefined}>
                <button
                  type="button"
                  className="cap-chip-name"
                  aria-pressed={chip.on}
                  data-waiting={waiting || undefined}
                  title={waiting ? "Waits for your review. Press to take it off the list." : chip.lets}
                  onClick={() => press(chip)}
                  onKeyDown={(event) => {
                    if (event.key !== "Enter" || !event.altKey) return;
                    event.preventDefault();
                    setOpen(chip.id);
                  }}
                >
                  {chip.on && !waiting && <span aria-hidden="true">✓</span>}
                  {waiting && <span className="cap-dot" aria-hidden="true" />}
                  {chip.name}
                  {note !== null && <span className="cap-note">{` · ${note}`}</span>}
                  {waiting && <span className="cap-note">{chip.on ? " · change waits" : " · not on yet"}</span>}
                </button>
                <button
                  ref={(el) => {
                    arrows.current[chip.id] = el;
                  }}
                  type="button"
                  className="cap-chip-more"
                  aria-label={`Details of ${chip.name}`}
                  aria-haspopup="dialog"
                  aria-expanded={open === chip.id}
                  // Pressing it while its panel is open closes the panel, once.
                  onPointerDown={(event) => open === chip.id && event.nativeEvent.stopPropagation()}
                  onClick={() => (open === chip.id ? close() : setOpen(chip.id))}
                >
                  <span aria-hidden="true">▾</span>
                </button>
              </li>
            );
          })}
        </ul>
        {shown !== undefined && <Details key={shown.id} chip={shown} {...props} onClose={close} />}
      </div>
      <p className="sheet-hint">Built in and free. Add an Account only if you want a different provider.</p>
    </Section>
  );
}

function Details({
  chip,
  card,
  waits,
  onWait,
  onDrop,
  onAddAccount,
  folders,
  onClose,
}: CapabilityChipsProps & { chip: CapabilityChipDto; onClose(back?: boolean): void }) {
  // Pressed elsewhere, the focus is where the press put it.
  const floating = useFloating(() => onClose(false));
  const waiting = waits(chip.id);
  const picked =
    waiting?.kind === "capability"
      ? (waiting.provider ?? "")
      : (chip.providers.find((p) => p.current && chip.on)?.account ?? "");

  const choose = (value: string) => {
    if (value === ADD) {
      onAddAccount?.();
      return;
    }
    const provider = chip.providers.find((p) => (p.account ?? "") === value);
    if (provider === undefined) return;
    if (chip.on && provider.current) {
      onDrop(chip.id);
      return;
    }
    const change: SeatChangeDto = { kind: "capability", capability: chip.id, on: true };
    onWait(
      provider.account === null ? change : { ...change, provider: provider.account },
      chip.name,
      `Use ${provider.name} for ${chip.name}`,
    );
  };

  return (
    <div
      ref={floating.ref}
      className="model-picker"
      role="dialog"
      aria-label={chip.name}
      tabIndex={-1}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.stopPropagation();
        onClose();
      }}
      onBlur={floating.onBlur}
    >
      <TakeFocus />
      <p className="sheet-note">{chip.lets}</p>
      {chip.providers.length > 0 && (
        <label className="sheet-field">
          <span className="sheet-field-label">Provider</span>
          <select
            className="sheet-input"
            aria-label="Provider"
            value={picked}
            onChange={(event) => choose(event.target.value)}
          >
            {chip.providers.map((p) => (
              <option key={p.account ?? ""} value={p.account ?? ""}>
                {`${p.name} · ${p.price}`}
              </option>
            ))}
            <option value={ADD}>+ Add Account…</option>
          </select>
          {waiting !== undefined && <span className="model-warning">Not saved until you review it.</span>}
        </label>
      )}
      {chip.id === "folder_access" && (
        <FolderPopover
          folders={card.folders}
          textFallback={card.textFallback}
          leavesTo={card.leavesTo}
          actions={{
            ...folders,
            onChooseModel: () => {
              onClose(false);
              folders.onChooseModel();
            },
          }}
        />
      )}
    </div>
  );
}

/** The panel it is in takes the focus as it opens. */
function TakeFocus() {
  return <span hidden ref={focusPanel} />;
}

function focusPanel(el: HTMLElement | null) {
  el?.parentElement?.focus();
}
