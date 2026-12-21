// Story 5.1 (R15; final review UX M3): the token-contrast unit test. It reads
// DESIGN.md itself, so a pair the spine names cannot drift out of AA unseen,
// and it reads tokens.css, so the CSS cannot drift from the spine.
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  contrastRatio,
  cssTokens,
  designPairs,
  evaluate,
  parseDesign,
  type Pair,
  type Theme,
  type Waiver,
} from "./contrast";

const ROOT = fileURLToPath(new URL("../../../", import.meta.url));
const DESIGN_MD = readFileSync(
  join(ROOT, "_bmad-output/initiative-agentic-manager/ux-agentic-manager/DESIGN.md"),
  "utf8",
);
const TOKENS_CSS = readFileSync(join(ROOT, "web/src/styles/tokens.css"), "utf8");
const THEMES: Theme[] = ["light", "dark"];

// Pairs the shell draws that DESIGN.md does not name as a pair: token on
// token, both themes. Light `ink-3` on `sidebar` is 4.18:1 and is not used.
const SHELL_PAIRS: Array<[string, string]> = [
  ["ink", "bg"],
  ["ink-2", "bg"],
  ["ink", "surface"],
  ["ink-2", "surface"],
  ["ink-3", "surface"],
  ["ink", "sidebar"],
  ["ink-2", "sidebar"],
  ["accent", "accent-soft"],
  ["err", "surface"],
  ["accent", "surface"],
  ["warn", "warn-fill"],
  ["err", "err-fill"],
];

// Pairs DESIGN.md names that are below AA as written. Each is a finding for
// the UX owner (reported in the story's PR), recorded here with its floor:
// the test fails if the ratio falls under the floor, and fails when the
// waiver is no longer needed, so a waiver cannot outlive the problem.
const WAIVED: Waiver[] = [
  {
    id: "dot:warn-dot on surface (light)",
    finding: "5.1-C1",
    register: "DR-411",
    floor: 2.3,
    reason:
      "the amber status dot is a graphic that always sits beside its status word (WCAG 1.4.11 exempts it; EXPERIENCE: colour is never the only signal); DESIGN.md names the colour #E59A00, 2.35:1 on surface",
  },
  {
    id: "button-destructive-confirm.background on foreground (dark)",
    finding: "5.1-C2",
    register: "DR-411",
    floor: 2.3,
    reason:
      "DESIGN.md gives the destructive confirm a literal #FFFFFF label on err, whose dark twin #FF7B72 is 2.4:1; story 5.20 draws this button and must not ship it until the pair passes",
  },
];

// A finding with no waiver: light `ink-3` on `sidebar` is 4.18:1, while
// DESIGN.md's Neutrals paragraph says `ink-3` still passes AA for small text
// and the mockup sets the sidebar's TEAMS caption in it. The shell avoids the
// pair (the caption is `ink-2`), so nothing is waived; the register row still
// owns it for Sofia.
const UNWAIVED_FINDINGS = [{ finding: "5.1-C3", register: "DR-411" }];

function allPairs(theme: Theme): Pair[] {
  const design = parseDesign(DESIGN_MD);
  const shell: Pair[] = SHELL_PAIRS.map(([fg, bg]) => ({
    id: `shell:${fg} on ${bg} (${theme})`,
    fg,
    bg,
    kind: "text" as const,
    theme,
  }));
  return [...designPairs(design, theme), ...shell];
}

describe("DESIGN.md contrast pairs (WCAG 2.2 AA)", () => {
  it("computes the ratios DESIGN.md prints", () => {
    expect(contrastRatio("#1D1D1F", "#FFFFFF")).toBeCloseTo(16.8, 0);
    expect(contrastRatio("#F2F2F5", "#1E1E21")).toBeCloseTo(14.9, 0);
    expect(contrastRatio("#FFFFFF", "#000000")).toBeCloseTo(21, 5);
  });

  for (const theme of THEMES) {
    it(`every named text and icon pair passes in ${theme} (the amber status dot included)`, () => {
      const pairs = allPairs(theme);
      expect(pairs.length).toBeGreaterThan(30);
      const ids = pairs.map((p) => p.id);
      expect(ids.some((i) => i.startsWith("dot:warn-dot"))).toBe(true);
      expect(ids.some((i) => i.startsWith("table:ink-3 on surface"))).toBe(true);
      expect(ids.some((i) => i.startsWith("avatar-tints."))).toBe(true);
      const out = evaluate(parseDesign(DESIGN_MD), pairs, WAIVED);
      expect(out.failing, JSON.stringify(out.failing, null, 1)).toEqual([]);
      expect(out.belowFloor).toEqual([]);
      expect(out.staleWaivers).toEqual([]);
    });
  }

  it("prints the same ratios as it computes (the Contrast table is not stale)", () => {
    const design = parseDesign(DESIGN_MD);
    const rows = design.contrastTable;
    expect(rows.length).toBeGreaterThan(6);
    for (const theme of THEMES) {
      const colors = design.themeColors(theme);
      for (const row of rows) {
        const printed = theme === "light" ? row.light : row.dark;
        if (printed === null) continue;
        const computed = contrastRatio(colors[row.fg]!, colors[row.bg]!);
        expect(Math.abs(printed - computed), `${row.fg} on ${row.bg} (${theme}): printed ${printed}, computed ${computed}`).toBeLessThan(0.2);
      }
    }
  });

  it("fails when a pair is lowered below AA", () => {
    const lowered = DESIGN_MD.replace("ink-3: '#707075'", "ink-3: '#9A9AA0'");
    expect(lowered).not.toBe(DESIGN_MD);
    const design = parseDesign(lowered);
    const out = evaluate(design, designPairs(design, "light"), WAIVED);
    expect(out.failing.map((f) => f.id)).toContain("table:ink-3 on surface (light)");
    const darkened = DESIGN_MD.replace("on-accent: '#FFFFFF'", "on-accent: '#9FC3FF'");
    const lighter = parseDesign(darkened);
    const result = evaluate(lighter, designPairs(lighter, "light"), WAIVED);
    expect(result.failing.map((f) => f.id)).toContain("button-primary.background on foreground (light)");
  });

  it("fails when a waived pair gets worse, and when a waiver is not needed", () => {
    const design = parseDesign(DESIGN_MD);
    const pairs = designPairs(design, "light");
    const dot = WAIVED[0]!;
    const worse = evaluate(design, pairs, [{ ...dot, floor: 3 }]);
    expect(worse.belowFloor.map((f) => f.id)).toContain(dot.id);
    const needless = evaluate(design, pairs, [
      ...WAIVED,
      { id: "table:ink on surface (light)", finding: "x", register: "x", floor: 1, reason: "not needed" },
    ]);
    expect(needless.staleWaivers).toContain("table:ink on surface (light)");
  });
});

describe("tokens.css follows DESIGN.md", () => {
  for (const theme of THEMES) {
    it(`has every colour token of ${theme} with DESIGN.md's value`, () => {
      const design = parseDesign(DESIGN_MD);
      const css = cssTokens(TOKENS_CSS, theme);
      const want = design.themeColors(theme);
      expect(Object.keys(want).length).toBeGreaterThan(20);
      for (const [name, value] of Object.entries(want)) {
        expect(css[name]?.toLowerCase(), `--${name} (${theme})`).toBe(value.toLowerCase().replace(/\s+/g, ""));
      }
    });
  }

  it("follows the OS, with reduced motion and increased contrast honoured", () => {
    expect(TOKENS_CSS).toContain("color-scheme: light dark");
    expect(TOKENS_CSS).toContain("prefers-color-scheme: dark");
    expect(TOKENS_CSS).toContain("prefers-reduced-motion: reduce");
    expect(TOKENS_CSS).toContain("prefers-contrast: more");
  });
});

// Round 2 (owner check, 2026-12-21): in dark mode the pairing-code box was
// nearly invisible. DESIGN.md draws an input with a `control` border, which is
// "3:1 non-text" (its Neutrals paragraph). The shell draws it as a border in
// `control` around a `surface` fill, on the panel's `surface`, at the line
// width (not the hairline width, which a 1x screen paints as a faint 1px).
describe("the sign-in input is visible in both themes (non-text 3:1, no waiver)", () => {
  const SHELL_CSS = readFileSync(join(ROOT, "web/src/styles/shell.css"), "utf8");
  const rule = (selector: string): string => {
    const m = new RegExp(`(^|\\n)${selector.replace(".", "\\.")}\\s*\\{([^}]*)\\}`).exec(SHELL_CSS);
    expect(m, `${selector} is a rule of shell.css`).not.toBeNull();
    return m![2]!;
  };
  const declared = (block: string, property: string): string =>
    new RegExp(`(^|[\\s;])${property}\\s*:\\s*([^;]+);`).exec(block)?.[2]?.trim() ?? "";

  for (const theme of THEMES) {
    it(`has a border of at least 3:1 against the panel and against its own fill (${theme})`, () => {
      const design = parseDesign(DESIGN_MD);
      const colors = design.themeColors(theme);
      const border = declared(rule(".field"), "border");
      const fill = declared(rule(".field"), "background");
      const panel = declared(rule(".panel"), "background");
      const token = (value: string) => /var\(--([a-z0-9-]+)\)/.exec(value)?.[1] ?? "";
      expect(border, "border").toMatch(/^var\(--line-width\) solid var\(--control\)$/);
      expect(contrastRatio(colors[token(border.split("solid")[1]!)]!, colors[token(panel)]!), "border on panel").toBeGreaterThanOrEqual(3);
      expect(contrastRatio(colors[token(border.split("solid")[1]!)]!, colors[token(fill)]!), "border on fill").toBeGreaterThanOrEqual(3);
      // The same pair through the checker, with no waiver.
      const pairs: Pair[] = [{ id: `field:control on surface (${theme})`, fg: "control", bg: "surface", kind: "nontext", theme }];
      expect(evaluate(design, pairs, []).failing).toEqual([]);
    });
  }

  it("draws the border at the line width, which is not the hairline width", () => {
    const css = cssTokens(TOKENS_CSS, "light");
    expect(css["line-width"]).toBe("1px");
    expect(css["hairline-width"]).not.toBe(css["line-width"]);
  });
});

// Story 5.20 (DR-411, decision (b)): the confirmation dialog draws Keep
// current access as `button-primary` and the widening button as
// `button-secondary` (the mockup's secondary button), never DESIGN.md's
// `button-destructive-confirm`, whose dark pair is 5.1-C2. Each pair it
// draws must pass AA in both themes with no waiver.
const DIALOG_PAIRS: Array<{ id: string; fg: string; bg: string; kind: "text" | "nontext" }> = [
  { id: "keep (button-primary)", fg: "on-accent", bg: "accent-fill", kind: "text" },
  { id: "widening (button-secondary)", fg: "ink", bg: "surface", kind: "text" },
  { id: "widening border (button-secondary)", fg: "control", bg: "surface", kind: "nontext" },
  { id: "title and sentences", fg: "ink", bg: "surface", kind: "text" },
  { id: "Return line and lead", fg: "ink-2", bg: "surface", kind: "text" },
  { id: "refusal", fg: "err", bg: "err-fill", kind: "text" },
  { id: "banner", fg: "warn", bg: "warn-fill", kind: "text" },
  { id: "list well", fg: "ink", bg: "surface-2", kind: "text" },
  // Security review round 1, M1: the untrusted well (DESIGN "Untrusted
  // well"): its sentences in `ink-2`, its label in `warn`. The 3px edge is
  // decorative; the label says what the well means.
  { id: "untrusted sentence", fg: "ink-2", bg: "untrusted", kind: "text" },
  { id: "untrusted label", fg: "warn", bg: "untrusted", kind: "text" },
];

describe("the confirmation dialog's colours (story 5.20, DR-411)", () => {
  for (const theme of THEMES) {
    it(`passes AA in ${theme} with no waiver`, () => {
      const design = parseDesign(DESIGN_MD);
      const pairs: Pair[] = DIALOG_PAIRS.map((p) => ({ ...p, id: `dialog:${p.id} (${theme})`, theme }));
      const out = evaluate(design, pairs, []);
      expect(out.failing, JSON.stringify(out.failing, null, 1)).toEqual([]);
      // Every pair resolved to two colours (a typo would be skipped silently).
      const tokens = design.themeColors(theme);
      for (const p of DIALOG_PAIRS) expect([tokens[p.fg], tokens[p.bg]].every(Boolean), p.id).toBe(true);
    });
  }

  it("never paints with the destructive confirm's red", () => {
    const css = readFileSync(join(ROOT, "web/src/confirm/confirm.css"), "utf8");
    expect(css).toContain(".widening-dialog");
    // `err` appears only as the refusal's words (on `err-fill`), never as a fill.
    expect(css).not.toMatch(/background[^;]*var\(--err\)/);
    expect(css).not.toContain("destructive");
  });

  it("draws the untrusted well with DESIGN.md's untrusted tokens (security review round 1, M1)", () => {
    const css = readFileSync(join(ROOT, "web/src/confirm/confirm.css"), "utf8");
    const block = (selector: string) => {
      const m = new RegExp(`${selector.replace(/\./g, "\\.")}\\s*\\{([^}]*)\\}`).exec(css);
      expect(m, `${selector} is a rule of confirm.css`).not.toBeNull();
      return m![1]!;
    };
    const well = block(".untrusted-well");
    expect(well).toMatch(/background[^;]*var\(--untrusted\)/);
    expect(well).toMatch(/border-left:[^;]*var\(--untrusted-edge\)/);
    expect(block(".untrusted-label")).toMatch(/color:\s*var\(--warn\)/);
    const text = block(".untrusted-text");
    expect(text).toMatch(/color:\s*var\(--ink-2\)/);
    expect(text).toMatch(/var\(--font-mono\)/);
  });
});

describe("no literal colours or sizes outside the tokens", () => {
  const SRC = join(ROOT, "web/src");
  const files: string[] = [];
  const walk = (dir: string) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) {
        if (name !== "generated") walk(path);
      } else if (/\.(css|tsx?)$/.test(name) && !/\.test\./.test(name) && name !== "tokens.css") {
        files.push(path);
      }
    }
  };
  walk(SRC);

  it("scans the app's own files", () => {
    expect(files.length).toBeGreaterThan(5);
  });

  it("finds no hex or rgb colour and no px length (media queries aside)", () => {
    const found: string[] = [];
    for (const file of files) {
      readFileSync(file, "utf8")
        .split("\n")
        .forEach((line, i) => {
          if (/^\s*(\/\/|\/\*|\*)/.test(line) || line.includes("@media")) return;
          if (/(^|[^&\w])#[0-9a-fA-F]{3,8}\b/.test(line) || /\b(rgba?|hsla?)\(/.test(line) || /\b\d*\.?\d+px\b/.test(line)) {
            found.push(`${file.slice(SRC.length)}:${i + 1}: ${line.trim()}`);
          }
        });
    }
    expect(found).toEqual([]);
  });

  it("names, for each waiver and unwaived finding, its finding id and a register row that holds both", () => {
    const register = readFileSync(join(ROOT, "docs/deferred-register.md"), "utf8");
    const findings = [...WAIVED, ...UNWAIVED_FINDINGS];
    expect(findings.length).toBeGreaterThanOrEqual(3);
    for (const w of findings) {
      expect(w.finding, "finding id").toMatch(/^5\.1-C\d+$/);
      expect(w.register, "register id").toMatch(/^DR-\d+$/);
      const row = register.split("\n").find((line) => line.startsWith(`| ${w.register} |`));
      expect(row, `${w.register} is a row of docs/deferred-register.md`).toBeDefined();
      expect(row, `${w.register} names ${w.finding}`).toContain(w.finding);
      expect(row, `${w.register} is open`).toMatch(/\| open \|$/);
    }
    for (const w of WAIVED) expect(w.reason.length).toBeGreaterThan(40);
  });

  it("uses the system font only: no remote font, image or script", () => {
    for (const file of files) {
      const text = readFileSync(file, "utf8");
      expect(text, file).not.toMatch(/@import|@font-face|https?:\/\//);
    }
  });
});
