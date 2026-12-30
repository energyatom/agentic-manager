// Story 5.17 (EXPERIENCE "Folder access"; AD-30, AD-31): the seat's linked
// folders, how its model gets each type of file in them, and where they go.
// What gives more (a link, writing, the text switch) is asked for at once and
// confirmed in the dialog; what takes away is saved with Undo. No file in a
// folder is ever touched from here.
import { useEffect, useState } from "react";
import type { FileBadgeDto } from "../api/generated/FileBadgeDto";
import type { SeatFolderDto } from "../api/generated/SeatFolderDto";

export interface FolderActions {
  onLink(path: string): void;
  onUnlink(folder: string): void;
  onWrite(folder: string, write: boolean, path: string): void;
  onTextFallback(on: boolean): void;
  onChooseModel(): void;
}

const READS: Record<string, string> = { native: "✓", text: "✓ text", "text-layer": "✓ text layer" };

export const badgeWords = (badge: FileBadgeDto) => `${badge.ext} ${READS[badge.reads] ?? "✗"}`;

function patternWords(folder: SeatFolderDto): string {
  const only = folder.include.length === 0 ? "All files" : folder.include.join(", ");
  return folder.exclude.length === 0 ? only : `${only}, but not ${folder.exclude.join(", ")}`;
}

export interface FolderPopoverProps {
  folders: SeatFolderDto[];
  textFallback: boolean;
  leavesTo: string[];
  actions: FolderActions;
}

export function FolderPopover({ folders, textFallback, leavesTo, actions }: FolderPopoverProps) {
  const [path, setPath] = useState("");
  // The folder that was typed is linked now.
  const count = folders.length;
  useEffect(() => setPath(""), [count]);
  const refused = folders.some((f) => f.badges.some((b) => b.reads === "no"));

  const link = () => {
    if (path.trim() !== "") actions.onLink(path.trim());
  };

  return (
    <>
      {folders.length === 0 && <p className="sheet-note">No folder is linked yet.</p>}
      <ul className="card-rows" aria-label="Linked folders">
        {folders.map((folder) => (
          <li key={folder.id} className="card-row" aria-label={folder.path}>
            <div className="model-line">
              <span className="model-name">{folder.id}</span>
              <span className="sheet-hint">{folder.path}</span>
              <button
                type="button"
                className="card-pill"
                aria-label={
                  folder.write
                    ? `Read & write: only read in ${folder.path}`
                    : `Read only: let it write in ${folder.path}`
                }
                onClick={() => actions.onWrite(folder.id, !folder.write, folder.path)}
              >
                {folder.write ? "Read & write" : "Read only"}
              </button>
              <button
                type="button"
                className="card-text-button"
                aria-label={`Unlink ${folder.path}`}
                onClick={(event) => {
                  // Its row goes away: the panel keeps the focus.
                  event.currentTarget.closest<HTMLElement>("[role='dialog']")?.focus({ preventScroll: true });
                  actions.onUnlink(folder.id);
                }}
              >
                Unlink
              </button>
            </div>
            <span className="sheet-hint">
              {patternWords(folder)}
              {folder.files !== null && ` · ${folder.files === 1 ? "1 file" : `${folder.files} files`}`}
            </span>
            {folder.problem !== null && <p className="model-warning">{folder.problem}</p>}
            {folder.badges.length > 0 && (
              <ul className="model-chips" aria-label="File types">
                {folder.badges.map((badge) => (
                  <li key={badge.ext} className="model-chip" data-reads={badge.reads}>
                    {badgeWords(badge)}
                  </li>
                ))}
              </ul>
            )}
            {folder.badges.map(
              (badge) =>
                badge.reason !== null && (
                  <p key={badge.ext} className="sheet-hint">
                    {badge.reason}
                  </p>
                ),
            )}
          </li>
        ))}
      </ul>
      {refused && (
        <button type="button" className="button-secondary model-alone" onClick={actions.onChooseModel}>
          Choose a model…
        </button>
      )}
      <div className="card-add">
        <input
          className="sheet-input"
          type="text"
          aria-label="Folder to link"
          placeholder="~/Documents/notes"
          autoComplete="off"
          autoCapitalize="off"
          spellCheck={false}
          value={path}
          onChange={(event) => setPath(event.target.value)}
          onKeyDown={(event) => {
            if (event.key !== "Enter") return;
            event.preventDefault();
            link();
          }}
        />
        {/* Not `disabled`: it has the focus back when its confirmation closes. */}
        <button type="button" className="button-secondary" aria-disabled={path.trim() === "" || undefined} onClick={link}>
          Link folder…
        </button>
      </div>
      <p className="sheet-hint">Write it from your home folder with ~/ first, or from the project folder.</p>
      <button
        type="button"
        role="switch"
        aria-checked={textFallback}
        aria-label="Text fallback for text-only models"
        className="card-switch"
        onClick={() => actions.onTextFallback(!textFallback)}
      >
        <span className="card-switch-box" aria-hidden="true">
          {textFallback ? "✓" : ""}
        </span>
        Text fallback for text-only models
      </button>
      <p className="sheet-hint">
        Gives this seat's model the plain text of text files and of PDF text layers. Office files and images are never
        converted.
      </p>
      {folders.length > 0 && leavesTo.length > 0 && (
        <p className="model-warning">{`Leaves this Mac → ${leavesTo.join(", ")}`}</p>
      )}
    </>
  );
}
