// @vitest-environment happy-dom
// Story 5.3 (key-states-keyboard.html §1 Config changed on disk; EXPERIENCE
// State Patterns): "seats/alpha.md changed outside the app." with Reload and
// Show diff, unsaved edits kept as a conflict in the diff, and an invalid
// file's file:line fix. There is no silent reload. Written first.
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OutsideDto } from "../api/generated/OutsideDto";
import { ConfigBanner } from "./ConfigBanner";

const CLEAN: OutsideDto = { state: "clean", files: [], words: "", diff: null, problems: [] };
const CHANGED: OutsideDto = {
  state: "changed",
  files: ["seats/alpha.md"],
  words: "",
  diff: { text: "--- seats/alpha.md\n+++ seats/alpha.md\n-goal: Mine.\n+goal: Theirs.", label: "config:outside:diff", untrusted: true },
  problems: [],
};
const INVALID: OutsideDto = {
  state: "invalid",
  files: ["seats/alpha.md"],
  words: "",
  diff: null,
  problems: [
    { file: "seats/alpha.md", line: 3, message: "the frontmatter is not valid YAML", fix: "Close the bracket on line 3." },
    { file: "seats/beta.md", line: 1, message: "schema_version is missing", fix: "Add schema_version: 2." },
  ],
};

afterEach(cleanup);

function show(outside: OutsideDto | null, extra: Partial<Parameters<typeof ConfigBanner>[0]> = {}) {
  const onReload = vi.fn();
  render(<ConfigBanner outside={outside} conflicts={[]} busy={false} refusal={null} onReload={onReload} {...extra} />);
  return { onReload };
}

describe("the banner for a file changed outside the app", () => {
  it("shows nothing when nothing changed, or when the state is unknown", () => {
    show(CLEAN);
    expect(screen.queryByRole("region")).toBeNull();
    cleanup();
    show(null);
    expect(screen.queryByRole("region")).toBeNull();
  });

  it("names the file in words, with Reload and Show diff and no silent reload", () => {
    const { onReload } = show(CHANGED);
    const banner = screen.getByRole("region", { name: "Config changed on disk" });
    expect(banner.textContent).toContain("seats/alpha.md changed outside the app.");
    expect(within(banner).getAllByRole("button").map((b) => b.textContent)).toEqual(["Reload", "Show diff"]);
    expect(onReload).not.toHaveBeenCalled();
    fireEvent.click(within(banner).getByRole("button", { name: "Reload" }));
    expect(onReload).toHaveBeenCalledTimes(1);
  });

  it("counts several files and names them", () => {
    show({ ...CHANGED, files: ["seats/a.md", "seats/b.md", "workflows/f.yaml"] });
    const banner = screen.getByRole("region", { name: "Config changed on disk" });
    expect(banner.textContent).toContain("3 files changed outside the app: seats/a.md, seats/b.md, workflows/f.yaml.");
  });

  it("Show diff opens the change as untrusted text, and Esc closes it", () => {
    show(CHANGED);
    fireEvent.click(screen.getByRole("button", { name: "Show diff" }));
    const dialog = screen.getByRole("dialog", { name: "What changed outside the app" });
    const well = within(dialog).getByRole("group");
    expect(well.className).toContain("untrusted-well");
    expect(well.textContent).toContain("-goal: Mine.");
    expect(well.textContent).toContain("+goal: Theirs.");
    fireEvent.keyDown(dialog, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says what happens to a kept edit now, not 'make the edit again'", () => {
    show(CHANGED, { conflicts: [{ file: "seats/alpha.md", label: "Instructions", value: "Mine." }] });
    fireEvent.click(screen.getByRole("button", { name: "Show diff" }));
    const dialog = screen.getByRole("dialog", { name: "What changed outside the app" });
    expect(dialog.textContent).not.toContain("make the edit again");
    expect(dialog.textContent).toContain("Reload keeps it in its field");
  });

  it("keeps unsaved edits as a conflict and shows them beside the diff", () => {
    show(CHANGED, { conflicts: [{ file: "seats/alpha.md", label: "Instructions", value: "My unsaved words." }] });
    fireEvent.click(screen.getByRole("button", { name: "Show diff" }));
    const dialog = screen.getByRole("dialog", { name: "What changed outside the app" });
    expect(dialog.textContent).toContain("Your unsaved edit to Instructions in seats/alpha.md");
    expect(dialog.textContent).toContain("My unsaved words.");
    expect(dialog.textContent).toContain("kept here");
  });

  it("says a refused Reload in the server's words", () => {
    show(CHANGED, { refusal: "Nothing was taken in: company.yaml changed too." });
    expect(screen.getByRole("alert").textContent).toContain("Nothing was taken in");
  });

  it("disables Reload while one is under way", () => {
    show(CHANGED, { busy: true });
    expect((screen.getByRole("button", { name: "Reload" }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("the banner for a file that is not valid", () => {
  it("lists each problem as file:line with its fix, and offers no Reload", () => {
    show(INVALID);
    const banner = screen.getByRole("region", { name: "Config changed on disk" });
    expect(banner.textContent).toContain("seats/alpha.md:3");
    expect(banner.textContent).toContain("the frontmatter is not valid YAML");
    expect(banner.textContent).toContain("Close the bracket on line 3.");
    expect(banner.textContent).toContain("seats/beta.md:1");
    expect(within(banner).queryByRole("button", { name: "Reload" })).toBeNull();
    expect(within(banner).getByRole("alert")).toBeTruthy();
  });

  it("still says an unsaved edit was kept, so the conflict is not hidden", () => {
    show(INVALID, { conflicts: [{ file: "seats/alpha.md", label: "Instructions", value: "Mine." }] });
    const banner = screen.getByRole("region", { name: "Config changed on disk" });
    expect(banner.textContent).toContain("An edit of yours was not saved because of this");
  });
});
