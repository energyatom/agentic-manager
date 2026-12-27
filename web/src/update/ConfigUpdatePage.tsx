// Story 5.33 (EXPERIENCE "Config update page"; mockups/key-config-update.html;
// AD-7, AD-15, AD-16): the held-project page while the project's config files
// are from an earlier version of the app. It lists every file with its
// versions, notes and diff, or what a person must fix first, and has one
// action: the update of all of them, behind a confirmation. Accepting approves
// nothing new. Everything from a file is drawn as text only.
import { type ReactNode, useEffect, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { ConfigUpdateDto } from "../api/generated/ConfigUpdateDto";
import type { ConfigUpdateFileDto } from "../api/generated/ConfigUpdateFileDto";
import type { HoldView } from "../app/HoldBanner";
import type { TokenWaiter } from "../confirm/confirm";
import {
  acceptUpdate,
  askUpdate,
  blockedWords,
  leftWords,
  noPathWords,
  noteWords,
  plural,
  type Trouble,
  troubleWords,
  updatedWords,
  whatToDo,
} from "./update";
import { UpdateDialog } from "./UpdateDialog";
import "../confirm/confirm.css";
import "./update.css";

/** How the project stands: its hold, and the files that wait (null: none). */
export interface Held {
  hold: HoldView;
  update: ConfigUpdateDto | null;
  /** The hold or the files could not be read; `update` is what was read last. */
  unread?: boolean;
}

/**
 * What an update came to when the files could not be read after it: what was
 * read before is then old and is not shown. `trouble` null: it updated
 * `updated` files.
 */
export interface Lost {
  trouble: Trouble | null;
  updated: number;
}

export interface ConfigUpdatePageProps {
  update: ConfigUpdateDto;
  /** Why the last update did not go through. This and `lost` are kept by the
   * shell, so that leaving this page does not lose them. */
  trouble: Trouble | null;
  onTrouble(trouble: Trouble | null): void;
  lost: Lost | null;
  onLost(held: Held, lost: Lost): void;
  api: Api;
  waiter: TokenWaiter;
  /** Reads the hold and the files again; changes nothing on screen. */
  readAgain(): Promise<Held>;
  /**
   * Shows `held`. With no file left the shell leaves this page and says
   * `words`; `written` when files were updated; `failed` when `words` say why
   * an update did not go through.
   */
  onRead(held: Held, words: string, written: boolean, failed: boolean): void;
}

type Phase = { kind: "idle" } | { kind: "asking" } | { kind: "open" | "writing"; requestId: string };

/** Whether an update that did not go through left files written. */
const wroteSome = (what: Trouble) => what.kind === "unfinished" && what.why.left.length > 0;

function DiffLine({ line }: { line: string }) {
  if (line.startsWith("+")) return <ins>{line}</ins>;
  if (line.startsWith("-")) return <del>{line}</del>;
  return <span>{line}</span>;
}

function Card({ file, head, children }: { file: string; head: ReactNode; children?: ReactNode }) {
  return (
    <li className="update-file" aria-label={file}>
      <div className="update-head">
        <span className="update-name" data-file-text>
          {file}
        </span>
        {head}
      </div>
      {children}
    </li>
  );
}

function FileCard({ file, to, changed }: { file: ConfigUpdateFileDto; to: number; changed: boolean }) {
  return (
    <Card
      file={file.file}
      head={
        <>
          {changed && <span className="update-pill">Changed since shown</span>}
          <span className="update-versions">{`Version ${file.from} now · ${to} after`}</span>
        </>
      }
    >
      {file.notes.length > 0 && (
        <ul className="update-notes" aria-label={`Notes on ${file.file}`}>
          {file.notes.map((note, i) => (
            <li key={i}>
              <b>Note.</b> {noteWords(note)}
            </li>
          ))}
        </ul>
      )}
      <details open>
        <summary>
          Changes in <span data-file-text>{file.file}</span>
        </summary>
        <div className="update-diff" data-file-text>
          {file.diff.text.replace(/\n$/, "").split("\n").map((line, i) => (
            <DiffLine key={i} line={line} />
          ))}
        </div>
      </details>
    </Card>
  );
}

function heading({ files, blocked, noPath }: ConfigUpdateDto): string {
  if (blocked.length > 0) {
    return blocked.length === 1 ? "1 file needs you before the update" : `${blocked.length} files need you before the update`;
  }
  return files.length > 0 ? "This project's files need an update" : `${plural(noPath.length)} cannot be updated by the app`;
}

function Lead({ update }: { update: ConfigUpdateDto }) {
  const { files, blocked, noPath, partial } = update;
  const n = files.length;
  if (blocked.length > 0) {
    return (
      <div className="update-lead">
        <p>
          This project's config files were written for an earlier version of the app. They are updated together, so all of
          them wait until the files below are fixed.{" "}
          {partial ? "Some of this project's files are already updated. Nothing runs." : "Nothing has been changed, and nothing runs."}
        </p>
      </div>
    );
  }
  if (n === 0) {
    return (
      <div className="update-lead">
        <p>Nothing runs until {noPath.length === 1 ? "it is" : "they are"} rewritten by hand.</p>
      </div>
    );
  }
  return (
    <div className="update-lead">
      {partial && (
        <p>
          Some of this project's files are already updated.{" "}
          {n === 1
            ? "The 1 below is left. Nothing runs until you accept it."
            : `The ${n} below are left. Nothing runs until you accept them.`}
        </p>
      )}
      <p>
        {n === 1
          ? "1 config file was written for an earlier version of the app. Nothing runs, on its own or by hand, until you accept the update below."
          : `${n} config files were written for an earlier version of the app. Nothing runs, on its own or by hand, until you accept the update below. All ${n} files are updated together; if one cannot be written, the app puts the others back.`}
      </p>
      <p>
        {`This updates the ${n === 1 ? "file's" : "files'"} version. It does not approve anything new: whatever the updated ${n === 1 ? "file newly allows" : "files newly allow"} still waits for your review before anything runs.`}
      </p>
      <p>
        {`Comments in ${n === 1 ? "this file" : "these files"} (text after a #) are not kept. The changes show each one that goes.`}
      </p>
    </div>
  );
}

export function ConfigUpdatePage({
  update,
  trouble,
  onTrouble,
  lost,
  onLost,
  api,
  waiter,
  readAgain,
  onRead,
}: ConfigUpdatePageProps) {
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const [status, setStatus] = useState("");
  const title = useRef<HTMLHeadingElement>(null);
  const alert = useRef<HTMLDivElement>(null);
  const { files, blocked, noPath, to } = lost === null ? update : { ...update, files: [], blocked: [], noPath: [] };

  const words = lost === null ? heading(update) : "The app could not read the files";
  // At open, and when the page becomes another one: Return does nothing here.
  useEffect(() => title.current?.focus(), [words]);
  // A message takes focus from the heading: it is above the files.
  useEffect(() => {
    if (trouble !== null || lost !== null) alert.current?.focus();
  }, [trouble, lost]);

  const say = async (what: Trouble) => {
    const held = await readAgain();
    setPhase({ kind: "idle" });
    onTrouble(what);
    if (held.unread) return onLost(held, { trouble: what, updated: 0 });
    onRead(held, troubleWords(what, false), wroteSome(what), true);
  };

  const ask = async () => {
    if (phase.kind !== "idle") return;
    setPhase({ kind: "asking" });
    setStatus("");
    const asked = await askUpdate(api, waiter, update.shown);
    if ("kind" in asked) return say(asked);
    onTrouble(null);
    setPhase({ kind: "open", requestId: asked.requestId });
  };

  const keep = () => {
    waiter.clear();
    setPhase({ kind: "idle" });
    setStatus("Nothing changed. The project stays held.");
  };

  const accept = async () => {
    if (phase.kind !== "open") return;
    setPhase({ kind: "writing", requestId: phase.requestId });
    const done = await acceptUpdate(api, waiter, update.shown, phase.requestId);
    if ("kind" in done) return say(done);
    const held = await readAgain();
    const updated = done.files.length;
    setPhase({ kind: "idle" });
    onTrouble(null);
    if (held.unread) return onLost(held, { trouble: null, updated });
    const said = updatedWords(updated, held.hold.kind !== "clear");
    setStatus(said);
    onRead(held, said, true, false);
  };

  const check = async () => {
    if (phase.kind !== "idle") return;
    setPhase({ kind: "asking" });
    setStatus("");
    const held = await readAgain();
    setPhase({ kind: "idle" });
    if (held.unread) {
      return setStatus("The app could not read the files just now, so nothing was checked. Try again.");
    }
    if (lost !== null) {
      if (lost.trouble !== null) return onRead(held, troubleWords(lost.trouble, false), wroteSome(lost.trouble), true);
      const said = updatedWords(lost.updated, held.hold.kind !== "clear");
      setStatus(said);
      return onRead(held, said, true, false);
    }
    const same = JSON.stringify(held.update) === JSON.stringify(update);
    onTrouble(null);
    setStatus(same ? "Checked just now. Nothing has changed." : "Checked just now. The files are shown as they are now.");
    onRead(held, "Checked just now. No file waits for an update.", false, false);
  };

  const canUpdate = blocked.length === 0 && files.length > 0;
  const noted = files.filter((f) => f.notes.length > 0).length;
  const changed = trouble?.kind === "changed" ? trouble.files : [];
  const left = trouble?.kind === "unfinished" ? trouble.why.left : [];
  const filesTitle =
    blocked.length > 0
      ? `Waiting with them · ${plural(files.length)}`
      : left.length > 0
        ? `Still to update · ${plural(files.length)}`
        : `${plural(files.length)}${noted === 0 ? "" : ` · ${noted} with a note`}`;

  return (
    <section className="update-page" aria-labelledby="update-title">
      <h1 id="update-title" ref={title} className="page-title" tabIndex={-1}>
        {words}
      </h1>
      {(trouble !== null || lost !== null) && (
        <div
          ref={alert}
          className={trouble?.kind === "unfinished" ? "update-alert update-alert-failed" : "update-alert"}
          role="alert"
          tabIndex={-1}
        >
          {lost !== null
            ? `${lost.trouble === null ? `${plural(lost.updated)} updated.` : troubleWords(lost.trouble, false, true)} The app could not read how the files stand now.`
            : trouble !== null && troubleWords(trouble, true)}
        </div>
      )}
      {trouble?.kind === "unfinished" && left.length > 0 && (
        <>
          <h2 className="update-group">Not put back · {plural(left.length)}</h2>
          <ul className="update-files" aria-label="Not put back">
            {left.map((l) => (
              <Card
                key={l.file}
                file={l.file}
                head={
                  <span className="update-pill">
                    {l.why.kind === "saved-since" ? "Kept as saved" : `Left at version ${to}`}
                  </span>
                }
              >
                <p>{leftWords(l)}</p>
              </Card>
            ))}
          </ul>
          {lost === null && (
            <>
              <h2 className="update-group">What you can do</h2>
              <p>{whatToDo(trouble.why)}</p>
            </>
          )}
        </>
      )}
      {lost === null && <Lead update={update} />}
      {blocked.length > 0 && (
        <>
          <h2 className="update-group">Fix {blocked.length === 1 ? "this" : "these"} first</h2>
          <ul className="update-files" aria-label="Fix first">
            {blocked.map((b) => (
              <Card key={b.file} file={b.file} head={<span className="update-pill">Needs you</span>}>
                <p>{blockedWords(b)}</p>
              </Card>
            ))}
          </ul>
        </>
      )}
      {files.length > 0 && (
        <>
          <h2 className="update-group">{filesTitle}</h2>
          <ul className="update-files" aria-label="Files">
            {files.map((f) => (
              <FileCard key={f.file} file={f} to={to} changed={changed.includes(f.file)} />
            ))}
          </ul>
        </>
      )}
      {noPath.length > 0 && (
        <>
          {(canUpdate || blocked.length > 0) && (
            <h2 className="update-group">
              The app cannot update {noPath.length === 1 ? "this file" : "these files"}
            </h2>
          )}
          <ul className="update-files" aria-label="Cannot be updated">
            {noPath.map((n) => (
              <Card
                key={n.file}
                file={n.file}
                head={<span className="update-pill update-pill-err">{`Version ${n.from} · too old`}</span>}
              >
                <p>{noPathWords(n.file, n.from, to, files.length + blocked.length === 0)}</p>
              </Card>
            ))}
          </ul>
        </>
      )}
      <p className="hold-note" role="status">
        {status}
      </p>
      <div className="update-foot">
        <span className="update-foot-words">
          {canUpdate
            ? "Leaving this page changes nothing. The project stays held."
            : lost !== null
              ? "Checking changes nothing."
              : `Fix the ${blocked.length + noPath.length === 1 ? "file" : "files"}, then check again. Checking changes nothing.`}
        </span>
        {canUpdate ? (
          <button type="button" className="button-secondary" aria-haspopup="dialog" onClick={() => void ask()}>
            Update {plural(files.length)}…
          </button>
        ) : (
          <button type="button" className="button-secondary" onClick={() => void check()}>
            Check again
          </button>
        )}
      </div>
      {(phase.kind === "open" || phase.kind === "writing") && (
        <UpdateDialog
          files={files.map((f) => f.file)}
          notPart={noPath.map((n) => n.file)}
          writing={phase.kind === "writing"}
          onKeep={keep}
          onUpdate={() => void accept()}
        />
      )}
    </section>
  );
}
