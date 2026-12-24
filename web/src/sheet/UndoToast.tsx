// Story 5.3 (EXPERIENCE.md Undo toast): "Changed <thing>. Undo" for six
// seconds after a config edit; the words of an undo, a redo or a refusal after
// it. A polite status for what happened, an alert for a refusal.
import { useSyncExternalStore } from "react";
import type { EditsStore } from "./edits";
import "./sheet.css";

export function UndoToast({ edits }: { edits: EditsStore }) {
  const snap = useSyncExternalStore(edits.subscribe, edits.getSnapshot);
  if (snap.notice?.kind === "refused") {
    return (
      <div className="undo-toast undo-toast-refused" role="alert">
        {snap.notice.text}
      </div>
    );
  }
  if (snap.notice !== null) {
    return (
      <div className="undo-toast" role="status" aria-live="polite">
        {snap.notice.text}
      </div>
    );
  }
  if (snap.toast === null) return null;
  return (
    <div className="undo-toast" role="status" aria-live="polite">
      <span>{snap.toast}</span>
      <button type="button" className="undo-toast-button" onClick={() => void edits.undo()}>
        Undo
      </button>
    </div>
  );
}
