# Config schema

What `agentic validate` reads in a project folder, and what it accepts. Every
problem is printed as `file:line: message` with a `fix:` line; errors make the
command exit 1, warnings never do. Every YAML file (and a seat's frontmatter)
starts with `schema_version: 2`. Ids are kebab-case and equal the file or
folder name. Unknown keys are errors with a "did you mean" suggestion. YAML
comments are warnings, because the app does not keep them when it saves a
file: put notes in `description:` fields instead. Secret-looking values are
errors: keys live in the Keychain and a file names an Account.

This page covers the seat anatomy, skills, Accounts and Sources (story 1.12).
The other files (`company.yaml`, `tools.yaml`, `models/prices.yaml`,
`models/capabilities.yaml`, workflows, tables, schemas, dashboards) are read
as the field list in the story 1.4 plan records.

## The project id and the runtime folder (story 1.13)

`company.yaml` may hold `project_id: <id>` directly after `schema_version`:
the project's id (a lowercase UUIDv7). You never write it yourself: the app
inserts that one line on the project's first open and leaves every other byte
of the file as it was. The project's runtime state (its database, lock,
backups, logs and reference files) lives outside the project, in
`~/Library/Application Support/agentic-manager-projects/<project-id>/`; the
only runtime file in the project is `.agentic-open`, which says which Mac has
it open and which a project's `.gitignore` should list. A `project_id` that
is not a project id is an error. A template or fixture carries none:
`agentic validate --template` (what `just check` runs over `templates/` and
`fixtures/`) refuses one, naming the line.

`agentic validate` on a project never writes an id. It checks reference files
(`knowledge`, below) against the project's runtime folder on this Mac, and
skips that check when the project has none here yet. With `--template` it
checks them against the folder's `runtime-seed/knowledge/<seat-id>/` (or
`runtime-seed/knowledge/team-<team-id>/`), where templates ship their seed
files.

## Accounts: `models/accounts.yaml`

```yaml
schema_version: 2
accounts:
  - id: search
    provider: tavily
    secret_ref: search
  - id: crawl
    provider: firecrawl
    base_url: https://crawl.example.org
```

| Field | Required | Meaning |
|---|---|---|
| `id` | yes | kebab-case; `local-lmstudio` and `local-ollama` are reserved and always exist |
| `provider` | yes | decides the Account's kind (below) |
| `name`, `description` | no | text |
| `base_url` | for `openai-compatible`, `searxng-remote`, `firecrawl` | `https://…`, or `http://` only to `127.0.0.1` or `localhost`; never a user name or password. For `openai-compatible` only two forms are accepted, the same as on the Account card in Models & Costs: `https://<host>[/path]` (a DNS name, port 443; no IP address, no other port) or `http://127.0.0.1:<port>[/path]` (an explicit port; not `localhost`), with no query or fragment |
| `secret_ref` | for a model Account with a key | the Keychain entry that holds the key, always the Account's own id; never the key. A model Account's entry without it is keyless (story 2.10): only an `openai-compatible` Account at `http://127.0.0.1:<port>`, added with no key, or confirmed with none (**Confirm…**), on the Account card in Models & Costs; its calls carry no credential and no Keychain entry is read for it. Its entry must agree with its confirmation: a keyed one with `secret_ref: <id>`, a keyless one with no `secret_ref`, or nothing is called |

| Kind | Providers |
|---|---|
| model | `anthropic`, `openai`, `openai-compatible` |
| search | `brave`, `tavily`, `exa`, `serper`, `searxng-remote` |
| crawl service | `firecrawl` (any Firecrawl-compatible endpoint) |

A seat's `model` and `fallback` name model Accounts; `tools.yaml`
`search.provider` is `builtin` or a search Account.

The Accounts file may also hold a top-level `local_windows` map (story
4.20, AD-31): the window, in tokens, that a built-in local Account's model
that is not loaded is loaded at. It is not an Account entry, so the
reserved ids stay refused as entries.

```yaml
local_windows:
  local-ollama: 65536
```

Its one key is `local-ollama`, its value a whole number from 1 to
16,777,216; anything else is an Error at its line. `local-lmstudio` is
refused too: LM Studio's context window is set in LM Studio itself. It
applies only when the app loads a model itself: a `local-ollama` model that
is not loaded is loaded at this value (32,768 when unset), capped at the
model's maximum from Ollama's `/api/show`, or at 4,096 when Ollama gives no
maximum; the call then sends the window Ollama reports as `num_ctx`. A model
that is already loaded is checked and sent at its loaded window, whatever
this map says. A `local-ollama` call with no checked window is refused, never sent; `agentic accounts test local-ollama` reads the window the same way first. Raising a value
is not privilege-widening (owner, 2026-12-04).

## Model facts: `models/capabilities.yaml` (ticket 11)

One entry per `provider` and `model`; every field but those two is optional.
`templates/capabilities.yaml` ships the defaults; a project entry overrides
the shipped one field by field.

| Field | Meaning |
|---|---|
| `output_limit_field` | `max_tokens` (default) or `max_completion_tokens`: the request key that carries the output limit. An `openai` Account's adapter retries once with the other key on an HTTP 400 naming the key it sent. Not privilege-widening (AD-15) |
| `context_window` | The model's context window in tokens (1 to 100,000,000). Story 3.10: for a model on `local-lmstudio` (`provider: lmstudio`) or `local-ollama` (`provider: ollama`) it is the fourth source of the window a call is checked against, after the loaded window, a load on demand and the server's per-model maximum: used only when the model could not be loaded and the server reports no maximum, always capped at 4,096, with a warning in the journal and the run log. A loaded window that differs from it warns ("a mismatch warns", AD-31). With the server not answering and no `context_window`, the call is refused (the fallback, or a Failure item) |

## Prices and rates: `models/prices.yaml` (story 3.7)

```yaml
schema_version: 2
updated: 2026-11-25
models:
  - provider: anthropic
    model: example-large
    input_usd_per_mtok: 3.0
    output_usd_per_mtok: 15.0
services:
  - id: crawl-credits
    unit: credit
    usd_per_unit: 0.001
rates:
  - currency: EUR
    per_usd: 0.92
```

| Field | Required | Meaning |
|---|---|---|
| `updated` | no, but a warning without it once the file prices a model or a service | the date the prices and rates were checked, `YYYY-MM-DD`; `agentic status` names it, or says "prices date not given" |
| `models` | no | one price per (provider, model): USD per million input and output tokens, from 0 up |
| `services` | no | a paid service's USD per unit (story 12.25): `id` is the Account's id, `unit` what the service counts in (`credit`, `page`), `usd_per_unit` from 0 up, with at most six decimal places (a finer price is an error, never rounded). One entry per service: a repeat is an error. A Source whose `account` has no entry here is refused before any request; a service on this Mac costs nothing and needs none |
| `rates` | no | the company currency's rate: `currency` (three capitals, as in `company.yaml`) and `per_usd`, how many units of it one USD buys, above 0. One entry per currency; never `USD` (prices are USD already) |

Each bad `rates` entry is an error at its line, with its fix, and is not
loaded: a code that is not three capitals, a `per_usd` that is missing, 0,
negative or not a number, a currency listed twice (at the second), a `USD`
entry or an unknown key.

How a run uses the file (AD-9, AD-16): `agentic run` reads it once, from the
snapshot the run pins, and the file's sha256 is each ledger entry's rate
snapshot id (`none` without a file). A call on this Mac (a reserved local
Account, or an Account whose `base_url` is `http://127.0.0.1:<port>`) costs 0
whatever the file says: where the server is decides, never the provider's
name. Every other call is priced under its Account's provider and its model;
a model the file does not price, a company currency other than USD with no
`rates` entry, or an error in this Mac's Accounts file (such as an id listed
twice) refuses the run before anything is written, naming the fix. A model
priced twice is an error at the second entry. A USD company needs no
rate. Each call is reserved before it is made from its request's counted
prompt tokens (UTF-8 bytes / 3, rounded up) and its `max_tokens`, and settled
from the provider's usage at the reserved terms (or at the reservation when
the provider gives no usage, or only part of it, or a count that is not a
whole number from 0 up), in USD and the company currency, each rounded up to the
micro-unit. Cached prompt tokens are priced at the full input price and
reasoning tokens as output. Each reservation is also checked against every
spend cap set (story 4.2): `company.yaml` `budget.per_week`, a workflow's
`caps` (`per_run`, `scheduled_per_run`, `per_week`, `per_month`) and a seat's
`budget`. A call that would pass one is not made, and its step waits on a
Budget ask. A seat's `scheduled_per_run` holds a run nobody started by hand;
with `per_run` set too, the lower one counts. A seat with `on_breach: stop`
gets no ask at its own caps: its step fails with a Failure item (story 5.9);
every other cap still asks.

`templates/prices.yaml` is the shipped starting copy (the providers'
published prices, with its `updated:` date and its sources in comments); it
is never read under a project's own file. A project written by hand needs its
own `models/prices.yaml` to use a cloud model: copy `templates/prices.yaml` to
it, check that it prices the model, and add a `rates` entry when the company
currency is not USD (the shipped file has none). In a project already confirmed
on this Mac, the added prices wait for a Reload like any other outside change.
Without the file, a run or an Account probe on a cloud model is refused, saying
that the file is missing; a project that uses only models on this Mac needs
none. The sample company's
`models/prices.yaml` prices its cloud fallback models and carries its INR
rate.

## Seats: `seats/<id>.md`

YAML frontmatter between two `---` lines, then the seat's instructions in
Markdown.

```yaml
---
schema_version: 2
name: Example
role: Researcher
team: core
goal: Keep the reading list current.
backstory: Has followed the field for years.
avatar:
  tint: sage
model:
  account: local-lmstudio
  model: example-local
capabilities:
  web_search:
    on: true
    provider: builtin
  tables:
    on: true
  write_documents:
    on: true
folders:
  - id: work
    path: files/work
    include: ["**/*.txt"]
text_fallback: true
skills: [brief]
knowledge:
  - file: guide.md
    note: How the list is laid out.
links:
  - title: Home
    url: https://example.org/
    group: Sites
allowed_hosts:
  - example.org
  - "*.docs.example.org"
tools: [write_document]
---
Find new items and add them to the list.
```

| Field | Required | Meaning |
|---|---|---|
| `name`, `role` | yes | text |
| `team` | yes | a team id from `company.yaml` |
| `description` | no | text |
| `reports_to` | no | a seat id; no loops |
| `goal` | no | plain text, at most 500 characters |
| `backstory` | no | plain text, at most 2,000 characters |
| `avatar.tint` | no | `slate`, `steel`, `sage`, `stone`, `plum` or `clay` |
| `model`, `fallback` | no | `{ account, model }`; the account is a model Account |
| `capabilities` | no | below |
| `folders` | no | linked folders, below |
| `text_fallback` | no | `true` serves text-readable files (txt, md, csv, tsv, json, a PDF's text) as text to a model that cannot read them natively; default `false` |
| `skills` | no | ids of folders under `skills/` |
| `knowledge` | no | `{ file, note? }`: reference files in the runtime folder's `knowledge/<seat-id>/` (a template's `runtime-seed/knowledge/<seat-id>/`); `file` is relative, without `..`; a file missing there is a warning, because the runtime folder does not travel with the project |
| `links` | no | `{ title, url, group? }`: `url` is http or https; a link the seat's `allowed_hosts` does not admit is a warning |
| `allowed_hosts` | no | host patterns this seat's tools, readers, link lists and Sources may reach, below |
| `tools` | no | built-in tools of no capability (`draft_message`, `propose_change`) and MCP tools as `<server-id>/<tool-name>`; `read_skill_file` comes with an attached skill and is an error when listed without one |
| `tool_limits` | no | `{ id, max_uses_per_step }`: how often one step of this seat may call a built-in tool, 0 to 10,000, below |
| `budget` | no | `{ per_run, scheduled_per_run, per_week, per_month }` in the company currency, and `on_breach`: `ask` (default) or `stop` |

`tool_limits` wins over the project's `builtin:` list in `tools.yaml` (the
same two keys), which wins over the tool's own default. The call past the
limit is refused, the model is told, and the audit log has it. An edit that
raises the limit in force for a seat, also by taking a lower one out, needs
the two-step confirmation. MCP tools are not set here.

```yaml
tool_limits:
  - id: web_search
    max_uses_per_step: 3
```

### Capabilities

Each entry is `{ on: true | false, provider: builtin | <account-id> }`;
`on` is required in an entry and `provider` defaults to `builtin`. A
capability the file does not mention takes its default: `folder_access` is on,
every other one is off. The old key `documents` is read as `folder_access`;
writing both is an error.

| Capability | Grants | Provider |
|---|---|---|
| `web_search` | `web_search` | `builtin` (Local search) or a search Account |
| `browse` | `read_website`, `read_url`, `arxiv` | `builtin` or a crawl-service Account |
| `crawl` | no tool; the seat may own crawler Sources | `builtin` or a crawl-service Account |
| `folder_access` | `list_files`, `read_file`, `search_knowledge`; `write_file` only while a folder is `read_write` | `builtin` |
| `files` | `workspace_read`, `workspace_write` | `builtin` |
| `tables` | `table_read`, `table_write` | `builtin` |
| `write_documents` | `write_document` | `builtin` |
| `memory` | `remember` | `builtin` |
| `handoff_ask` | `ask_seat` | `builtin` |
| `calculate` | `calculate`, `stats`, `query_table` | `builtin` |

A seat's grants are this expansion, plus `read_skill_file` when it has a
skill attached, plus the built-in tools of no capability and the MCP tools
it lists in `tools:`. Listing a built-in tool whose capability is off is an
error ("switch on browse"; `write_document` comes only from
`write_documents`, so naming it in `tools:` grants nothing), as is `write_file` without a `read_write` folder,
and a provider Account of the wrong kind. A skill adds no other grant.

### Allowed hosts (story 1.14, AD-48)

The hosts a seat may reach are its own `allowed_hosts`; a seat without the
key reaches none. Each entry is a host pattern:

- an exact host name, such as `docs.example.org`: ASCII letters, digits and
  hyphens in labels of 1 to 63 characters (no hyphen at either end), at
  least two labels, 253 characters at most; an internationalised name is
  written in its `xn--` form; uppercase is read as lowercase;
- or `*.` and a domain of at least two labels, such as `*.example.org`,
  which matches every subdomain at any depth (`a.example.org`,
  `a.b.example.org`) but not `example.org` itself.

A pattern admits `https` on port 443 and `http` on port 80 only. A scheme, a
port, a path, an IP address, `localhost`, non-ASCII text and any other `*`
are errors at their line ("write the host only, e.g. x.org"). An Account's
endpoint is never on a seat's list: model, search and crawl-service calls go
only to their Account's own endpoint. Adding a pattern the seat's patterns
do not already cover asks for the app's two-step confirmation.

`tools.yaml` no longer holds `egress_hosts` (the one list every seat used
before schema_version 2); a schema_version 2 `tools.yaml` that still holds it
is an error. Moving a schema_version 1 project forward is one migration the
app offers as a diff and writes only when you accept it: it copies each valid
`egress_hosts` entry into the `allowed_hosts` of every seat that can fetch
(`web_search`, `browse` or `crawl` on, or the owner of any Source) and of no
other seat, drops and lists each entry that is not a host pattern (an IP
address, a port), removes the key and sets every file to schema_version 2.

### Linked folders

`{ id, path, access?, include?, exclude? }`. `id` is kebab-case and unique in
the seat. `access` is `read` (default) or `read_write`. `include` and
`exclude` are path globs (`*` within a folder, `**` across folders), matched
ignoring case against the path relative to the linked folder, and must
compile.

`path` is relative to the project folder, or to your home folder when it
starts with `~/`. It is judged as written (its `..` steps resolved by text)
and, when it exists, where it really lands with links followed. Refused, as
an error at the `path` line with the fix:

- an absolute path, `/`, `~` itself, and any path with a `.agentic` part (in
  any letter case: an older app's in-project runtime folder);
- `~/Library` and everything in it, except a folder at or below a
  cloud-storage provider's folder (`~/Library/CloudStorage/<provider>/…`:
  OneDrive, Google Drive, Dropbox and other File Provider apps) or below
  iCloud Drive (`~/Library/Mobile Documents/com~apple~CloudDocs/…`);
  `~/Library/CloudStorage` itself, every other `Mobile Documents` container
  (Pages, Numbers, Keynote), the app's data folder and its runtime folders
  stay refused;
- the project folder itself and any folder that holds it; a folder that is,
  holds or lies inside another recent project's root;
- inside the project: a path with a config name in it (`models`, `seats`,
  `skills`, `workflows`, `tables`, `schemas`, `dashboards`, `sources`,
  `company.yaml`, `tools.yaml`, `.agentic`, `runtime-seed`, `.agentic-open`,
  `.git`, in any letter case), and a folder whose contents hold an entry with
  one of those names (the app reads names only, follows no link, and refuses
  in words when it cannot read a folder or finds more than 100,000 entries);
  a project subfolder is linked read-only;
- `access: read_write` for any folder inside a project (any folder with
  `company.yaml` in it or above it).

A path that does not exist yet is a warning; one that names a file is an
error.

## Skills: `skills/<id>/`

An Agent Skills folder: instructions. A seat's first skill also lets the seat
read its skills' own files (`read_skill_file`).

```text
skills/brief/
  SKILL.md
  references/
    style.md
```

`SKILL.md` frontmatter (no `schema_version`):

| Field | Required | Meaning |
|---|---|---|
| `name` | yes | equal to the folder name |
| `description` | yes | text |
| `license` | no | text |
| `metadata` | no | `key: value` text pairs |
| `allowed-tools` | no | a list, or words separated by spaces or commas; kept as "asks for" only and never granted |

The body after the frontmatter is at most 64 KB. `references/` holds at
most 20 files, each `md`, `txt`, `csv`, `json`, `yaml` or `yml` and at most
256 KB, with no folders inside. Anything else in a skill folder is an error:
a `scripts/` folder, any other file or folder (hidden ones included; only
`.DS_Store` is skipped), a link, or a file with an executable bit. Every skill file counts in the snapshot hash and is checked
for secret-looking values (yaml, yml and json references by key name too);
SKILL.md's frontmatter and yaml references are checked for comments.

## Sources: `sources/<id>.yaml`

A configured connector instance.

```yaml
schema_version: 2
name: Documentation pages
type: crawler
owner_seat: example
account: crawl
scope:
  seeds: [https://example.org/docs/]
  include: ["/docs/**"]
  exclude: ["/docs/old/**"]
  allowed_hosts: [example.org]
  max_depth: 2
trigger:
  schedule:
    cron: "0 6 * * 1"
limits:
  max_items_per_load: 100
  max_bytes_per_load: 10000000
  max_loads_per_day: 4
  max_spend_per_load: 0.5
  rate_per_host: 2
output:
  table: pages
  key: ref
  mapping:
    ref: url
    title: title
render: true
terms_checked: 2026-11-01
```

| Field | Required | Meaning |
|---|---|---|
| `type` | yes | `web-search`, `http-reader`, `crawler`, `api`, `feed`, `local-repository`, `knowledge`, `database`, `mcp` or `action` |
| `owner_seat` | yes | an existing seat; its allow-list, budget and Agent card apply; a crawler's owner must have `crawl` on |
| `account` | no | crawler and http-reader take a crawl-service Account, web-search a search Account, api any Account, the other types none; no type needs one |
| `name`, `description` | no | text |
| `scope.seeds`, `scope.url` | no | http or https URLs |
| `scope.include`, `scope.exclude` | no | URL-path globs that must compile, matched keeping case |
| `scope.allowed_hosts` | no | host patterns (as a seat's `allowed_hosts`) |
| `scope.max_depth` | no | 0 to 10 |
| `trigger` | no | `schedule: { cron, timezone?, catch_up? }`; an `event:` is an error on a Source |
| `limits.max_items_per_load` | no | 1 to 10,000 |
| `limits.max_bytes_per_load` | no | 1 byte to 1 GB (1,000,000,000 bytes) |
| `limits.max_loads_per_day` | no | 1 to 96 |
| `limits.max_spend_per_load` | no | the most one load may spend on a paid service, from 0, in the company currency (story 12.25). A page that would pass it is not asked for: the load ends with a Budget ask and this Source's schedule is paused. It is raised only here, never once from the ask |
| `limits.rate_per_host` | no | seconds between requests to one host, at least 1 |
| `output` | yes | exactly one of `table` (with `key` and `mapping: { <column>: <source field> }`, every column in that table), `records: true`, or `knowledge: seat` / `team` |
| `render` | no | `true` only on http-reader and crawler |
| `terms_checked` | website types | the date (`YYYY-MM-DD`) you checked that the site's terms allow automated access; on http-reader, crawler and feed Sources a missing or empty one is a warning |

A seed or `url` host the owner seat's `allowed_hosts` does not admit, and a
scope host pattern its patterns do not cover, are warnings naming the seat
file: the app asks before it adds a host.

### Loading an http-reader Source

`agentic sources load <id>` asks for `scope.url`, then each of
`scope.seeds`, one after another, and writes the rows into the output
table. `agentic sources test <id>` reads the first of these pages as a load
does and stores nothing.

- A page is asked for only when the owner seat's `allowed_hosts` admits its
  host and, when `scope.allowed_hosts` is given, that does too; the site's
  `robots.txt` is read first, and a page it closes is skipped.
- In `output.mapping`, a source field is a column header of a table on the
  page, spelled as the page shows it, or one of the page fields `url`,
  `title` and `text` (the page's main content as Markdown). A header of the
  same name wins over a page field. The rows come from the first table that
  has every mapped header; a mapping of page fields alone gives one row for
  the page.
- A value is stored as the page has it and must already be of its column's
  type (a `url` column takes the cell's link). Nothing is cleaned or
  converted: a row with a value of another type, an empty required column or
  key, a number that could only be stored rounded, an address over 8 KB, or
  more than 64 KB is left out and named in the report. A page whose rows
  come to more than 64 MB is not stored at all.
- A row is found by `key`. An unchanged row is not written again, so what a
  person or a seat wrote over it stays until the page changes; a changed
  one keeps the columns the Source does not map. A row the page no longer
  has stays in the table.
- `limits.max_items_per_load` counts pages. `limits.max_bytes_per_load`
  counts every byte of them that came, of a page that failed too. A load that
  ends at one of them has succeeded, unless a page failed, and says which one
  ("Stopped at the 5-page budget"). The next load asks first for the pages
  never asked for, then for those asked for longest ago.
- `limits.max_loads_per_day` counts the loads started in the last 24 hours,
  a person's included (a schedule's fire counts as said below).
- At least one second passes between two requests to a host, also when two
  processes of the app make them (`host-pace/` in the app's data folder). When
  that cannot be kept, the page is not asked for.
- In a `json` column, of two keys with one name in an object the last stays.
- Stop everything ends a load that runs, within about a second; what it
  stored stays. Pressed in the app while a load or a test still gets ready,
  it means no request is made.
- `agentic stop` also stops an `agentic sources load` or `agentic sources
  test` that runs in a terminal, in the same way, and names its Source. A
  load that was reading its last page or file is said to have finished. When
  it could not (on another system than macOS, or when the load has not ended
  after 10 seconds), it says that the load is still running and was not
  stopped, and ends with an error. Ctrl-C in the load's own terminal ends it
  at once; what it stored stays, and the next load goes on.
- Not loaded yet, and refused in words before any request: `render: true`,
  `account`, `scope.include` and `scope.exclude`, and an output of `records`
  or `knowledge`.

The schedule of a Source (`trigger`), a drop folder's too:

- Each fire starts one load, under the same checks and limits as a person's.
  The schedule arrives paused, as a workflow's does, until a person resumes it:
  `agentic schedules list` names it, and `agentic schedules resume <id>`
  resumes it while `agentic serve` is stopped. It follows the workflows' rules
  for time zones, sleep, pauses, Stop everything and spend caps.
- Fires missed while the Mac slept start at most one load, also with
  `catch_up: all`; with `catch_up: skip`, none.
- For a fire, `limits.max_loads_per_day` counts a calendar day back in the
  schedule's time zone, and a load that a fire started counts at the time the
  fire was due. So a daily schedule with a limit of 1 loads every day.
- A fire past `limits.max_loads_per_day`, or while a load of the Source runs,
  is skipped, and a notice in the Inbox says why. It is not run later.
- An import that brings a Source pauses that Source's schedule.

## Workflow steps

Besides `id`, `seat`, `instruction`, `description`, `output_schema` and
`max_tokens`, a step may carry the run-graph keys `seats`, `join`,
`over_folder`, `routes`, `files`, `handoff` and `max_parallel`. `seats`,
`join` and `max_parallel` (story 3.14) and `handoff`, with `review:` inside
it (stories 3.15 and 3.16), are checked and run; a `review:` on the step
itself is an error. `over_folder`, `routes` and `files` are accepted and not
yet checked, and `agentic run` refuses them. A step with `seats` or
`over_folder` may leave out `seat`.

A step's `limits` may set `max_records` (story 5.9), 1 to 10,000: the most
Source records its input takes in one run, over all its `sources`, the oldest
first. Raising it, or taking it out, asks for the two-step confirmation.

A step may declare `table: <id>`, the one table it writes rows of with the
built-in `table_write` (story 3.6). The table must exist, belong to the
step's seat's team, and the seat must have the Tables capability on:
declaring a table binds a write and grants nothing. A gate step declares no
table. Each of these is an error at the `table:` line, with its fix. Each
branch of a `seats:` fan-out step writes the declared table as its own seat
(story 3.14). Until epic 4 story 17 classifies
it, adding or changing `table:` takes effect at Reload or startup without
the two-step confirmation (the owner's accepted interim risk).

A step may declare `document: <id>`, the one document it versions (story
3.21): when the step succeeds, its final message (Markdown: not empty after
trimming, no NUL, at most 1 MiB) is stored as the document's next version,
one version per succeeded attempt, with one Draft item in the Inbox that
only you dismiss; a final message that is no document fails the step with a
Failure item. The id is kebab-case and belongs to one team: steps whose
seats are in two teams cannot version the same id. A document step takes no
`output_schema` or `loop_back` (its version is its final message as
written), a gate step declares no document, and neither does a fan-out step
(`seats:` or `over_folder:`). Each of these is an error at the `document:`
line, with its fix. Until epic 4 story 17 classifies it, adding or changing
`document:` takes effect at Reload or startup without the two-step
confirmation (the owner's accepted interim risk).

A document step whose seat has Write documents on (`write_documents`) is
offered `write_document` for that one id (story 3.20): each call saves the
attempt's draft as Markdown (the same check; a failing call is an error the
seat reads, and nothing is saved), and when the step succeeds its last saved
draft becomes the version instead of the final message. Its result names the
document and the call, never the text. A step without `document:` is never
offered the tool. Switching Write documents on is widening (epic 4 story
17).

## Templates

Every template under `templates/` is a minimal project, so `agentic validate
--template` checks it as it is (`just check` runs it over each one); it
carries no `project_id`, and its seed reference files live under
`runtime-seed/`, never `.agentic/`. The Blank department and the sample
company ship a `.gitignore` that lists `.agentic-open`. Installing a template
copies only part of it into the owner's project.

| Template | Where | What installing it copies |
|---|---|---|
| Blank department | `templates/departments/blank/` | its one team from `company.yaml` (no seats, tables or workflows) |
| Role templates: Head, Coordinator, Analyst, Researcher, Reviewer, Writer, Specialist, Human seat | `templates/roles/<role>/` (the Human seat is `human/`) | `seats/<role>.md` into the chosen team; for the Coordinator also `workflows/learning.yaml`, its learning loop, which has no trigger and runs only when started by hand |
| Sample company (two departments) | `templates/samples/<sample>/` | the whole project: `company.yaml`, `models/accounts.yaml`, `tools.yaml`, seats, tables, workflows, skills, Sources, the synthetic files under `files/`; the team Knowledge notes under `runtime-seed/knowledge/team-<team-id>/` are copied into the new project's runtime folder, never into the project |

Each role template's seat carries its instructions, a `goal` and `backstory`,
an avatar tint, default `tools` and `budget`, its `capabilities` (Folder
access on, plus what the role needs), a local `model` with an ordered
`fallback`, and empty `skills`, `knowledge` and `links`. A seat with no
`model` is a human seat. The wrapper `company.yaml` of a role template only
lets it validate: its team id, time zone and currency are not copied, and the
seat's budget is read in the installing company's currency.
