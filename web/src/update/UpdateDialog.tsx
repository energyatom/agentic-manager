// Story 5.33 (mockups/key-config-update.html §2): the confirmation of a config
// update. Keeping the files is the primary button, has focus, and is what
// Return and Escape do; updating is the secondary button. A native <dialog>
// opened with showModal(), as in ../confirm/WideningDialog.
import { useCallback, useEffect, useId, useRef } from "react";
import { DialogPortal } from "../app/DialogRoot";
import { plural } from "./update";
import "../confirm/confirm.css";
import "./update.css";

export interface UpdateDialogProps {
  files: string[];
  /** Files too old for any update: named as not part of this. */
  notPart: string[];
  /** The files are being written: both buttons wait. */
  writing: boolean;
  onKeep(): void;
  onUpdate(): void;
}

export function UpdateDialog({ files, notPart, writing, onKeep, onUpdate }: UpdateDialogProps) {
  const base = `update-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const yes = useRef<HTMLButtonElement>(null);
  const opener = useRef<Element | null>(null);
  const one = files.length === 1;

  const attach = useCallback((d: HTMLDialogElement | null) => {
    if (d === null || d.open) return;
    opener.current = document.activeElement;
    if (typeof d.showModal === "function") d.showModal();
    else d.setAttribute("open", "");
    d.querySelector<HTMLButtonElement>("[data-keep]")?.focus();
  }, []);
  // Closing gives focus back to the button that opened it.
  useEffect(
    () => () => {
      if (opener.current instanceof HTMLElement && opener.current.isConnected) opener.current.focus();
    },
    [],
  );

  const keep = () => {
    if (!writing) onKeep();
  };
  return (
    <DialogPortal>
      <dialog
        ref={attach}
        className="widening-dialog"
        aria-labelledby={`${base}-title`}
        aria-describedby={`${base}-body`}
        onCancel={(event) => {
          event.preventDefault();
          keep();
        }}
        onClose={keep}
        onKeyDown={(event) => {
          if (event.key === "Escape" || (event.key === "Enter" && event.target !== yes.current)) {
            event.preventDefault();
            keep();
          }
        }}
      >
        <h2 id={`${base}-title`} className="widening-title">
          Update {plural(files.length)}?
        </h2>
        <div id={`${base}-body`}>
          {!one && (
            <p className="widening-lead">
              These {files.length} are updated together. If one cannot be written, the app puts the others back.
            </p>
          )}
          <ul className="update-names">
            {files.map((file) => (
              <li key={file} data-file-text>
                {file}
              </li>
            ))}
          </ul>
        </div>
        <p className="widening-words">
          {one
            ? "It gets a History entry, made by you. Anything the updated file newly allows still waits for your review, and nothing runs before that."
            : "Each file gets its own History entry, made by you. Anything the updated files newly allow still waits for your review, and nothing runs before that."}
        </p>
        {notPart.map((file) => (
          <p key={file} className="widening-words">
            {file} is not part of this and still needs you.
          </p>
        ))}
        <div className="widening-actions">
          <button type="button" className="button-primary" data-keep aria-disabled={writing} onClick={keep}>
            {one ? "Keep file as it is" : "Keep files as they are"}
          </button>
          <button
            ref={yes}
            type="button"
            className="button-secondary"
            aria-disabled={writing}
            onClick={() => {
              if (!writing) onUpdate();
            }}
          >
            {writing ? "Updating…" : `Update ${plural(files.length)}`}
          </button>
        </div>
      </dialog>
    </DialogPortal>
  );
}
