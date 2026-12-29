// Story 5.3 (EXPERIENCE.md Undo toast, Saving; mockups/key-states-keyboard.html):
// the edit session the seat sheet, the Undo toast, the changed-on-disk banner
// and Settings › History share. It holds what the person needs to see after a
// save (the toast, and the words of an undo or a refusal), the unsaved edits a
// file changed outside the app left in conflict, and a revision number that
// moves whenever a screen should read the config again. The server holds the
// undo and redo stacks; this holds only what is on screen.
import type { Api } from "../api/client";
import type { UndoneDto } from "../api/generated/UndoneDto";

/** How long the toast stays (EXPERIENCE.md: 6 seconds). */
export const TOAST_MS = 6000;

const UNDO_PATH = "/api/v1/config/undo";
const REDO_PATH = "/api/v1/config/redo";

const LABELS: Record<string, string> = {
  instructions: "Instructions",
  goal: "Goal",
  backstory: "Backstory",
  description: "Description",
  name: "Name",
};

/** A field's name as the sheet and its toast say it. */
export function fieldLabel(field: string): string {
  return LABELS[field] ?? field;
}

export type Shortcut = "undo" | "redo";

/** Cmd+Z and Shift+Cmd+Z (Ctrl off a Mac); null for any other key. */
export function shortcutOf(event: KeyboardEvent): Shortcut | null {
  if (!(event.metaKey || event.ctrlKey) || event.altKey) return null;
  if (event.key.toLowerCase() !== "z") return null;
  return event.shiftKey ? "redo" : "undo";
}

/** Whether `el` is a field that has an undo of its own (a text field keeps it). */
export function inTextField(el: Element | null): boolean {
  if (el === null) return false;
  if (el instanceof HTMLTextAreaElement) return true;
  if (el instanceof HTMLInputElement) {
    return !["button", "checkbox", "radio", "submit", "reset", "range", "color", "file", "image"].includes(el.type);
  }
  const editable = el.getAttribute("contenteditable");
  return editable !== null && editable !== "false";
}

/** An edit that was refused because the file changed outside the app, kept so no text is lost. */
export interface Conflict {
  file: string;
  label: string;
  value: string;
}

export interface Notice {
  kind: "ok" | "refused";
  text: string;
}

export interface EditsSnapshot {
  /** "Changed Instructions." while the Undo toast shows, else null. */
  toast: string | null;
  /** The words of the last undo, redo or refusal. */
  notice: Notice | null;
  /** Moves when a screen should read the config again (an undo, a redo, a Reload). */
  revision: number;
  /** Moves with each saved edit: for what is worked out from the config, not for the sheet that saved it. */
  saves: number;
  conflicts: Conflict[];
}

/** The server's words and fix as one sentence. */
function refusedWords(error: { message: string; fix?: string | null }): string {
  return error.fix ? `${error.message} ${error.fix}` : error.message;
}

export class EditsStore {
  #api: Api;
  #snap: EditsSnapshot = { toast: null, notice: null, revision: 0, saves: 0, conflicts: [] };
  #listeners = new Set<() => void>();
  #toastTimer: ReturnType<typeof setTimeout> | null = null;
  #noticeTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(api: Api) {
    this.#api = api;
  }

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  getSnapshot = (): EditsSnapshot => this.#snap;

  #set(patch: Partial<EditsSnapshot>): void {
    this.#snap = { ...this.#snap, ...patch };
    for (const listener of [...this.#listeners]) listener();
  }

  #clearToastTimer(): void {
    if (this.#toastTimer !== null) clearTimeout(this.#toastTimer);
    this.#toastTimer = null;
  }

  #clearNoticeTimer(): void {
    if (this.#noticeTimer !== null) clearTimeout(this.#noticeTimer);
    this.#noticeTimer = null;
  }

  /** An edit was saved: the toast says what changed, for six seconds. */
  saved(label: string): void {
    this.#clearToastTimer();
    this.#clearNoticeTimer();
    this.#toastTimer = setTimeout(() => this.dismissToast(), TOAST_MS);
    this.#set({ toast: `Changed ${label}.`, notice: null, saves: this.#snap.saves + 1 });
  }

  dismissToast(): void {
    this.#clearToastTimer();
    if (this.#snap.toast !== null) this.#set({ toast: null });
  }

  #say(notice: Notice, patch: Partial<EditsSnapshot> = {}): void {
    this.#clearToastTimer();
    this.#clearNoticeTimer();
    this.#noticeTimer = setTimeout(() => {
      this.#noticeTimer = null;
      this.#set({ notice: null });
    }, TOAST_MS);
    this.#set({ toast: null, notice, ...patch });
  }

  /** Undoes the last edit this session made (the server holds the stack). */
  async undo(): Promise<void> {
    const answer = await this.#api.post<UndoneDto>(UNDO_PATH, {});
    if (!answer.ok) {
      this.#say({ kind: "refused", text: refusedWords(answer.error) });
      return;
    }
    this.#say(
      { kind: "ok", text: `Undid ${answer.data.label}. Shift+Cmd+Z puts it back.` },
      { revision: this.#snap.revision + 1 },
    );
  }

  /** Says in the notice line that something was refused (a sheet that closed with an unsaved edit). */
  warn(text: string): void {
    this.#say({ kind: "refused", text });
  }

  /** Story 5.33: says what was done elsewhere, with no Undo. */
  tell(text: string): void {
    this.#say({ kind: "ok", text });
  }

  /** Puts back what the last undo took away. */
  async redo(): Promise<void> {
    const answer = await this.#api.post<UndoneDto>(REDO_PATH, {});
    if (!answer.ok) {
      this.#say({ kind: "refused", text: refusedWords(answer.error) });
      return;
    }
    this.#say({ kind: "ok", text: `Put back ${answer.data.label}.` }, { revision: this.#snap.revision + 1 });
  }

  /** Screens read the config again (a Reload, or a write made elsewhere). */
  bump(): void {
    this.#set({ revision: this.#snap.revision + 1 });
  }

  /** Keeps an edit that was refused as changed on disk; one per file and field. */
  keepConflict(conflict: Conflict): void {
    const rest = this.#snap.conflicts.filter((c) => !(c.file === conflict.file && c.label === conflict.label));
    this.#set({ conflicts: [...rest, conflict] });
  }

  clearConflicts(): void {
    if (this.#snap.conflicts.length > 0) this.#set({ conflicts: [] });
  }
}
