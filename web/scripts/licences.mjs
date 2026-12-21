// Story 5.1: the npm licence check (AD-3, AGENTS.md). Every package, tooling
// included, must carry an allowed licence: MIT, MIT-0, Apache-2.0,
// BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0 or MPL-2.0. An SPDX
// `A OR B` needs one of them allowed, `A AND B` needs all. Any other licence
// (0BSD included) is an owner decision, never an edit of ALLOWED here.
//
// Two scans (review round 1): the packages installed under node_modules, and
// every package package-lock.json lists. The second sees packages that only
// install on another platform (an optional wasm32 fallback, say), which the
// first cannot on this Mac or in CI.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ALLOWED = new Set(["MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unicode-3.0", "MPL-2.0"]);

// The one named exception to the lock scan: an off-list package that is
// dev-only and optional on a platform this project does not ship. The lock
// must still say so (`dev` and `optional`), or the entry stops excusing it.
// Adding an entry is an owner decision, like a change of ALLOWED.
const LOCK_EXCEPTIONS = [
  {
    name: "tslib",
    version: "2.9.1",
    licence: "0BSD",
    reason:
      "dev-only and optional: required by @emnapi/core, @emnapi/runtime, @emnapi/wasi-threads and @tybys/wasm-util, the wasm32-wasi fallback of Rolldown (@rolldown/binding-wasm32-wasi). It installs only on a wasm32 platform; the project ships macOS arm64 and builds on Linux x64, so it is never installed and is not in the app bundle.",
  },
];

const web = fileURLToPath(new URL("..", import.meta.url));

function licenceOf(pkg) {
  if (typeof pkg.license === "string") return pkg.license;
  if (pkg.license && typeof pkg.license.type === "string") return pkg.license.type;
  if (Array.isArray(pkg.licenses)) return pkg.licenses.map((l) => l.type ?? String(l)).join(" OR ");
  return "UNKNOWN";
}

function allowed(expression) {
  const flat = expression.replace(/[()]/g, " ").trim();
  if (/\sAND\s/.test(flat)) return flat.split(/\s+AND\s+/).every((part) => allowed(part));
  return flat.split(/\s+OR\s+/).some((part) => ALLOWED.has(part.trim()));
}

const refused = [];

// 1. Installed packages.
const found = [];
function walk(dir) {
  for (const name of readdirSync(dir)) {
    if (name.startsWith(".")) continue;
    const path = join(dir, name);
    if (name.startsWith("@")) {
      walk(path);
      continue;
    }
    const manifest = join(path, "package.json");
    if (!existsSync(manifest)) continue;
    const pkg = JSON.parse(readFileSync(manifest, "utf8"));
    found.push({ name: pkg.name ?? name, version: pkg.version, licence: licenceOf(pkg) });
    const nested = join(path, "node_modules");
    if (existsSync(nested)) walk(nested);
  }
}
walk(join(web, "node_modules"));
for (const p of found) {
  if (!allowed(p.licence)) refused.push(`installed ${p.name}@${p.version} is ${p.licence}`);
}

// 2. Every package the lock file lists.
const lock = JSON.parse(readFileSync(join(web, "package-lock.json"), "utf8"));
const locked = Object.entries(lock.packages ?? {}).filter(([path]) => path !== "");
const used = new Set();
for (const [path, entry] of locked) {
  const name = entry.name ?? path.replace(/^.*node_modules\//, "");
  const licence = licenceOf(entry);
  if (allowed(licence)) continue;
  const exception = LOCK_EXCEPTIONS.find((e) => e.name === name && e.version === entry.version && e.licence === licence);
  if (exception && entry.dev === true && entry.optional === true) {
    used.add(exception);
    continue;
  }
  refused.push(
    exception
      ? `locked ${name}@${entry.version} is ${licence}; its exception needs the lock to mark it dev and optional`
      : `locked ${name}@${entry.version} is ${licence}`,
  );
}
for (const exception of LOCK_EXCEPTIONS) {
  if (!used.has(exception)) refused.push(`the exception for ${exception.name}@${exception.version} is stale: the lock no longer needs it`);
}

if (refused.length > 0) {
  for (const why of refused) console.error(`licences: ${why}, which is not an allowed licence`);
  console.error(`licences: FAILED with ${refused.length} finding(s)`);
  process.exit(1);
}
console.log(
  `licences: ${found.length} installed and ${locked.length} locked packages, all allowed` +
    (used.size > 0 ? ` (${used.size} named lock exception: ${[...used].map((e) => `${e.name}@${e.version} ${e.licence}`).join(", ")})` : ""),
);
