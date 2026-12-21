// Story 5.1 (R15; final review UX M3): WCAG 2.2 contrast over the pairs
// DESIGN.md names. Used by the token-contrast test only; it is never
// bundled into the app.
import YAML from "yaml";

export type Theme = "light" | "dark";

/** A foreground/background pair. `fg` and `bg` are colour token names or `#RRGGBB`. */
export interface Pair {
  id: string;
  fg: string;
  bg: string;
  kind: "text" | "nontext";
  theme: Theme;
}

/** A pair DESIGN.md names that is below AA as written, with the lowest ratio the test accepts. */
export interface Waiver {
  id: string;
  /** The finding's id (`5.1-C<n>`), as the register row names it. */
  finding: string;
  /** The deferred-register row that owns the finding (`DR-<n>`). */
  register: string;
  floor: number;
  reason: string;
}

export interface TableRow {
  fg: string;
  bg: string;
  light: number | null;
  dark: number | null;
  nontext: boolean;
}

export interface Design {
  colors: Record<string, string>;
  components: Record<string, Record<string, unknown>>;
  contrastTable: TableRow[];
  /** Every colour token as one theme sees it (dark takes its `-dark` twin). */
  themeColors(theme: Theme): Record<string, string>;
}

export interface Finding {
  id: string;
  ratio: number;
  need: number;
}

export interface Evaluation {
  /** Below AA and not waived. */
  failing: Finding[];
  /** Waived, but under the waiver's floor. */
  belowFloor: Finding[];
  /** Waivers whose pair now passes. */
  staleWaivers: string[];
}

const TEXT_AA = 4.5;
const NON_TEXT_AA = 3;

function channel(value: number): number {
  const s = value / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

function luminance(hex: string): number {
  const h = hex.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((i) => channel(parseInt(h.slice(i, i + 2), 16)));
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
}

/** WCAG 2.x contrast ratio of two `#RRGGBB` colours. */
export function contrastRatio(fg: string, bg: string): number {
  const [a, b] = [luminance(fg), luminance(bg)];
  const [hi, lo] = a >= b ? [a, b] : [b, a];
  return (hi + 0.05) / (lo + 0.05);
}

const ROW =
  /^\|\s*`([a-z0-9-]+)`(?: (?:text|border))? on `([a-z0-9-]+)`(?: \(non-text\))?\s*\|\s*([\d.]+|—)\s*\|\s*([\d.]+|—)\s*\|/;

export function parseDesign(markdown: string): Design {
  const front = /^---\n([\s\S]*?)\n---\n/.exec(markdown)?.[1];
  if (front === undefined) throw new Error("DESIGN.md has no frontmatter");
  const doc = YAML.parse(front) as { colors: Record<string, string>; components: Record<string, Record<string, unknown>> };
  const contrastTable: TableRow[] = [];
  for (const line of markdown.split("\n")) {
    const m = ROW.exec(line);
    if (!m) continue;
    const num = (s: string | undefined) => (s === undefined || s === "—" ? null : Number(s));
    contrastTable.push({ fg: m[1]!, bg: m[2]!, light: num(m[3]), dark: num(m[4]), nontext: line.includes("(non-text)") });
  }
  const colors = doc.colors;
  return {
    colors,
    components: doc.components,
    contrastTable,
    themeColors(theme) {
      const out: Record<string, string> = {};
      for (const name of Object.keys(colors)) {
        if (name.endsWith("-dark")) continue;
        out[name] = theme === "dark" ? (colors[`${name}-dark`] ?? colors[name]!) : colors[name]!;
      }
      return out;
    },
  };
}

/** A token name, `{colors.name}` or `#RRGGBB` as one theme's `#RRGGBB`; undefined for anything else. */
function resolve(design: Design, value: unknown, theme: Theme): string | undefined {
  if (typeof value !== "string") return undefined;
  const tokens = design.themeColors(theme);
  const ref = /^\{colors\.([a-z0-9-]+)\}$/.exec(value)?.[1] ?? value;
  const found = tokens[ref] ?? ref;
  return /^#[0-9a-fA-F]{6}$/.test(found) ? found : undefined;
}

/** Every text and icon pair DESIGN.md names, for one theme. */
export function designPairs(design: Design, theme: Theme): Pair[] {
  const pairs: Pair[] = [];
  for (const row of design.contrastTable) {
    pairs.push({
      id: `table:${row.fg} on ${row.bg} (${theme})`,
      fg: row.fg,
      bg: row.bg,
      kind: row.nontext ? "nontext" : "text",
      theme,
    });
  }
  for (const [name, spec] of Object.entries(design.components)) {
    for (const key of Object.keys(spec)) {
      const m = /^(.*?)background(.*)$/.exec(key);
      if (!m) continue;
      const fgKey = `${m[1]}foreground${m[2]}`;
      if (!(fgKey in spec)) continue;
      pairs.push({
        id: `${name}.${key} on ${fgKey} (${theme})`,
        fg: String(spec[fgKey]),
        bg: String(spec[key]),
        kind: "text",
        theme,
      });
    }
  }
  const tints = design.components["avatar-tints"] ?? {};
  for (const [key, tint] of Object.entries(tints)) {
    if (typeof tint === "string" && tint.startsWith("#")) {
      // White initials: `on-accent` is the token that is white in both themes.
      pairs.push({ id: `avatar-tints.${key} (${theme})`, fg: "on-accent", bg: tint, kind: "text", theme });
    }
  }
  // The status dot is a graphic: 3:1 against the surface it sits on.
  const dots = design.components["status-dot"] ?? {};
  for (const [key, ref] of Object.entries(dots)) {
    const token = /^\{colors\.([a-z0-9-]+)\}$/.exec(String(ref))?.[1];
    if (!token || key === "size") continue;
    pairs.push({ id: `dot:${token} on surface (${theme})`, fg: token, bg: "surface", kind: "nontext", theme });
  }
  return pairs;
}

/** Checks `pairs` against AA (4.5:1 text, 3:1 non-text), honouring `waivers`. */
export function evaluate(design: Design, pairs: Pair[], waivers: Waiver[]): Evaluation {
  const out: Evaluation = { failing: [], belowFloor: [], staleWaivers: [] };
  for (const pair of pairs) {
    const fg = resolve(design, pair.fg, pair.theme);
    const bg = resolve(design, pair.bg, pair.theme);
    if (fg === undefined || bg === undefined) continue;
    const ratio = contrastRatio(fg, bg);
    const need = pair.kind === "text" ? TEXT_AA : NON_TEXT_AA;
    const waiver = waivers.find((w) => w.id === pair.id);
    if (ratio >= need) {
      if (waiver) out.staleWaivers.push(waiver.id);
    } else if (!waiver) {
      out.failing.push({ id: pair.id, ratio, need });
    } else if (ratio < waiver.floor) {
      out.belowFloor.push({ id: pair.id, ratio, need: waiver.floor });
    }
  }
  return out;
}

/** The `--name: value` tokens of tokens.css for one theme, whitespace removed. */
export function cssTokens(css: string, theme: Theme): Record<string, string> {
  const declarations = (block: string) => {
    const out: Record<string, string> = {};
    for (const m of block.matchAll(/--([a-z0-9-]+)\s*:\s*([^;]+);/g)) out[m[1]!] = m[2]!.replace(/\s+/g, "");
    return out;
  };
  const light = declarations(/:root\s*\{([^}]*)\}/.exec(css)?.[1] ?? "");
  if (theme === "light") return light;
  const dark = declarations(/@media \(prefers-color-scheme: dark\)\s*\{\s*:root\s*\{([^}]*)\}/.exec(css)?.[1] ?? "");
  return { ...light, ...dark };
}
