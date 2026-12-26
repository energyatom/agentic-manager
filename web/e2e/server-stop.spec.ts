// Story 5.32 (DR-467): the helper's `stop()` waits for the server it started
// before it deletes the scratch folder. The servers here are stand-ins, small
// Node programs that print the port and pairing-code lines and then stop in
// the way each test needs; no page is opened.
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { expect, start, test } from "./server";

/** What a stand-in does on SIGTERM. */
const ON_SIGTERM = {
  /** Goes on writing in the scratch folder for a second, then exits. */
  writesOn: `
    const until = Date.now() + 1000;
    let n = 0;
    const write = () => {
      for (let i = 0; i < 50; i += 1) {
        mkdirSync(join(scratch, "home", "late"), { recursive: true });
        writeFileSync(join(scratch, "home", "late", String(n++)), "x");
      }
      if (Date.now() < until) setImmediate(write);
      else process.exit(0);
    };
    write();`,
  /** Does not stop. */
  ignores: "",
};

let programs: string;
let saved: { plain: string | undefined; test: string | undefined };

test.beforeAll(() => {
  programs = mkdtempSync(join(tmpdir(), "am-stand-in-"));
  saved = { plain: process.env.AGENTIC_BIN, test: process.env.AGENTIC_E2E_BIN };
});

test.afterAll(() => {
  if (saved.plain === undefined) delete process.env.AGENTIC_BIN;
  else process.env.AGENTIC_BIN = saved.plain;
  if (saved.test === undefined) delete process.env.AGENTIC_E2E_BIN;
  else process.env.AGENTIC_E2E_BIN = saved.test;
  rmSync(programs, { recursive: true, force: true });
});

/** Makes both programs the helper can start a stand-in; it ends by itself after 30 s, so a failed test leaves none. */
function standIn(onSigterm: string): void {
  const file = join(programs, "stand-in.mjs");
  writeFileSync(
    file,
    `#!${process.execPath}
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
const scratch = dirname(process.argv[process.argv.indexOf("--project") + 1]);
process.on("SIGTERM", () => {${onSigterm}
});
setTimeout(() => process.exit(1), 30_000);
writeFileSync(${JSON.stringify(join(programs, "started.json"))}, JSON.stringify({ pid: process.pid, scratch }));
console.log("serving on http://127.0.0.1:1");
console.log("pairing code ABCDEFGH");
`,
    { mode: 0o755 },
  );
  process.env.AGENTIC_BIN = file;
  process.env.AGENTIC_E2E_BIN = file;
}

/** The stand-in that was started last. */
function started(): { pid: number; scratch: string } {
  return JSON.parse(readFileSync(join(programs, "started.json"), "utf8"));
}

function runs(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

/** The process has exited and its folder is gone. */
function expectCleanedUp({ pid, scratch }: { pid: number; scratch: string }): void {
  expect(runs(pid), "the server still runs").toBe(false);
  expect(existsSync(scratch) ? readdirSync(scratch) : "gone").toBe("gone");
}

test("a server that writes while it stops is waited for before its folder is deleted", async () => {
  standIn(ON_SIGTERM.writesOn);
  const { served, stop } = await start("valid-ui-unheld", null);
  const server = started();
  expect(server.scratch).toBe(dirname(served.project));
  await stop();
  expectCleanedUp(server);
});

test("a server that does not stop is killed at the limit, and the test fails saying so", async () => {
  standIn(ON_SIGTERM.ignores);
  const { stop } = await start("valid-ui-unheld", null);
  const server = started();
  await expect(stop(300)).rejects.toThrow(/did not stop within 300 ms of SIGTERM/);
  expectCleanedUp(server);
});

test("a server that has already exited is not waited for", async () => {
  standIn(ON_SIGTERM.ignores);
  const { stop } = await start("valid-ui-unheld", null);
  const server = started();
  process.kill(server.pid, "SIGKILL");
  await expect.poll(() => runs(server.pid)).toBe(false);
  // The exit has been seen, so a `stop` that waited for one would never return.
  await stop(0);
  expectCleanedUp(server);
});

test("a program that is not the test server is stopped and its folder deleted", async () => {
  standIn(ON_SIGTERM.writesOn);
  await expect(start("valid-ui-unheld", {})).rejects.toThrow(/is not the test server agentic-e2e: it did not print its marker line/);
  expectCleanedUp(started());
});

test.describe("the served fixture", () => {
  test.beforeAll(() => standIn(ON_SIGTERM.writesOn));

  test("hands a test its server", ({ served }) => {
    expect(started().scratch).toBe(dirname(served.project));
  });

  // Runs once the test's own fixtures are torn down.
  test.afterAll(() => expectCleanedUp(started()));
});
