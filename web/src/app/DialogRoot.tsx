// Story 5.1: where dialogs mount (story 20's confirmation dialog, and every
// sheet and popover after it). One element at the end of the shell; a Radix
// portal takes it as its container.
import * as Portal from "@radix-ui/react-portal";
import type { ReactNode } from "react";

export const DIALOG_ROOT_ID = "am-dialog-root";

export function DialogRoot() {
  return <div id={DIALOG_ROOT_ID} data-slot="dialog-root" />;
}

/** Renders `children` into the dialog root. */
export function DialogPortal({ children }: { children: ReactNode }) {
  return <Portal.Root container={document.getElementById(DIALOG_ROOT_ID)}>{children}</Portal.Root>;
}
