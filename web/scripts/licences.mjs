// Story 5.1: the npm licence check (AD-3, AGENTS.md). Every package, tooling
// included, must carry an allowed licence: MIT, MIT-0, Apache-2.0,
// BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0, MPL-2.0 or 0BSD (owner
// decision 2026-12-21). An SPDX `A OR B` needs one of them allowed, `A AND B`
// needs all. Any other licence is an owner decision, never an edit of ALLOWED
// here.
//
// Two scans (review round 1): the packages installed under node_modules, and
// every package package-lock.json lists. The second sees packages that only
// install on another platform (an optional wasm32 fallback, say), which the
// first cannot on this Mac or in CI.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ALLOWED = new Set(["MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unicode-3.0", "MPL-2.0", "0BSD"]);

// LICENCES_WEB_DIR points the scan at another folder (the script's own test).
const web = process.env.LICENCES_WEB_DIR ?? fileURLToPath(new URL("..", import.meta.url));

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
if (locked.length === 0) refused.push("package-lock.json lists no packages (an empty or damaged lock file)");
for (const [path, entry] of locked) {
  const name = entry.name ?? path.replace(/^.*node_modules\//, "");
  const licence = licenceOf(entry);
  if (!allowed(licence)) refused.push(`locked ${name}@${entry.version} is ${licence}`);
}

if (refused.length > 0) {
  for (const why of refused) console.error(`licences: ${why}, which is not an allowed licence`);
  console.error(`licences: FAILED with ${refused.length} finding(s)`);
  process.exit(1);
}
console.log(`licences: ${found.length} installed and ${locked.length} locked packages, all allowed`);
