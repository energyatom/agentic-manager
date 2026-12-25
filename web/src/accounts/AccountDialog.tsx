// Story 5.5a: the frame the Account dialogs share: a native <dialog>
// opened as a modal when it mounts (the browser keeps focus inside and the
// page inert). Escape closes it, and focus goes back to what opened it.
import { type ReactNode, useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { DialogPortal } from "../app/DialogRoot";
import "../confirm/confirm.css";
import "./accounts.css";

/**
 * Aborted as soon as the dialog has closed (story 5.27), for the calls in
 * calls.ts: what was not sent by then is not sent.
 */
export function useClosed(): AbortSignal {
  const [controller] = useState(() => new AbortController());
  // A layout effect ends with the dialog, before anything else can run.
  useLayoutEffect(() => () => controller.abort(), [controller]);
  return controller.signal;
}

export interface AccountDialogProps {
  title: string;
  onClose(): void;
  children: ReactNode;
}

export function AccountDialog({ title, onClose, children }: AccountDialogProps) {
  const titleId = `account-${useId().replace(/[^A-Za-z0-9]/g, "")}`;
  const opener = useRef<Element | null>(null);
  const attach = useCallback((dialog: HTMLDialogElement | null) => {
    if (!dialog || dialog.open) return;
    opener.current = document.activeElement;
    if (typeof dialog.showModal === "function") dialog.showModal();
    else dialog.setAttribute("open", "");
  }, []);
  useEffect(
    () => () => {
      if (opener.current instanceof HTMLElement && opener.current.isConnected) opener.current.focus();
    },
    [],
  );
  return (
    <DialogPortal>
      <dialog
        ref={attach}
        className="widening-dialog account-dialog"
        aria-labelledby={titleId}
        onCancel={(event) => {
          event.preventDefault();
          onClose();
        }}
        onClose={onClose}
      >
        <h2 id={titleId} className="widening-title">
          {title}
        </h2>
        {children}
      </dialog>
    </DialogPortal>
  );
}
