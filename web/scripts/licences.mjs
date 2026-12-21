// Story 5.1: the npm licence check (AD-3, AGENTS.md). Every package installed
// under node_modules, tooling included, must carry an allowed licence: MIT,
// MIT-0, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Zlib, Unicode-3.0 or
// MPL-2.0. An SPDX `A OR B` needs one of them allowed, `A AND B` needs all.
// Any other licence (0BSD included) is an owner decision, never an edit here.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ALLOWED = new Set(["MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unicode-3.0", "MPL-2.0"]);
const root = join(fileURLToPath(new URL("..", import.meta.url)), "node_modules");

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
walk(root);

const refused = found.filter((p) => !allowed(p.licence));
if (refused.length > 0) {
  for (const p of refused) console.error(`licences: ${p.name}@${p.version} is ${p.licence}, which is not an allowed licence`);
  console.error(`licences: FAILED with ${refused.length} package(s) of ${found.length}`);
  process.exit(1);
}
console.log(`licences: ${found.length} packages, all allowed`);
