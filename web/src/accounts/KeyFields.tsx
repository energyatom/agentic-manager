// Story 5.21: the fields the Account dialogs share. `KeyFields` is a key typed
// into a password field that React never holds (the dialog reads it once from
// `field` and empties it), whether it is checked first, and the yes to one
// that looks unusual. `TypedField` is a word typed to confirm.
import type { RefObject } from "react";

/** Whether the person was asked about a key that looks unusual, and said yes. */
export type Unusual = "unasked" | "asked" | "yes";

export interface KeyFieldsProps {
  id: string;
  label: string;
  field: RefObject<HTMLInputElement | null>;
  /** Null when the key is not one the provider is asked about. */
  check: { on: boolean; disabled: boolean; set(on: boolean): void } | null;
  unusual: Unusual;
  setUnusual(unusual: Unusual): void;
}

export function KeyFields({ id, label, field, check, unusual, setUnusual }: KeyFieldsProps) {
  return (
    <>
      <div className="widening-type">
        <label htmlFor={id}>{label}</label>
        <input id={id} ref={field} className="field" type="password" autoComplete="off" spellCheck={false} />
      </div>
      {check !== null && (
        <label className="account-check">
          <input
            type="checkbox"
            checked={check.on}
            disabled={check.disabled}
            onChange={(event) => check.set(event.target.checked)}
          />
          Check the key with the provider
        </label>
      )}
      {unusual !== "unasked" && (
        <label className="account-check">
          <input
            type="checkbox"
            checked={unusual === "yes"}
            onChange={(event) => setUnusual(event.target.checked ? "yes" : "asked")}
          />
          This key is right, although it looks unusual
        </label>
      )}
    </>
  );
}

export interface TypedFieldProps {
  id: string;
  label: string;
  value: string;
  set(value: string): void;
}

export function TypedField({ id, label, value, set }: TypedFieldProps) {
  return (
    <div className="widening-type">
      <label htmlFor={id}>{label}</label>
      <input
        id={id}
        className="field"
        type="text"
        value={value}
        autoComplete="off"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        onChange={(event) => set(event.target.value)}
      />
    </div>
  );
}
