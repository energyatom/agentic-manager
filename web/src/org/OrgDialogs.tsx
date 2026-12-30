// Story 5.10 (EXPERIENCE "Add-seat popover", "Seat card"; key-seat-sheet.html
// §5): the org chart's popovers (add a seat, add a team, move to, remove) and a
// card's menu. Each sends one change; a refusal is said where it was made.
// Names and roles come from the project's files and are drawn as plain text.
import { type FormEvent, type KeyboardEvent, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { ModelGroupDto } from "../api/generated/ModelGroupDto";
import type { ModelPickerDto } from "../api/generated/ModelPickerDto";
import type { ModelRefDto } from "../api/generated/ModelRefDto";
import type { OrgChangeDto } from "../api/generated/OrgChangeDto";
import type { OrgDto } from "../api/generated/OrgDto";
import type { RoleDto } from "../api/generated/RoleDto";
import type { RolesDto } from "../api/generated/RolesDto";
import type { SeatDto } from "../api/generated/SeatDto";
import type { SeatRemovalDto } from "../api/generated/SeatRemovalDto";
import type { TeamDto } from "../api/generated/TeamDto";
import { ModelPicker } from "../sheet/ModelPicker";
import { errorWords, readable } from "../sheet/models";
import { Popover, Refused } from "../stop/StopEverything";
import { HEAD_ROLE } from "./chart";
import { isUnder } from "./moves";
import "../confirm/confirm.css";
import "../sheet/sheet.css";
import "../sheet/models.css";

/** The role the popover starts on. */
const FIRST_ROLE = "Analyst";

/** Sends a change; the words of its refusal, or null when it was made or kept back. */
export type Send = (change: OrgChangeDto) => Promise<string | null>;

/** One change at a time, with why the last was refused. */
function useSend(send: Send) {
  const [busy, setBusy] = useState(false);
  const [refusal, setRefusal] = useState<string | null>(null);
  const sent = useRef(false);
  const go = async (change: OrgChangeDto) => {
    if (sent.current) return;
    sent.current = true;
    setBusy(true);
    setRefusal(null);
    try {
      setRefusal(await send(change));
    } finally {
      sent.current = false;
      setBusy(false);
    }
  };
  return { busy, refusal, go };
}

export interface AddSeatProps {
  api: Api;
  /** The seat the new one reports to, or null for the team itself. */
  under: SeatDto | null;
  team: { id: string; name: string };
  send: Send;
  onClose(): void;
  onAccounts(): void;
}

export function AddSeat({ api, under, team, send, onClose, onAccounts }: AddSeatProps) {
  const [roles, setRoles] = useState<RoleDto[] | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [name, setName] = useState("");
  // How far ↑ and ↓ went from the first role: keys pressed before the roles
  // were read count too, and so does Return (`early`).
  const [steps, setSteps] = useState(0);
  const [early, setEarly] = useState(false);
  const [picked, setPicked] = useState<ModelRefDto | null>(null);
  const [groups, setGroups] = useState<ModelGroupDto[] | null>(null);
  const change = useRef<HTMLButtonElement>(null);
  const { busy, refusal, go } = useSend(send);

  useEffect(() => {
    void readable(api.get<RolesDto>("/api/v1/roles")).then((answer) => {
      if (answer.ok) setRoles(answer.data.roles);
      else setUnread(errorWords(answer.error));
    });
  }, [api]);

  const count = roles?.length ?? 0;
  const first = Math.max(0, (roles ?? []).findIndex((r) => r.name === FIRST_ROLE));
  const role = count === 0 ? null : roles![(((first + steps) % count) + count) % count]!;
  const step = (event: KeyboardEvent) => {
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    event.preventDefault();
    setSteps(steps + (event.key === "ArrowDown" ? 1 : -1));
  };
  const pickModel = async () => {
    if (role === null) return;
    setUnread(null);
    const answer = await readable(api.get<ModelPickerDto>(`/api/v1/roles/${encodeURIComponent(role.id)}/models`));
    if (answer.ok) setGroups(answer.data.groups);
    else setUnread(errorWords(answer.error));
  };
  const closePicker = () => {
    setGroups(null);
    change.current?.focus();
  };
  const create = () => {
    if (role === null) return setEarly(true);
    // A person's seat runs on no model.
    const model = role.human ? null : picked;
    void go({ kind: "create-seat", name, role: role.id, team: team.id, reportsTo: under?.id ?? null, model });
  };
  useEffect(() => {
    if (!early || role === null) return;
    setEarly(false);
    create();
  }, [early, role]); // eslint-disable-line
  const submit = (event: FormEvent) => {
    event.preventDefault();
    create();
  };

  return (
    <Popover title={under === null ? `Add a seat to ${team.name}` : `Add a seat under ${under.name}`} onClose={onClose}>
      <form
        className="org-form"
        onSubmit={submit}
        onKeyDownCapture={(event) => {
          // Escape closes only the picker: the dialog's own Escape is not sent.
          if (event.key === "Escape" && groups !== null) event.preventDefault();
        }}
      >
        <label className="sheet-field">
          <span className="sheet-field-label">Name</span>
          <input
            className="sheet-input"
            type="text"
            data-first
            autoComplete="off"
            spellCheck={false}
            value={name}
            onChange={(event) => setName(event.target.value)}
            onKeyDown={step}
          />
        </label>
        <fieldset className="role-choice">
          <legend className="sheet-field-label">Role template</legend>
          <div className="role-list">
            {(roles ?? []).map((r, at) => (
              <label key={r.id} className="role-option">
                <input type="radio" name="role" checked={r === role} onChange={() => setSteps(at - first)} />
                {r.name}
              </label>
            ))}
          </div>
          {role !== null && (
            <p className="sheet-hint" aria-live="polite">
              {role.human
                ? "A Human seat is you: no model and no tools."
                : role.capabilities.length === 0
                  ? `${role.name} brings no capabilities switched on.`
                  : `${role.name} brings: ${role.capabilities.join(", ")}`}
            </p>
          )}
        </fieldset>
        {role !== null && !role.human && (
          <div className="sheet-field">
            <span className="sheet-field-label">Model</span>
            <div className="model-row">
              <span>
                {picked !== null
                  ? `${picked.model} · ${picked.account}`
                  : role.model === null
                    ? "No model yet: the company has no default."
                    : `${role.model} · ${role.modelFrom ?? ""}`}
              </span>
              <button
                ref={change}
                type="button"
                className="button-secondary"
                aria-label="Change model"
                aria-disabled={groups !== null}
                onClick={() => void pickModel()}
              >
                Change…
              </button>
            </div>
            {groups !== null && (
              <ModelPicker
                groups={groups}
                current={picked}
                onPick={(choice) => {
                  setPicked(choice);
                  closePicker();
                }}
                onClose={closePicker}
                onAddAccount={onAccounts}
                onManageAccounts={onAccounts}
              />
            )}
          </div>
        )}
        {role !== null && !role.human && (
          <p className="sheet-hint">
            {`Arrives with the ${role.name} template's instructions, goal, backstory, capabilities and budget.`}
            {picked === null && " A shipped template needs no confirmation."}
          </p>
        )}
        <Refused words={refusal ?? unread} />
        <div className="widening-actions">
          <button type="button" className="button-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="button-primary" aria-disabled={busy}>
            Create
          </button>
        </div>
      </form>
    </Popover>
  );
}

export function AddTeam({ send, onClose }: { send: Send; onClose(): void }) {
  const [name, setName] = useState("");
  const { busy, refusal, go } = useSend(send);
  return (
    <Popover title="Add a team" onClose={onClose}>
      <form
        className="org-form"
        onSubmit={(event) => {
          event.preventDefault();
          void go({ kind: "add-team", name, parent: null });
        }}
      >
        <label className="sheet-field">
          <span className="sheet-field-label">Name</span>
          <input
            className="sheet-input"
            type="text"
            data-first
            autoComplete="off"
            spellCheck={false}
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
        </label>
        <Refused words={refusal} />
        <div className="widening-actions">
          <button type="button" className="button-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="button-primary" aria-disabled={busy}>
            Create
          </button>
        </div>
      </form>
    </Popover>
  );
}

export interface MoveToProps {
  org: OrgDto;
  seat: SeatDto;
  onPick(to: { under: SeatDto } | { team: TeamDto }): void;
  onClose(): void;
}

/** "Move to…": every team, and every seat that does not report to this one. */
export function MoveTo({ org, seat, onPick, onClose }: MoveToProps) {
  const teams = org.teams.filter((t) => t.id !== seat.team);
  const seats = org.seats.filter((s) => s.id !== seat.reportsTo && !isUnder(org, s, seat.id));
  const teamName = (id: string) => org.teams.find((t) => t.id === id)?.name ?? id;
  return (
    <Popover title={`Move ${seat.name} to…`} onClose={onClose}>
      <p className="widening-lead">Under a seat, or to another team. Another team asks for your confirmation.</p>
      <div className="move-list">
        {teams.length > 0 && <h3 className="sheet-field-label">Teams</h3>}
        {teams.map((t) => (
          <button key={t.id} type="button" className="button-secondary move-choice" onClick={() => onPick({ team: t })}>
            {t.name}
          </button>
        ))}
        {seats.length > 0 && <h3 className="sheet-field-label">Under a seat</h3>}
        {seats.map((s) => (
          <button key={s.id} type="button" className="button-secondary move-choice" onClick={() => onPick({ under: s })}>
            {`Under ${s.name}, ${teamName(s.team)}`}
          </button>
        ))}
      </div>
      <div className="widening-actions">
        <button type="button" className="button-secondary" data-first onClick={onClose}>
          Cancel
        </button>
      </div>
    </Popover>
  );
}

/** Remove always asks; a seat something still uses is not removed, and each use is named. */
export function RemoveSeat({ api, seat, send, onClose }: { api: Api; seat: SeatDto; send: Send; onClose(): void }) {
  const [removal, setRemoval] = useState<SeatRemovalDto | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const { busy, refusal, go } = useSend(send);
  useEffect(() => {
    void readable(api.get<SeatRemovalDto>(`/api/v1/seats/${encodeURIComponent(seat.id)}/removal`)).then((answer) => {
      if (answer.ok) setRemoval(answer.data);
      else setUnread(errorWords(answer.error));
    });
  }, [api, seat.id]);
  return (
    <Popover title={`Remove ${seat.name}?`} onClose={onClose}>
      {removal === null && unread === null && <p className="hold-note">Reading what uses it…</p>}
      {removal !== null && removal.uses.length === 0 && (
        <p className="widening-lead">
          Nothing names this seat. Its file is deleted from the project; its content stays in History, and Undo puts it back.
          {seat.role === HEAD_ROLE && " Seats of its team that name no manager then report to nobody."}
        </p>
      )}
      {removal !== null && removal.uses.length > 0 && (
        <>
          <p className="widening-lead">This seat is still used, so it cannot be removed yet. Change these first:</p>
          <ul className="widening-list">
            {removal.uses.map((use) => (
              <li key={use} className="widening-item">
                {use}
              </li>
            ))}
          </ul>
        </>
      )}
      <Refused words={refusal ?? unread} />
      <div className="widening-actions">
        <button type="button" className="button-primary" data-first onClick={onClose}>
          {`Keep ${seat.name}`}
        </button>
        {removal !== null && removal.uses.length === 0 && (
          <button
            type="button"
            className="button-secondary"
            aria-disabled={busy}
            onClick={() => void go({ kind: "remove-seat", seat: seat.id, beforeSha256: removal.beforeSha256 })}
          >
            {`Remove ${seat.name}`}
          </button>
        )}
      </div>
    </Popover>
  );
}

export interface MenuItem {
  label: string;
  run(): void;
}

export interface CardMenuProps {
  name: string;
  x: number;
  y: number;
  items: MenuItem[];
  /** Closed with nothing chosen, or just before an item runs. */
  onClose(): void;
}

/** A card's menu: arrows, Home and End move, Return chooses, Escape and Tab close. */
export function CardMenu({ name, x, y, items, onClose }: CardMenuProps) {
  const list = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ left: x, top: y });
  const close = useRef(onClose);
  close.current = onClose;
  useLayoutEffect(() => {
    const el = list.current;
    if (el === null) return;
    const box = el.getBoundingClientRect();
    setAt({
      left: Math.max(0, Math.min(x, window.innerWidth - box.width)),
      top: Math.max(0, Math.min(y, window.innerHeight - box.height)),
    });
    el.querySelector<HTMLElement>("[role='menuitem']")?.focus();
  }, [x, y]);
  useEffect(() => {
    const press = (event: Event) => {
      if (!list.current?.contains(event.target as Node)) close.current();
    };
    document.addEventListener("pointerdown", press);
    return () => document.removeEventListener("pointerdown", press);
  }, []);
  const onKeyDown = (event: KeyboardEvent) => {
    const all = [...(list.current?.querySelectorAll<HTMLElement>("[role='menuitem']") ?? [])];
    const now = all.indexOf(document.activeElement as HTMLElement);
    const to: Record<string, number> = {
      ArrowDown: (now + 1) % all.length,
      ArrowUp: (now - 1 + all.length) % all.length,
      Home: 0,
      End: all.length - 1,
    };
    if (event.key === "Escape" || event.key === "Tab") onClose();
    else if (to[event.key] !== undefined) all[to[event.key]!]?.focus();
    else return;
    event.preventDefault();
    event.stopPropagation();
  };
  return (
    <div ref={list} role="menu" aria-label={name} className="card-menu" style={at} onKeyDown={onKeyDown}>
      {items.map((item) => (
        <button
          key={item.label}
          type="button"
          role="menuitem"
          tabIndex={-1}
          className="card-menu-item"
          onClick={() => {
            onClose();
            item.run();
          }}
        >
          {item.label}
        </button>
      ))}
    </div>
  );
}
