// Story 5.17 (EXPERIENCE "Drop folder", "Reference files", "Saved links"):
// what the seat works from. The inbox: drop folders, whose files are loaded
// once. Reference files: copies the app keeps until they are taken off the
// list, and after. Saved links, each with its host in words: an address is
// text, never a link out of the app. Tasks and memory notes have no content
// of their own yet.
import { useEffect, useRef, useState } from "react";
import type { Api } from "../api/client";
import type { DropSourceDto } from "../api/generated/DropSourceDto";
import type { KeptFileDto } from "../api/generated/KeptFileDto";
import type { PastedLinksDto } from "../api/generated/PastedLinksDto";
import type { PasteLinksBody } from "../api/generated/PasteLinksBody";
import type { ReferenceFileDto } from "../api/generated/ReferenceFileDto";
import type { SeatAccessDto } from "../api/generated/SeatAccessDto";
import type { SeatChangeDto } from "../api/generated/SeatChangeDto";
import type { SeatLinkDto } from "../api/generated/SeatLinkDto";
import { errorWords, readable } from "./models";
import { Section } from "./Section";

/** What the server takes of one file. */
const LARGEST_FILE = 32 * 1024 * 1024;

const CANNOT_OPEN = "Cannot be opened (readers open named hosts on the web's usual ports)";

/** The files waiting in each drop folder: null when that cannot be read. */
export type DropCounts = Record<string, number | null>;

function policyWords(cleanup: string): string {
  switch (cleanup) {
    case "delete":
      return "Files are deleted after a load.";
    case "keep":
      return "Files are left where they are after a load.";
    default:
      return "Files are moved to the archive after a load.";
  }
}

function waitingWords(count: number | null | undefined): string {
  if (count === undefined) return "Reading…";
  if (count === null) return "Files waiting: not readable";
  return count === 1 ? "1 file waiting" : `${count} files waiting`;
}

export function sizeWords(bytes: number): string {
  if (bytes < 1024) return bytes === 1 ? "1 byte" : `${bytes} bytes`;
  const kb = Math.round(bytes / 1024);
  return kb < 1024 ? `${kb} KB` : `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function InboxList({ name, drops, counts }: { name: string; drops: DropSourceDto[]; counts: DropCounts }) {
  if (drops.length === 0) return <p className="sheet-note">{`${name} has no drop folder.`}</p>;
  return (
    <ul className="sheet-drops" aria-label="Drop folders">
      {drops.map((source) => (
        <li key={source.id}>
          <span className="sheet-drop-name">{source.name}</span>
          <span className="sheet-drop-count">{waitingWords(counts[source.id])}</span>
          <span className="sheet-drop-policy">{policyWords(source.cleanup)}</span>
        </li>
      ))}
    </ul>
  );
}

export function LaterSections() {
  return (
    <>
      <Section name="Tasks" group="context">
        <p className="sheet-note">No tasks here yet. A seat's tasks will show here once seats keep them.</p>
      </Section>
      <Section name="Memory notes" group="context">
        <p className="sheet-note">No memory notes yet. A seat's notes will show here once seats keep them.</p>
      </Section>
    </>
  );
}

/** All of Context for a seat whose card cannot be read, or that is a person's. */
export function InboxOnly(props: { name: string; drops: DropSourceDto[]; counts: DropCounts }) {
  return (
    <>
      <Section name="Knowledge & inbox" group="context">
        <InboxList {...props} />
      </Section>
      <LaterSections />
    </>
  );
}

export interface KnowledgeSectionProps {
  api: Api;
  access: SeatAccessDto;
  drops: DropSourceDto[];
  counts: DropCounts;
  onDropped(source: string): void;
  /** Sends one change; whether it was saved at once. */
  onAsk(change: SeatChangeDto, action?: string): Promise<boolean>;
}

export function KnowledgeSection({ api, access, drops, counts, onDropped, onAsk }: KnowledgeSectionProps) {
  const { card, seatName, seat } = access;
  const empty = drops.length === 0 && card.references.length === 0 && card.links.length === 0;
  const allow = (host: string) => void onAsk({ kind: "host", host, on: true }, `Allow ${host}`);
  return (
    <Section
      name="Knowledge & inbox"
      group="context"
      summary={empty ? `${seatName} has no drop folder · No reference files · No saved links` : null}
    >
      <h4 className="sheet-field-label card-part">Inbox · processed once</h4>
      <InboxList name={seatName} drops={drops} counts={counts} />
      {drops.length > 0 && (
        <PasteLinks api={api} seat={seat} drops={drops} hosts={access.hosts} onDropped={onDropped} onAllow={allow} />
      )}
      <h4 className="sheet-field-label card-part">Reference · kept</h4>
      <References api={api} seat={seat} files={card.references} onAsk={onAsk} />
      <h4 className="sheet-field-label card-part">Saved links</h4>
      <Links links={card.links} onAsk={onAsk} onAllow={allow} />
    </Section>
  );
}

function PasteLinks({
  api,
  seat,
  drops,
  hosts,
  onDropped,
  onAllow,
}: {
  api: Api;
  seat: string;
  drops: DropSourceDto[];
  hosts: string[];
  onDropped(source: string): void;
  onAllow(host: string): void;
}) {
  const [open, setOpen] = useState(false);
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<PastedLinksDto | null>(null);
  const button = useRef<HTMLButtonElement>(null);

  const put = async (source: string) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    const body: PasteLinksBody = { source, text };
    const answer = await readable(api.post<PastedLinksDto>(`/api/v1/seats/${encodeURIComponent(seat)}/links`, body));
    setBusy(false);
    if (!answer.ok) {
      setError(errorWords(answer.error));
      return;
    }
    setDone(answer.data);
    setText("");
    setOpen(false);
    button.current?.focus();
    onDropped(source);
  };

  const barred = done?.notAllowed.filter((h) => !hosts.includes(h)) ?? [];
  return (
    <>
      <button
        ref={button}
        type="button"
        className="button-secondary model-alone"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        Paste links…
      </button>
      {open && (
        <div className="card-form">
          <label className="sheet-field">
            <span className="sheet-field-label">Links, one a line</span>
            <textarea
              className="sheet-input"
              rows={4}
              spellCheck={false}
              autoFocus
              value={text}
              onChange={(event) => setText(event.target.value)}
            />
          </label>
          <div className="model-line">
            {drops.map((source) => (
              <button
                key={source.id}
                type="button"
                className="button-secondary"
                disabled={text.trim() === ""}
                aria-disabled={busy || undefined}
                onClick={() => void put(source.id)}
              >
                {`Put in ${source.name}`}
              </button>
            ))}
          </div>
        </div>
      )}
      <div role="status">
        {done !== null && (
          <p className="sheet-note">
            {`${done.links === 1 ? "1 link" : `${done.links} links`} saved as ${done.file} in the drop folder.`}
          </p>
        )}
        {barred.length > 0 && <p className="model-warning">{`Host not allowed: ${barred.join(", ")}`}</p>}
        {done !== null && done.cannotOpen.length > 0 && (
          <p className="model-warning">{`${CANNOT_OPEN}: ${done.cannotOpen.join(", ")}`}</p>
        )}
      </div>
      {barred.length > 0 && (
        <div className="model-line">
          {barred.map((host) => (
            <button
              key={host}
              type="button"
              className="button-secondary"
              onClick={() => {
                // This button goes away once the host is allowed.
                button.current?.focus();
                onAllow(host);
              }}
            >
              {`Allow ${host}…`}
            </button>
          ))}
        </div>
      )}
      {error !== null && (
        <p className="sheet-error" role="alert">
          {error}
        </p>
      )}
    </>
  );
}

function References({
  api,
  seat,
  files,
  onAsk,
}: {
  api: Api;
  seat: string;
  files: ReferenceFileDto[];
  onAsk: KnowledgeSectionProps["onAsk"];
}) {
  const [asked, setAsked] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);

  const add = async (file: File) => {
    setError(null);
    if (file.size > LARGEST_FILE) {
      setError(`${file.name} is larger than 32 MB, the most a reference file can be. Nothing was saved.`);
      return;
    }
    setBusy(true);
    const path = `/api/v1/seats/${encodeURIComponent(seat)}/reference/${encodeURIComponent(file.name)}`;
    const answer = await readable(api.post<KeptFileDto>(path, file));
    if (answer.ok) await onAsk({ kind: "reference", file: answer.data.file, on: true });
    else setError(errorWords(answer.error));
    setBusy(false);
  };

  return (
    <>
      {files.length === 0 && <p className="sheet-note">No reference files.</p>}
      <ul className="card-rows" aria-label="Reference files">
        {files.map(({ file, note, size }) => (
          <li key={file} className="card-row" aria-label={file}>
            <div className="model-line">
              <span className="model-name">{file}</span>
              <span className="sheet-hint">{size === null ? "Its copy is not on this Mac" : sizeWords(size)}</span>
              {size !== null && <span className="model-chip">Kept</span>}
              <button
                type="button"
                className="card-text-button"
                aria-label={`Remove ${file}`}
                aria-expanded={asked === file}
                onClick={() => setAsked(asked === file ? null : file)}
              >
                Remove
              </button>
            </div>
            {note !== null && <span className="sheet-hint">{note}</span>}
            {asked === file && (
              <div className="card-form">
                <p className="sheet-note">
                  The seat reads it no more. The app keeps its copy, so you can add it back.
                </p>
                <div className="model-line">
                  <button
                    type="button"
                    className="button-secondary"
                    autoFocus
                    onClick={(event) => {
                      event.currentTarget.closest("li")?.querySelector("button")?.focus();
                      setAsked(null);
                    }}
                  >
                    Keep it on the list
                  </button>
                  <button
                    type="button"
                    className="button-secondary"
                    onClick={() => {
                      setAsked(null);
                      input.current?.focus();
                      void onAsk({ kind: "reference", file, on: false });
                    }}
                  >
                    Take it off the list
                  </button>
                </div>
              </div>
            )}
          </li>
        ))}
      </ul>
      <label className="card-file">
        <input
          ref={input}
          type="file"
          aria-disabled={busy || undefined}
          onChange={(event) => {
            const file = event.target.files?.[0];
            if (file !== undefined && !busy) void add(file);
            // The same file can be picked again.
            event.target.value = "";
          }}
        />
        Add file…
      </label>
      {error !== null && (
        <p className="sheet-error" role="alert">
          {error}
        </p>
      )}
    </>
  );
}

function Links({
  links,
  onAsk,
  onAllow,
}: {
  links: SeatLinkDto[];
  onAsk: KnowledgeSectionProps["onAsk"];
  onAllow(host: string): void;
}) {
  const [adding, setAdding] = useState(false);
  const [title, setTitle] = useState("");
  const [url, setUrl] = useState("");
  const [group, setGroup] = useState("");
  const [missing, setMissing] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  /** How many links there were when this one was sent. */
  const sent = useRef<number | null>(null);

  const typed = url.trim();
  const close = () => {
    sent.current = null;
    setAdding(false);
    setTitle("");
    setUrl("");
    setGroup("");
    button.current?.focus();
  };
  const after = useRef(close);
  after.current = close;
  // One more link than when it was sent: it was saved after its confirmation.
  const count = links.length;
  useEffect(() => {
    if (sent.current !== null && count > sent.current) after.current();
  }, [count]);

  const save = async () => {
    const lacks = title.trim() === "" || typed === "";
    setMissing(lacks);
    if (lacks) return;
    sent.current = count;
    const inGroup = group.trim();
    const change: SeatChangeDto = { kind: "add-link", title: title.trim(), url: typed };
    if (await onAsk(inGroup === "" ? change : { ...change, group: inGroup }, "Save link")) after.current();
  };

  const groups = [...new Set(links.map((l) => l.group))];
  const field = (name: string, value: string, set: (v: string) => void, first = false) => (
    <label className="sheet-field">
      <span className="sheet-field-label">{name}</span>
      <input
        className="sheet-input"
        type="text"
        autoComplete="off"
        autoFocus={first}
        value={value}
        onChange={(event) => {
          setMissing(false);
          set(event.target.value);
        }}
        onKeyDown={(event) => {
          if (event.key !== "Enter") return;
          event.preventDefault();
          void save();
        }}
      />
    </label>
  );

  return (
    <>
      {links.length === 0 && <p className="sheet-note">No saved links.</p>}
      {groups.map((name) => (
        <div key={name ?? ""} className="tool-group">
          {(name !== null || groups.length > 1) && <span className="sheet-hint">{name ?? "No group"}</span>}
          <ul className="card-rows" aria-label={name ?? "Links with no group"}>
            {links
              .filter((l) => l.group === name)
              .map((link) => (
                <li key={link.url} className="card-row" aria-label={link.title}>
                  <div className="model-line">
                    <span className="model-name">{link.title}</span>
                    <span className="sheet-hint" title={link.url}>
                      {link.host}
                    </span>
                    {!link.allowed && (
                      <span className="model-warning">{link.canAllow ? "Host not allowed" : CANNOT_OPEN}</span>
                    )}
                    {!link.allowed && link.canAllow && (
                      <button
                        type="button"
                        className="button-secondary"
                        onClick={() => {
                          // This button goes away once the host is allowed.
                          button.current?.focus();
                          onAllow(link.host);
                        }}
                      >
                        {`Allow ${link.host}…`}
                      </button>
                    )}
                    <button
                      type="button"
                      className="card-text-button"
                      aria-label={`Remove ${link.title}`}
                      onClick={() => {
                        button.current?.focus();
                        void onAsk({ kind: "remove-link", url: link.url });
                      }}
                    >
                      Remove
                    </button>
                  </div>
                </li>
              ))}
          </ul>
        </div>
      ))}
      <button
        ref={button}
        type="button"
        className="button-secondary model-alone"
        aria-expanded={adding}
        onClick={() => {
          setMissing(false);
          setAdding(!adding);
        }}
      >
        Add link…
      </button>
      {adding && (
        <div className="card-form">
          {field("Title", title, setTitle, true)}
          {field("Address", url, setUrl)}
          {field("Group", group, setGroup)}
          <button type="button" className="button-secondary model-alone" onClick={() => void save()}>
            Save link
          </button>
          {missing && (
            <p className="sheet-error" role="alert">
              A link needs a title and an address.
            </p>
          )}
        </div>
      )}
    </>
  );
}
