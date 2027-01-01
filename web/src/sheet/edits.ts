// Story 5.3 (EXPERIENCE.md Undo toast, Saving; mockups/key-states-keyboard.html):
// the edit session the seat sheet, the Undo toast, the changed-on-disk banner
// and Settings › History share. It holds what the person needs to see after a
// save (the toast, and the words of an undo or a refusal), the unsaved edits a
// file changed outside the app left in conflict, and a revision number that
// moves whenever a screen should read the config again. The server holds the
// undo and redo stacks; this holds only what is on screen.
//
// Story 5.10 (AD-15; owner, 2026-12-30): an undo, a redo or a change of the org
// chart that the server asks a confirmation for waits as `review`, which the
// page shows; its single-use token stays in the `TokenWaiter`.
//
// Story 5.49 (DR-571): the org chart is drawn from a read that comes after the
// undo or change it shows. What must be judged by the chart as it is now, a key
// that moves a seat, waits here until that read is drawn.
import type { Api } from "../api/client";
import type { ApiError } from "../api/generated/ApiError";
import type { ConfirmIssuedDto } from "../api/generated/ConfirmIssuedDto";
import type { UndoneDto } from "../api/generated/UndoneDto";
import type { UntrustedTextDto } from "../api/generated/UntrustedTextDto";
import { confirmLabel, TOKEN_WAIT_MS, TokenWaiter } from "../confirm/confirm";
import { errorWords, readable } from "./models";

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
  role: "Role",
  tint: "Tint",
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

/** What the server asks the person to confirm (story 5.10). */
export interface EditReview {
  sentences: UntrustedTextDto[];
  words: string;
  /** The confirming button's words, naming the effect. */
  confirmWords: string;
  /** What the untrusted well is headed, when it does not quote the project's own files. */
  flag?: string | undefined;
  /** The confirmed call is on its way. */
  busy: boolean;
}

/** How a command that may be confirmed ended. */
export type Outcome<T> =
  | { kind: "done"; data: T }
  | { kind: "kept" }
  /** `code`: the server's, when it was the server that refused. */
  | { kind: "refused"; words: string; code?: string };

const refusedBy = (error: ApiError): { kind: "refused"; words: string; code: string } => ({
  kind: "refused",
  words: errorWords(error),
  code: error.code,
});

/** Story 5.49: something that is judged by the chart, and so waits until the chart shows the last change. */
export interface ChartWait {
  /** Does it; false when it was dropped after all, and what waits behind it with it. */
  act(): boolean;
  /** It will not be done: what it waited for did not come about, or the chart could not be read. */
  lost(): void;
}

export interface EditsSnapshot {
  /** Set while a command waits for the person's confirmation. */
  review: EditReview | null;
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

export class EditsStore {
  #api: Api;
  #waiter: TokenWaiter;
  /** What the person's answer to `review` does. */
  #answer: { yes(): Promise<void>; no(): void } | null = null;
  #snap: EditsSnapshot = { review: null, toast: null, notice: null, revision: 0, saves: 0, conflicts: [] };
  #listeners = new Set<() => void>();
  #toastTimer: ReturnType<typeof setTimeout> | null = null;
  #noticeTimer: ReturnType<typeof setTimeout> | null = null;
  /** Story 5.49: the commands that may still change the chart. */
  #out = 0;
  /** The `chartMark` the drawn chart was asked for at. */
  #shown = 0;
  /** The last read of the chart failed. */
  #unread = false;
  #waiting: ChartWait[] = [];

  constructor(api: Api, waiter: TokenWaiter = new TokenWaiter()) {
    this.#api = api;
    this.#waiter = waiter;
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
    this.#toast(`Changed ${label}.`);
  }

  #toast(text: string, patch: Partial<EditsSnapshot> = {}): void {
    this.#clearToastTimer();
    this.#clearNoticeTimer();
    this.#toastTimer = setTimeout(() => this.dismissToast(), TOAST_MS);
    this.#set({ toast: text, notice: null, saves: this.#snap.saves + 1, ...patch });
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

  /**
   * Posts `body` to `path`. When the server asks for a confirmation, waits for
   * the person's answer to `review`; a yes posts the same body with its token.
   * Without `confirmWords` the button is named by how much is allowed.
   */
  async run<T>(path: string, body: object, confirmWords?: string, flag?: string): Promise<Outcome<T>> {
    // One confirmation at a time: the dialog is modal, the keys are not.
    if (this.#answer !== null) return { kind: "kept" };
    const first = await readable(this.#api.post<T | ConfirmIssuedDto>(path, body));
    if (!first.ok) return refusedBy(first.error);
    if (first.status !== 202) return { kind: "done", data: first.data as T };
    const issued = first.data as ConfirmIssuedDto;
    if (!(await this.#waiter.wait(issued.requestId, TOKEN_WAIT_MS))) {
      return {
        kind: "refused",
        words:
          "The confirmation did not reach this window, so nothing can be confirmed here. Nothing was written. Reload this page, then try again.",
      };
    }
    if (this.#answer !== null) return { kind: "kept" };
    const sentences = issued.preview?.widenings ?? [];
    const review: EditReview = {
      sentences,
      words: issued.words,
      confirmWords: confirmWords ?? confirmLabel(sentences.length),
      flag,
      busy: false,
    };
    return new Promise((done) => {
      const end = (outcome: Outcome<T>) => {
        this.#answer = null;
        this.#set({ review: null });
        done(outcome);
      };
      let sent = false;
      this.#answer = {
        no: () => {
          if (sent) return;
          this.#waiter.take(issued.requestId);
          end({ kind: "kept" });
        },
        yes: async () => {
          if (sent) return;
          sent = true;
          const confirmToken = this.#waiter.take(issued.requestId);
          if (confirmToken === null) {
            return end({
              kind: "refused",
              words: "This confirmation is no longer held by this window. Nothing was written. Try again.",
            });
          }
          this.#set({ review: { ...review, busy: true } });
          const second = await readable(this.#api.post<T>(path, { ...body, confirmToken }));
          end(second.ok ? { kind: "done", data: second.data } : refusedBy(second.error));
        },
      };
      this.#set({ review });
      // A key pressed before the question was seen is not an answer to it.
      this.#lose();
    });
  }

  /**
   * Story 5.49: runs `work`, a command that may change the chart. Until it ends
   * the chart is not current. `work` gives whether the change was made.
   */
  async command(work: () => Promise<boolean>): Promise<void> {
    this.#out += 1;
    let made = false;
    try {
      made = await work();
    } finally {
      this.#out -= 1;
      if (!made) this.#lose();
      this.#settle();
    }
  }

  /** Which state of the config a read of the chart that starts now will show. */
  chartMark(): number {
    return this.#snap.revision + this.#snap.saves;
  }

  /** The chart asked for at `mark` is drawn. */
  chartShows(mark: number): void {
    this.#shown = Math.max(this.#shown, mark);
    if (this.#shown === this.chartMark()) this.#unread = false;
    this.#settle();
  }

  /** The chart could not be read. */
  chartUnread(): void {
    if (this.#shown === this.chartMark()) return;
    this.#unread = true;
    // A command that is out is followed by a read of its own, or ends what waits.
    if (this.#out === 0) this.#lose();
  }

  /** Does `wait` now if the chart shows the last change, else in turn once it does. */
  whenChartIsCurrent(wait: ChartWait): void {
    this.#waiting.push(wait);
    if (this.#unread && this.#out === 0) {
      // No read is on its way: ask for one.
      this.#unread = false;
      this.bump();
    }
    this.#settle();
  }

  #settle(): void {
    // One that sends a command makes the rest wait for it.
    while (this.#out === 0 && this.#shown === this.chartMark()) {
      const next = this.#waiting.shift();
      if (next === undefined) return;
      if (!next.act()) this.#lose();
    }
  }

  #lose(): void {
    for (const wait of this.#waiting.splice(0)) wait.lost();
  }

  /** The person confirms `review`. */
  async confirmReview(): Promise<void> {
    await this.#answer?.yes();
  }

  /** The person keeps things as they are. */
  keepCurrent(): void {
    this.#answer?.no();
  }

  /** Story 5.10: a change of the chart was made: the toast says it, and the screens read the config again. */
  did(text: string): void {
    this.#toast(text, { revision: this.#snap.revision + 1 });
  }

  /** Undoes the last edit this session made (the server holds the stack). */
  undo(): Promise<void> {
    return this.#inTurn("Undo", () =>
      this.#unOrRedo(UNDO_PATH, "Undo it", (label) => `Undid ${label}. Shift+Cmd+Z puts it back.`),
    );
  }

  /** An undo or a redo never overtakes a key that waits: it would take back an older edit. */
  #inTurn(name: string, send: () => Promise<void>): Promise<void> {
    if (this.#waiting.length === 0) return send();
    return new Promise((done, failed) =>
      this.whenChartIsCurrent({
        act: () => {
          send().then(done, failed);
          return true;
        },
        lost: () => {
          this.warnToo(`${name} was not done, because what was pressed before it was not done. Press it again if you still want it.`);
          done();
        },
      }),
    );
  }

  #unOrRedo(path: string, confirmWords: string, said: (label: string) => string): Promise<void> {
    return this.command(async () => {
      const out = await this.run<UndoneDto>(path, {}, confirmWords);
      if (out.kind === "refused") this.#say({ kind: "refused", text: out.words });
      if (out.kind !== "done") return false;
      this.#say({ kind: "ok", text: said(out.data.label) }, { revision: this.#snap.revision + 1 });
      return true;
    });
  }

  /** Says in the notice line that something was refused (a sheet that closed with an unsaved edit). */
  warn(text: string): void {
    this.#say({ kind: "refused", text });
  }

  /** Story 5.49: as `warn`, after a refusal that is still shown; the same words are said once. */
  warnToo(text: string): void {
    const now = this.#snap.notice?.kind === "refused" ? this.#snap.notice.text : "";
    this.warn(now === "" ? text : now.includes(text) ? now : `${now} ${text}`);
  }

  /** Story 5.33: says what was done elsewhere, with no Undo. */
  tell(text: string): void {
    this.#say({ kind: "ok", text });
  }

  /** Puts back what the last undo took away. */
  redo(): Promise<void> {
    return this.#inTurn("Redo", () => this.#unOrRedo(REDO_PATH, "Put it back", (label) => `Put back ${label}.`));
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
