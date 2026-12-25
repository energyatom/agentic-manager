// THROWAWAY (story 5.23), never merged. axe-core's readable source, changed to
// write what it is about to do to the process's stdout with `dump()`, which is
// synchronous: the last line written before a crash is the call that crashed.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

const AXE = resolve(import.meta.dirname, "../node_modules/axe-core/axe.js");

/** Runs in the page, before axe: `level` "rules" logs rules and checks only, "all" logs native DOM calls too. */
function prologue(level: string): void {
  const w = window as unknown as Record<string, any>;
  const out = (line: string) => {
    if (typeof w.dump === "function") w.dump(`AXT ${line}\n`);
    else w.__axt = (w.__axt ?? 0) + 1;
  };
  const show = (v: unknown): string => {
    if (v instanceof Element) return `<${v.tagName.toLowerCase()}#${v.id}.${String(v.getAttribute("class"))} in=${v.isConnected}>`;
    if (v instanceof Node) return `<${v.nodeName}>`;
    return typeof v === "string" || typeof v === "number" || v === null ? String(v).slice(0, 60) : typeof v;
  };
  w.__axtOut = out;
  w.__axtShow = show;
  out(`start ${location.pathname} active=${document.activeElement?.tagName} animations=${document.getAnimations().length} dark=${matchMedia("(prefers-color-scheme: dark)").matches}`);
  if (level !== "all" || w.__axtWrapped) return;
  w.__axtWrapped = true;
  let inside = false;
  const log = (name: string, self: unknown, args: unknown[]) => {
    if (inside) return;
    inside = true;
    const from = (new Error().stack ?? "").split("\n").slice(2, 5).map((l) => l.replace(/debugger eval code|https?:\S*?(?=:\d)/g, "")).join(" < ");
    out(`${name} on ${show(self)} (${args.map(show).join(", ")}) @ ${from}`);
    inside = false;
  };
  const style = w.getComputedStyle;
  w.getComputedStyle = function (...args: unknown[]) {
    log("getComputedStyle", null, args);
    const real = style.apply(window, args);
    return new Proxy(real, {
      get(target, key) {
        log(`style[${String(key)}]`, args[0], [args[1] ?? ""]);
        const value = Reflect.get(target, key, target);
        if (typeof value !== "function") return value;
        return (...inner: unknown[]) => {
          log(`style.${String(key)}`, args[0], inner);
          return value.apply(target, inner);
        };
      },
    });
  };
  const wanted = /^(HTML|SVG|CSS|DOM|Node|Element|Document|Range|ShadowRoot|Text|CharacterData|Attr|NamedNodeMap|StyleSheet|Media|Selection|TreeWalker|EventTarget)/;
  for (const name of Object.getOwnPropertyNames(window)) {
    if (!wanted.test(name)) continue;
    let proto: object | undefined;
    try {
      proto = w[name]?.prototype;
    } catch {
      continue;
    }
    if (!proto) continue;
    for (const key of Object.getOwnPropertyNames(proto)) {
      const d = Object.getOwnPropertyDescriptor(proto, key);
      if (!d?.configurable || key === "constructor") continue;
      const label = `${name}.${key}`;
      if (typeof d.value === "function") {
        const real = d.value;
        d.value = function (this: unknown, ...args: unknown[]) {
          log(label, this, args);
          return real.apply(this, args);
        };
      } else if (d.get) {
        const real = d.get;
        d.get = function (this: unknown) {
          log(label, this, []);
          return real.call(this);
        };
      } else continue;
      try {
        Object.defineProperty(proto, key, d);
      } catch {
        // Not every property can be replaced.
      }
    }
  }
}

function swap(source: string, from: string, to: string): string {
  if (source.split(from).length !== 2) throw new Error(`axe-core changed: ${from}`);
  return source.replace(from, () => to);
}

/** The changed source, for `new AxeBuilder({ page, axeSource })`. */
export function tracedAxe(level: "rules" | "all"): string {
  let source = readFileSync(AXE, "utf8");
  source = swap(
    source,
    "Check.prototype.run = function run(node, options, context, resolve, reject) {",
    "Check.prototype.run = function run(node, options, context, resolve, reject) { window.__axtOut('check ' + this.id + ' ' + window.__axtShow(node.actualNode));",
  );
  source = swap(
    source,
    "Rule.prototype.run = function run2(context) {",
    "Rule.prototype.run = function run2(context) { window.__axtOut('rule ' + this.id);",
  );
  return `(${prologue.toString()})(${JSON.stringify(level)});\n${source}`;
}
