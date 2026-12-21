// The npm licence check (web/scripts/licences.mjs, AD-3): 0BSD is on the
// allow-list (owner decision 2026-12-21); any other off-list licence still
// fails; a lock file with no packages fails. The script reads the folder in
// LICENCES_WEB_DIR, so each case builds a tiny fake web folder.
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it } from "vitest";

const script = fileURLToPath(new URL("../scripts/licences.mjs", import.meta.url));
const dirs: string[] = [];

function run(packages: Record<string, unknown> | undefined) {
  const dir = mkdtempSync(join(tmpdir(), "licences-"));
  dirs.push(dir);
  mkdirSync(join(dir, "node_modules"));
  const lock = packages === undefined ? {} : { packages: { "": {}, ...packages } };
  writeFileSync(join(dir, "package-lock.json"), JSON.stringify(lock));
  return spawnSync(process.execPath, [script], { env: { ...process.env, LICENCES_WEB_DIR: dir }, encoding: "utf8" });
}

afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

describe("licences.mjs", () => {
  it("allows a 0BSD package, dev and optional or not", () => {
    const r = run({ "node_modules/tslib": { version: "2.9.1", license: "0BSD" } });
    expect(r.status, r.stderr).toBe(0);
    const optional = run({ "node_modules/tslib": { version: "2.9.1", license: "0BSD", dev: true, optional: true } });
    expect(optional.status, optional.stderr).toBe(0);
  });

  it("still fails an off-list licence", () => {
    const r = run({ "node_modules/copyleft": { version: "1.0.0", license: "GPL-3.0" } });
    expect(r.status).toBe(1);
    expect(r.stderr).toContain("copyleft@1.0.0 is GPL-3.0");
  });

  it("fails when the lock file lists no packages", () => {
    expect(run(undefined).status).toBe(1);
    expect(run({}).status).toBe(1);
  });
});
