// Story 5.1: a real `agentic serve --no-browser` for each test, on a scratch
// copy of a fixture project with its own HOME, so nothing of the owner's is
// touched. The terminal prints the port and a pairing code (the launch code
// goes only to the browser the server opens itself, AD-13).
//
// Story 5.20: a test names its fixture project (`test.use({ project })`;
// the default grants nothing, so it opens with no hold), and the helper reads
// the per-launch CLI token from the scratch HOME's run file, so a test can
// ask the API as the CLI does (a read, or a refused confirm).
//
// Story 5.5a: a test that gives `answers` runs the test server `agentic-e2e`
// (am-e2e's own program, behind its feature `e2e-server`), which
// AGENTIC_E2E_BIN names (default: in the build dir, beside `agentic`). It
// listens and guards as `agentic serve` does, but its Keychain is in memory and every request is answered from a JSON file, so no network,
// Keychain or provider is reached. AGENTIC_E2E_ANSWERS names that file; the
// server reads it again for each request (a test may change an answer) and
// keeps a log beside it, `<file>.log`, one line for each request
// (`request GET <url>`) and each Keychain call (`keychain set <id>`), never a
// value.
//
// Story 5.16: `empty` is a folder with nothing in it (the first-run wizard)
// and `seats-only` one with a seat and no company.yaml. `macLocale` and
// `macTimezone` are what the test server takes for this Mac's own
// (AGENTIC_E2E_LOCALE, AGENTIC_E2E_TIMEZONE); an empty string is unknown.
import { type Page, type Request, test as base } from "@playwright/test";
import { type ChildProcess, spawn } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "../..");

/** One answer. `type` is its content type, `application/json` without one. */
export interface Answer {
  status: number;
  body: string;
  type?: string;
  /** Story 5.6: how long the answer takes, so that a call is in flight. */
  wait_ms?: number;
}

/**
 * What the test server answers, by `<METHOD> <url>`; anything else cannot be
 * reached. In a list (story 5.4) the first answer whose `has` is in the
 * request's body, or that has none, is given.
 */
export type Answers = Record<string, Answer | Array<Answer & { has?: string }>>;

export interface Served {
  origin: string;
  pairingCode: string;
  /** The scratch copy of the fixture project the server opened. */
  project: string;
  /** The scratch HOME, under which this launch keeps everything it writes. */
  home: string;
  /** This launch's process id. */
  pid: number;
  /** This launch's CLI token, read from its run file. */
  cliToken(): string;
  /** Changes the test server's answers (only with `answers`). */
  answer(next: Answers): void;
  /** Story 5.19: changes what the test server says of the disks (only with `answers`). */
  disk(next: Disk): void;
  /** The test server's log, one entry a line (only with `answers`). */
  log(): string[];
}

/** The line the test server prints when it starts; `agentic` does not hold it. */
const E2E_MARKER = "AGENTIC E2E TEST SERVER: keys in memory, answers from a file";

function built(name: string): string {
  const target = process.env.CARGO_TARGET_DIR ?? join(ROOT, "target");
  return join(resolve(ROOT, target), "debug", name);
}

function binary(): string {
  return process.env.AGENTIC_BIN || built("agentic");
}

function testBinary(): string {
  const path = process.env.AGENTIC_E2E_BIN || built("agentic-e2e");
  if (!existsSync(path)) {
    throw new Error(
      `no test server at ${path}: build it with \`cargo build -p am-e2e --bin agentic-e2e --features e2e-server\`, or name it in AGENTIC_E2E_BIN`,
    );
  }
  return path;
}

/** `thirty-seats` (story 5.2): the project with nothing granted, plus a human seat over three teams of ten AI seats. */
const THIRTY = "thirty-seats";

function seedThirtySeats(project: string): void {
  const teams = ["top", "t1", "t2", "t3"];
  writeFileSync(
    join(project, "company.yaml"),
    [
      "schema_version: 2",
      "name: Thirty Co",
      "description: A synthetic project with thirty AI seats for the org chart's frame-rate measure.",
      "timezone: UTC",
      "currency: EUR",
      "week_start: monday",
      "teams:",
      ...teams.flatMap((id) => [`  - id: ${id}`, `    name: Team ${id}`]),
      "",
    ].join("\n"),
  );
  mkdirSync(join(project, "seats"), { recursive: true });
  mkdirSync(join(project, "workflows"), { recursive: true });
  writeFileSync(
    join(project, "seats", "boss.md"),
    "---\nschema_version: 2\nname: Boss\nrole: Human seat\nteam: top\n---\nA person fills this seat.\n",
  );
  const steps: string[] = [];
  for (const team of teams.slice(1)) {
    writeFileSync(
      join(project, "seats", `${team}-head.md`),
      `---\nschema_version: 2\nname: ${team}-Head\nrole: Head\nteam: ${team}\nreports_to: boss\n---\nLead the team.\n`,
    );
    steps.push(`  - id: ${team}-head-step`, `    seat: ${team}-head`, "    instruction: Lead the team.");
    for (let i = 1; i <= 9; i += 1) {
      writeFileSync(
        join(project, "seats", `${team}-e${i}.md`),
        `---\nschema_version: 2\nname: ${team}-E${i}\nrole: Analyst\nteam: ${team}\n---\nDo the work.\n`,
      );
      steps.push(`  - id: ${team}-e${i}-step`, `    seat: ${team}-e${i}`, "    instruction: Do the work.");
    }
  }
  writeFileSync(
    join(project, "workflows", "all.yaml"),
    ["schema_version: 2", "name: Everyone", "team: t1", "steps:", ...steps, ""].join("\n"),
  );
}

/** `sheet-seats` (story 5.3): the project with nothing granted, plus one team of two seats whose files the sheet edits. */
const SHEET = "sheet-seats";

function seedSheetSeats(project: string): void {
  writeFileSync(
    join(project, "company.yaml"),
    [
      "schema_version: 2",
      "name: Sheet Co",
      "description: A synthetic project whose seats the seat sheet edits.",
      "timezone: UTC",
      "currency: EUR",
      "week_start: monday",
      "teams:",
      "  - id: desk",
      "    name: The desk",
      "",
    ].join("\n"),
  );
  mkdirSync(join(project, "seats"), { recursive: true });
  writeFileSync(
    join(project, "seats", "lead.md"),
    "---\nschema_version: 2\nname: Lead\nrole: Head\nteam: desk\ncapabilities:\n  folder_access:\n    on: false\n---\nLead the desk.\n",
  );
  writeFileSync(
    join(project, "seats", "scout.md"),
    "---\nschema_version: 2\nname: Scout\nrole: Analyst\nteam: desk\nreports_to: lead\ncapabilities:\n  folder_access:\n    on: false\n---\nRead the new items and list them.\n",
  );
}

/** `hat-seats` (story 5.8): `sheet-seats` with a person's seat over the desk who wears the CEO hat and one of the project's own. */
const HAT_SEATS = "hat-seats";

function seedHatSeats(project: string): void {
  seedSheetSeats(project);
  const company = join(project, "company.yaml");
  const more = "  - id: top\n    name: The top\nhats:\n  - id: ceo\n    name: CEO\n  - id: chair\n    name: Chair\n";
  writeFileSync(company, readFileSync(company, "utf8") + more);
  writeFileSync(
    join(project, "seats", "boss.md"),
    "---\nschema_version: 2\nname: Boss\nrole: Human seat\nteam: top\n---\nA person fills this seat.\n",
  );
  const lead = join(project, "seats", "lead.md");
  writeFileSync(lead, readFileSync(lead, "utf8").replace("team: desk\n", "team: desk\nreports_to: boss\n"));
}

/** `two-people` (story 5.8): `hat-seats` with a second person's seat, `deputy`, who wears the project's own hat, and a hat that names no seat. */
const TWO_PEOPLE = "two-people";

function seedTwoPeople(project: string): void {
  seedHatSeats(project);
  const company = join(project, "company.yaml");
  const text = readFileSync(company, "utf8")
    .replace("name: CEO\n", "name: CEO\n    seat: boss\n")
    .replace("name: Chair\n", "name: Chair\n    seat: deputy\n  - id: scribe\n    name: Scribe\n")
    .replace("hats:\n", "  - id: side\n    name: The side\nhats:\n");
  writeFileSync(company, text);
  writeFileSync(
    join(project, "seats", "deputy.md"),
    "---\nschema_version: 2\nname: Deputy\nrole: Human seat\nteam: side\n---\nA person fills this seat.\n",
  );
}

/** `account-seats` (story 5.5a): `sheet-seats`, with both seats on an Account `cloud` that this Mac lacks at first. */
const ACCOUNT_SEATS = "account-seats";

function seedAccountSeats(project: string): void {
  seedSheetSeats(project);
  for (const seat of ["lead", "scout"]) {
    const file = join(project, "seats", `${seat}.md`);
    const model = "team: desk\nmodel:\n  account: cloud\n  model: example-large\n";
    writeFileSync(file, readFileSync(file, "utf8").replace("team: desk\n", model));
  }
}

/**
 * `model-seats` (story 5.4): `sheet-seats` with a company default model on
 * LM Studio, Scout using one capability (so a tool warning shows, and the
 * project opens held) and a capabilities file that says the default model,
 * which the recorded LM Studio list holds, reads images.
 */
const MODEL_SEATS = "model-seats";

function seedModelSeats(project: string): void {
  seedSheetSeats(project);
  const company = join(project, "company.yaml");
  const model = "default_model:\n  account: local-lmstudio\n  model: google/gemma-4-e4b\nteams:\n";
  writeFileSync(company, readFileSync(company, "utf8").replace("teams:\n", model));
  const scout = join(project, "seats", "scout.md");
  const uses = "  folder_access:\n    on: false\n  tables:\n    on: true\n";
  writeFileSync(scout, readFileSync(scout, "utf8").replace("  folder_access:\n    on: false\n", uses));
  mkdirSync(join(project, "models"), { recursive: true });
  writeFileSync(
    join(project, "models", "capabilities.yaml"),
    "schema_version: 2\nmodels:\n  - provider: lmstudio\n    model: google/gemma-4-e4b\n    reads_images: true\n",
  );
}

/**
 * `destination-seats` (story 5.28): `account-seats` with a workflow on a third
 * seat, whose model runs on this Mac, so only the project's hold keeps its run
 * from starting.
 */
const DESTINATION_SEATS = "destination-seats";

function seedDestinationSeats(project: string): void {
  seedAccountSeats(project);
  writeFileSync(
    join(project, "seats", "local.md"),
    "---\nschema_version: 2\nname: Local\nrole: Analyst\nteam: desk\nreports_to: lead\nmodel:\n  account: local-lmstudio\n  model: example-small\n---\nSay hello.\n",
  );
  mkdirSync(join(project, "workflows"), { recursive: true });
  writeFileSync(
    join(project, "workflows", "hello.yaml"),
    "schema_version: 2\nname: Hello\nteam: desk\nsteps:\n  - id: only\n    seat: local\n    instruction: Say hello.\n",
  );
}

/**
 * `old-files` (story 5.33): four files at version 1 that grant nothing, with a
 * workflow on a seat whose model runs on this Mac. `old-hosts` adds a
 * tools.yaml whose `egress_hosts` one seat, which can fetch, is given.
 */
const OLD_FILES = "old-files";
const OLD_HOSTS = "old-hosts";

function seedOldFiles(project: string): void {
  writeFileSync(
    join(project, "company.yaml"),
    "schema_version: 1\nname: Older Co\ntimezone: UTC\ncurrency: EUR\nweek_start: monday\nteams:\n  - id: desk\n    name: The desk\n",
  );
  mkdirSync(join(project, "seats"), { recursive: true });
  mkdirSync(join(project, "workflows"), { recursive: true });
  writeFileSync(
    join(project, "seats", "lead.md"),
    "---\nschema_version: 1\nname: Lead\nrole: Head\nteam: desk\ncapabilities:\n  folder_access:\n    on: false\n---\nLead the desk.\n",
  );
  writeFileSync(
    join(project, "seats", "scout.md"),
    "---\n# who reads the items\nschema_version: 1\nname: Scout\nrole: Analyst\nteam: desk\nreports_to: lead\ncapabilities:\n  folder_access:\n    on: false\nmodel:\n  account: local-lmstudio\n  model: example-small\n---\nRead the new items.\n",
  );
  writeFileSync(
    join(project, "workflows", "hello.yaml"),
    "schema_version: 1\nname: Hello\nteam: desk\nsteps:\n  - id: only\n    seat: scout\n    instruction: Say hello.\n",
  );
}

function seedOldHosts(project: string): void {
  seedOldFiles(project);
  const lead = join(project, "seats", "lead.md");
  const fetches = "capabilities:\n  web_search:\n    on: true\n";
  writeFileSync(lead, readFileSync(lead, "utf8").replace("capabilities:\n", fetches));
  writeFileSync(
    join(project, "tools.yaml"),
    "schema_version: 1\n# sites the desk reads\negress_hosts:\n  - site-b.example\n  - http://site-c.example/feed\nsearch:\n  provider: builtin\n",
  );
}

/**
 * `meter-seats` (story 5.6): a company that pays in INR, with a weekly budget
 * of ₹1,50,000, where one token the cloud model writes costs ₹100 (made up, so
 * a few short calls reach the budget). Scout runs on the Account `cloud`,
 * which this Mac lacks at first, Clerk on this Mac. `ticks` makes six calls of
 * ₹10,000 at most, `big` one of ₹60,000, `slow` one on this Mac; `early` and
 * `late` have a schedule each, which a test makes active.
 */
const METER_SEATS = "meter-seats";

function seedMeterSeats(project: string): void {
  writeFileSync(
    join(project, "company.yaml"),
    [
      "schema_version: 2",
      "name: Meter Co",
      "description: A synthetic project whose calls spend against a weekly budget.",
      "timezone: UTC",
      "currency: INR",
      "week_start: monday",
      "budget:",
      "  per_week: 150000",
      "teams:",
      "  - id: desk",
      "    name: The desk",
      "",
    ].join("\n"),
  );
  for (const folder of ["seats", "workflows", "models"]) mkdirSync(join(project, folder), { recursive: true });
  const seat = (name: string, account: string, model: string) =>
    `---\nschema_version: 2\nname: ${name}\nrole: Analyst\nteam: desk\ncapabilities:\n  folder_access:\n    on: false\nmodel:\n  account: ${account}\n  model: ${model}\n---\nWrite one line.\n`;
  writeFileSync(join(project, "seats", "scout.md"), seat("Scout", "cloud", "example-large"));
  writeFileSync(join(project, "seats", "clerk.md"), seat("Clerk", "local-lmstudio", "example-small"));
  writeFileSync(
    join(project, "models", "prices.yaml"),
    "schema_version: 2\nupdated: 2026-12-01\nmodels:\n  - provider: anthropic\n    model: example-large\n    input_usd_per_mtok: 0\n    output_usd_per_mtok: 1000000\nrates:\n  - currency: INR\n    per_usd: 100\n",
  );
  const step = (id: string, seat: string, tokens: number) =>
    `  - id: ${id}\n    seat: ${seat}\n    instruction: Write one line.\n    max_tokens: ${tokens}\n`;
  const workflow = (id: string, steps: string, triggers = "") =>
    writeFileSync(
      join(project, "workflows", `${id}.yaml`),
      `schema_version: 2\nname: ${id}\nteam: desk\n${triggers}steps:\n${steps}`,
    );
  workflow("ticks", [1, 2, 3, 4, 5, 6].map((n) => step(`tick-${n}`, "scout", 100)).join(""));
  workflow("big", step("only", "scout", 600));
  workflow("slow", step("wait", "clerk", 50));
  // Story 5.7: one call of ₹10,000, and one whose estimate passes its run cap.
  workflow("tick", step("only", "scout", 100));
  workflow("capped", step("only", "scout", 100), "caps:\n  per_run: 4000\n");
  const yearly = (day: number) => `triggers:\n  - schedule:\n      cron: "0 8 ${day} 1 *"\n      catch_up: once\n`;
  workflow("early", step("greet", "clerk", 50), yearly(1));
  workflow("late", step("greet", "clerk", 50), yearly(2));
}

/**
 * `access-seats` (story 5.9): `sheet-seats` in INR, where Scout may reach two
 * sites once it can read pages, has a budget, and the project declares one MCP
 * server (a reading tool and one that acts outside) and a paid search provider
 * with its price.
 */
const ACCESS_SEATS = "access-seats";

function seedAccessSeats(project: string): void {
  seedSheetSeats(project);
  const company = join(project, "company.yaml");
  writeFileSync(company, readFileSync(company, "utf8").replace("currency: EUR", "currency: INR"));
  const scout = join(project, "seats", "scout.md");
  const more =
    "    on: false\nallowed_hosts:\n  - site-a.example\n  - site-b.example\nbudget:\n  per_run: 10\n  per_week: 40\n";
  writeFileSync(scout, readFileSync(scout, "utf8").replace("    on: false\n", more));
  writeFileSync(
    join(project, "tools.yaml"),
    "schema_version: 2\nsearch:\n  provider: tavily\nmcp_servers:\n  - id: notes\n    transport: http\n    url: https://notes.example/mcp\n    version: 1.0.0\n    network: none\n    tools:\n      - name: list_notes\n        class: read\n      - name: post_note\n        class: external-effect\n",
  );
  mkdirSync(join(project, "models"), { recursive: true });
  writeFileSync(
    join(project, "models", "prices.yaml"),
    "schema_version: 2\nupdated: 2026-12-01\nservices:\n  - id: tavily\n    unit: search\n    usd_per_unit: 0.008\nrates:\n  - currency: INR\n    per_usd: 87.5\n",
  );
}

/**
 * `chart-seats` (story 5.10): `sheet-seats` with a company default model, an
 * empty second team, two more seats under Lead (Reader may read web pages)
 * and a workflow whose step names Scout.
 */
const CHART_SEATS = "chart-seats";

function seedChartSeats(project: string): void {
  seedSheetSeats(project);
  const company = join(project, "company.yaml");
  const model = "default_model:\n  account: local-lmstudio\n  model: google/gemma-4-e4b\nteams:\n";
  writeFileSync(company, readFileSync(company, "utf8").replace("teams:\n", model) + "  - id: side\n    name: The side\n");
  const seat = (name: string, on: string) =>
    `---\nschema_version: 2\nname: ${name}\nrole: Analyst\nteam: desk\nreports_to: lead\ncapabilities:\n  ${on}\n---\nDo the work.\n`;
  writeFileSync(join(project, "seats", "clerk.md"), seat("Clerk", "folder_access:\n    on: false"));
  writeFileSync(join(project, "seats", "reader.md"), seat("Reader", "browse:\n    on: true"));
  mkdirSync(join(project, "workflows"), { recursive: true });
  writeFileSync(
    join(project, "workflows", "weekly.yaml"),
    "schema_version: 2\nname: Weekly\nteam: desk\nsteps:\n  - id: gather\n    seat: scout\n    instruction: List the items.\n",
  );
}

/**
 * `card-seats` (story 5.17): Company A with a skill that asks for
 * `read_pdf_url`, a seat with no `capabilities` block, and a folder `shared`
 * beside the project, which a seat may be let write in.
 */
const CARD_SEATS = "card-seats";

function seedCardSeats(project: string): void {
  mkdirSync(join(project, "skills", "asking"), { recursive: true });
  writeFileSync(
    join(project, "skills", "asking", "SKILL.md"),
    "---\nname: asking\ndescription: Reads a PDF at an address first.\nlicense: MIT\nallowed-tools: read_pdf_url\n---\nRead the PDF first.\n",
  );
  writeFileSync(
    join(project, "seats", "bare.md"),
    "---\nschema_version: 2\nname: Bare\nrole: Analyst\nteam: d1\nreports_to: d1-head\n---\nDo the work.\n",
  );
  mkdirSync(join(project, "..", "shared"));
  writeFileSync(join(project, "..", "shared", "note.txt"), "A note.\n");
}

/** `empty` (story 5.16): a folder with nothing in it. */
const EMPTY = "empty";
/** `seats-only` (story 5.16): one seat and no company.yaml. */
const SEATS_ONLY = "seats-only";

function seedSeatsOnly(project: string): void {
  mkdirSync(join(project, "seats"), { recursive: true });
  writeFileSync(
    join(project, "seats", "scout.md"),
    "---\nschema_version: 2\nname: Scout\nrole: Analyst\nteam: desk\n---\nRead the new items and list them.\n",
  );
}

/** What the test server takes for this Mac's settings; `null` leaves it unsaid. */
interface MacSettings {
  locale: string | null;
  timezone: string | null;
}

/** `old-accounts-seats` (story 5.5b): `account-seats` that still holds its own Accounts file, with `cloud` in it. */
const OLD_ACCOUNTS_SEATS = "old-accounts-seats";
export const OLD_ACCOUNTS =
  "schema_version: 2\naccounts:\n  - id: cloud\n    provider: anthropic\n    name: Cloud account\n    secret_ref: cloud\n";

function seedOldAccountsSeats(project: string): void {
  seedAccountSeats(project);
  mkdirSync(join(project, "models"), { recursive: true });
  writeFileSync(join(project, "models", "accounts.yaml"), OLD_ACCOUNTS);
}

/** A folder name under `fixtures/projects/`, a path from the repo root (`templates/samples/company-a`), `empty`, `seats-only`, `thirty-seats`, `sheet-seats`, `hat-seats`, `two-people`, `account-seats`, `model-seats`, `destination-seats`, `old-accounts-seats`, `old-files`, `old-hosts`, `meter-seats`, `access-seats`, `chart-seats` or `card-seats`. */
function projectSource(fixture: string): string {
  if (fixture === CARD_SEATS) return join(ROOT, "templates/samples/company-a");
  if ([THIRTY, SHEET, HAT_SEATS, TWO_PEOPLE, ACCOUNT_SEATS, MODEL_SEATS, DESTINATION_SEATS, OLD_ACCOUNTS_SEATS, OLD_FILES, OLD_HOSTS, METER_SEATS, ACCESS_SEATS, CHART_SEATS].includes(fixture)) return join(ROOT, "fixtures/projects/valid-ui-unheld");
  return fixture.includes("/") ? join(ROOT, fixture) : join(ROOT, "fixtures/projects", fixture);
}

/** How long a server may take to exit after SIGTERM before it is killed and the test fails. */
const STOP_LIMIT_MS = 10_000;

/**
 * Story 5.19: what became of a project since it was last open. The server
 * opens it once and closes it; `change` then gets its folder and returns the
 * folder to serve. With `disk`, what this Mac says of the disk it was on.
 */
export interface Since {
  change: (project: string) => string;
  disk?: Disk;
}

/** `away`: every recorded disk is not connected; `fails`: the Mac's own tool for a disk fails. */
export type Disk = "away" | "fails" | "there";

/** Runs the program on `project` until it serves, then ends it. */
async function openOnce(program: string, project: string, env: NodeJS.ProcessEnv): Promise<void> {
  const child = spawn(program, ["serve", "--no-browser", "--port", "0", "--project", project], {
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  let seen = "";
  await new Promise<void>((done, fail) => {
    const limit = setTimeout(() => {
      child.kill("SIGKILL");
      fail(new Error(`the first open did not end:\n${seen}`));
    }, 40_000);
    let asked = false;
    const look = (chunk: Buffer) => {
      seen += chunk.toString();
      if (asked || !/pairing code [A-Z2-7]{8}/.test(seen)) return;
      asked = true;
      child.kill("SIGTERM");
    };
    child.stdout.on("data", look);
    child.stderr.on("data", look);
    child.on("exit", (status) => {
      clearTimeout(limit);
      if (asked && status === 0) done();
      else fail(new Error(`the first open ended (${status}):\n${seen}`));
    });
  });
}

/** Starts a server; `stop` ends it and deletes its scratch folder. Tests use the `served` fixture; only `server-stop.spec.ts` and `decisions.spec.ts` call this. */
export async function start(
  fixture: string,
  answers: Answers | null,
  mac: MacSettings = { locale: null, timezone: null },
  since: Since | null = null,
): Promise<{ served: Served; stop: (limitMs?: number) => Promise<void>; state: () => string }> {
  const program = answers === null ? binary() : testBinary();
  const scratch = mkdtempSync(join(tmpdir(), "am-e2e-"));
  let project = join(scratch, "project");
  if (fixture === EMPTY || fixture === SEATS_ONLY) mkdirSync(project);
  else cpSync(projectSource(fixture), project, { recursive: true });
  if (fixture === SEATS_ONLY) seedSeatsOnly(project);
  if (fixture === THIRTY) seedThirtySeats(project);
  if (fixture === SHEET) seedSheetSeats(project);
  if (fixture === HAT_SEATS) seedHatSeats(project);
  if (fixture === TWO_PEOPLE) seedTwoPeople(project);
  if (fixture === ACCOUNT_SEATS) seedAccountSeats(project);
  if (fixture === MODEL_SEATS) seedModelSeats(project);
  if (fixture === DESTINATION_SEATS) seedDestinationSeats(project);
  if (fixture === OLD_ACCOUNTS_SEATS) seedOldAccountsSeats(project);
  if (fixture === OLD_FILES) seedOldFiles(project);
  if (fixture === OLD_HOSTS) seedOldHosts(project);
  if (fixture === METER_SEATS) seedMeterSeats(project);
  if (fixture === ACCESS_SEATS) seedAccessSeats(project);
  if (fixture === CHART_SEATS) seedChartSeats(project);
  if (fixture === CARD_SEATS) seedCardSeats(project);
  const home = join(scratch, "home");
  const dataHome = join(home, "data");
  const answersFile = join(scratch, "answers.json");
  const answer = (next: Answers) => writeFileSync(answersFile, JSON.stringify(next));
  if (answers !== null) answer(answers);
  const log = () =>
    existsSync(`${answersFile}.log`)
      ? readFileSync(`${answersFile}.log`, "utf8")
          .split("\n")
          .filter((line) => line !== "")
      : [];
  const diskFile = join(scratch, "disk");
  const disk = (next: Disk) => writeFileSync(diskFile, next);
  const env = {
    ...process.env,
    HOME: home,
    XDG_DATA_HOME: dataHome,
    XDG_CONFIG_HOME: join(home, "config"),
    ...(answers === null ? {} : { AGENTIC_E2E_ANSWERS: answersFile, AGENTIC_E2E_DISK: diskFile }),
    ...(mac.locale === null ? {} : { AGENTIC_E2E_LOCALE: mac.locale }),
    ...(mac.timezone === null ? {} : { AGENTIC_E2E_TIMEZONE: mac.timezone }),
  };
  if (since !== null) {
    await openOnce(program, project, env);
    project = since.change(project);
    disk(since.disk ?? "there");
  }
  const child: ChildProcess = spawn(program, ["serve", "--no-browser", "--port", "0", "--project", project], {
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  // The run file's folder (am-app Places: macOS app support, else XDG_DATA_HOME).
  const serving = [
    join(home, "Library", "Application Support", "agentic-manager", "serving"),
    join(dataHome, "agentic-manager", "serving"),
  ];
  const cliToken = () => {
    for (const dir of serving) {
      const file = join(dir, `${child.pid}.token`);
      if (existsSync(file)) return readFileSync(file, "utf8").trim();
    }
    throw new Error(`no run-file token for agentic serve ${child.pid}`);
  };
  let seen = "";
  const ready = await new Promise<{ origin: string; pairingCode: string }>((done, fail) => {
    const timer = setTimeout(() => fail(new Error(`agentic serve did not print its port and pairing code:\n${seen}`)), 30_000);
    const look = (chunk: Buffer) => {
      seen += chunk.toString();
      const port = /serving on http:\/\/127\.0\.0\.1:(\d+)/.exec(seen)?.[1];
      const code = /pairing code ([A-Z2-7]{8})/.exec(seen)?.[1];
      if (port && code) {
        clearTimeout(timer);
        done({ origin: `http://127.0.0.1:${port}`, pairingCode: code });
      }
    };
    child.stdout?.on("data", look);
    child.stderr?.on("data", look);
    child.on("exit", (status) => fail(new Error(`agentic serve exited (${status}):\n${seen}`)));
  });
  stopped.delete(ready.origin);
  // What it said since it was ready, without the lines that hold the pairing code.
  const state = () => {
    const ended = child.exitCode !== null || child.signalCode !== null;
    const since = seen.slice(seen.indexOf("serving on http"));
    const said = since.split("\n").filter((line) => line !== "" && !line.includes("pairing code"));
    return [ended ? `ended (${child.exitCode ?? child.signalCode})` : "running", ...said.slice(-20)].join("\n  ");
  };
  // Story 5.32: the server may write in its folder until it has exited, so the
  // folder is deleted only then.
  const stop = async (limitMs = STOP_LIMIT_MS) => {
    stopped.add(ready.origin);
    child.removeAllListeners("exit");
    let killed = false;
    if (child.exitCode === null && child.signalCode === null) {
      const exited = new Promise((done) => child.once("exit", done));
      const limit = setTimeout(() => {
        killed = child.kill("SIGKILL");
      }, limitMs);
      child.kill("SIGTERM");
      await exited;
      clearTimeout(limit);
    }
    rmSync(scratch, { recursive: true, force: true });
    if (killed) {
      throw new Error(`${program} (process ${child.pid}) did not stop within ${limitMs} ms of SIGTERM and was killed:\n${seen}`);
    }
  };
  // A plain `agentic` named by mistake would use the real Keychain.
  if (answers !== null && !seen.includes(E2E_MARKER)) {
    await stop();
    throw new Error(`${program} is not the test server agentic-e2e: it did not print its marker line`);
  }
  return { served: { ...ready, project, home, pid: child.pid!, cliToken, answer, disk, log }, stop, state };
}

/** The servers the helper has ended: what a page still asks them is no fault. */
const stopped = new Set<string>();

/** What became of a page's requests. */
interface Requests {
  /** Each one the browser gave up on, with the browser's own reason. */
  lost: string[];
  /** Each one with no answer yet. */
  waiting: Map<Request, string>;
  /** Everything heard of every request, in order, with the browser's words (`console`). */
  all: string[];
}

/** How many lines of each record a failing test prints. */
const LAST = 40;

/**
 * What the browser itself recorded of the page's requests (Resource Timing),
 * with status 0 for one that got no answer. Read only after a failure, so that
 * nothing in the page is changed while a test runs.
 */
async function browserRecord(page: Page): Promise<string[]> {
  return page
    .evaluate((last) => {
      const at = (ms: number) => new Date(performance.timeOrigin + ms).toISOString();
      return (performance.getEntriesByType("resource") as PerformanceResourceTiming[])
        .filter((e) => new URL(e.name).pathname.startsWith("/api/"))
        .slice(-last)
        .map((e) => `${at(e.startTime)} to ${at(e.responseEnd || e.startTime)} ${e.responseStatus} ${new URL(e.name).pathname}`);
    }, LAST)
    .catch((why: unknown) => [`not readable: ${String(why)}`]);
}

const watched = new WeakMap<Page, Requests>();

/**
 * Story 5.58 (DR-526): the page says "Could not reach the local server." for
 * every request that fails, and not which one or why. This keeps both, with
 * the time, to lay beside what the server said. Never a header or a body.
 */
function watchRequests(page: Page): Requests {
  const seen: Requests = { lost: [], waiting: new Map(), all: [] };
  const named = (request: Request) => {
    const { pathname } = new URL(request.url());
    return `${new Date().toISOString()} ${request.method()} ${pathname}`;
  };
  page.on("request", (request) => {
    seen.waiting.set(request, named(request));
    seen.all.push(`${named(request)}: sent`);
  });
  page.on("response", (response) => seen.all.push(`${named(response.request())}: answered ${response.status()}`));
  page.on("requestfinished", (request) => {
    seen.waiting.delete(request);
    seen.all.push(`${named(request)}: finished`);
  });
  page.on("console", (message) => {
    if (message.type() === "error") seen.all.push(`${new Date().toISOString()} console: ${message.text()}`);
  });
  page.on("requestfailed", (request) => {
    seen.waiting.delete(request);
    seen.all.push(`${named(request)}: failed, ${request.failure()?.errorText ?? "no reason given"}`);
    if (stopped.has(new URL(request.url()).origin)) return;
    seen.lost.push(`${named(request)}: ${request.failure()?.errorText ?? "no reason given"}`);
  });
  watched.set(page, seen);
  return seen;
}

/** The requests of a test's page that the browser gave up on. */
export function lostRequests(page: Page): string[] {
  return [...(watched.get(page)?.lost ?? [])];
}

export const test = base.extend<{
  project: string;
  answers: Answers | null;
  macLocale: string | null;
  macTimezone: string | null;
  served: Served;
}>({
  // Story 5.58: a test that fails prints what became of its requests.
  page: async ({ page }, use, testInfo) => {
    const seen = watchRequests(page);
    await use(page);
    if (testInfo.status === testInfo.expectedStatus) return;
    for (const line of seen.lost) console.log(`request lost: ${line}`);
    for (const line of seen.waiting.values()) console.log(`request without an answer: ${line}`);
    console.log(`the page's last requests, by Playwright:\n  ${seen.all.slice(-LAST).join("\n  ")}`);
    console.log(`the same, by the browser's own record:\n  ${(await browserRecord(page)).join("\n  ")}`);
  },
  project: ["valid-ui-unheld", { option: true }],
  answers: [null, { option: true }],
  macLocale: [null, { option: true }],
  macTimezone: [null, { option: true }],
  served: async ({ project, answers, macLocale, macTimezone }, use, testInfo) => {
    const { served, stop, state } = await start(project, answers, { locale: macLocale, timezone: macTimezone });
    try {
      await use(served);
    } finally {
      if (testInfo.status !== testInfo.expectedStatus) console.log(`server at the end of the test: ${state()}`);
      await stop();
    }
  },
});

export { expect } from "@playwright/test";
