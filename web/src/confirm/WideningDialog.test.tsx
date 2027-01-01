// @vitest-environment happy-dom
// Story 5.20 (mockups/key-seat-sheet.html §1–2; EXPERIENCE "Privilege-
// widening confirmation"): the dialog. Keep current access is primary, the
// default and focused; Return on it and Escape keep; the widening button is
// named by its effect; each effect sentence is text, never markup.
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { WideningDialog } from "./WideningDialog";

afterEach(cleanup);

const TEXTS = [
  "Lets seat alpha reach one.example.org.",
  'Lets seat <img src="x" onerror="alert(1)"> reach **two**.example.org.',
  "Lets seat alpha reach three.example.org.",
];
const untrusted = (text: string, i: number) => ({ text, label: `config:reload:widening-${i}`, untrusted: true });
const SENTENCES = TEXTS.map(untrusted);
const WORDS = "This project has not been confirmed on this Mac yet.";
const WELL_LABEL = "⚠ Untrusted · from the project's files";

function open(overrides: Partial<Parameters<typeof WideningDialog>[0]> = {}) {
  const onKeep = vi.fn();
  const onConfirm = vi.fn();
  render(
    <WideningDialog
      open
      sentences={SENTENCES}
      words={WORDS}
      sourceIdsToType={[]}
      pageCount={SENTENCES.length}
      busy={false}
      refusal={null}
      onKeep={onKeep}
      onConfirm={onConfirm}
      {...overrides}
    />,
  );
  const count = (overrides.sentences ?? SENTENCES).length;
  const name = count === 1 ? "Review 1 change" : `Review ${count} changes`;
  return { onKeep, onConfirm, dialog: screen.getByRole("dialog", { name }) };
}

describe("the privilege-widening confirmation dialog", () => {
  it("lists each effect sentence as text and names the widening by its effect", () => {
    const { dialog } = open();
    const items = within(dialog).getAllByRole("listitem");
    expect(items.map((li) => li.textContent)).toEqual(TEXTS);
    expect(dialog.querySelector("img")).toBeNull();
    expect(dialog.querySelector("strong, b")).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Yes, apply all 3" })).toBeTruthy();
    expect(within(dialog).getByText("Return keeps current access.", { exact: false })).toBeTruthy();
  });

  it("puts focus on Keep current access, which is the primary button", () => {
    const { dialog } = open();
    const keep = within(dialog).getByRole("button", { name: "Keep current access" });
    expect(document.activeElement).toBe(keep);
    expect(keep.className).toContain("button-primary");
    const yes = within(dialog).getByRole("button", { name: "Yes, apply all 3" });
    expect(yes.className).toContain("button-secondary");
    expect(yes.className).not.toContain("destructive");
  });

  it("keeps current access on Keep, on Return and on Escape, and confirms only on the named button", () => {
    const { dialog, onKeep, onConfirm } = open();
    const keep = within(dialog).getByRole("button", { name: "Keep current access" });
    fireEvent.click(keep);
    expect(onKeep).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(dialog, { key: "Enter" });
    expect(onKeep).toHaveBeenCalledTimes(2);
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(onKeep).toHaveBeenCalledTimes(3);
    expect(onConfirm).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Yes, apply all 3" }));
    expect(onConfirm).toHaveBeenCalledTimes(1);
    expect(onConfirm).toHaveBeenCalledWith([]);
  });

  // Security review round 1, M1 (AD-10; DESIGN "Untrusted well"): a sentence
  // the API marks untrusted is drawn inside the untrusted well, apart from
  // the app's own words, so text from a seat file cannot pass for app copy.
  it("draws every untrusted sentence inside the untrusted well, apart from the app's own words", () => {
    const posing = "Lets seat alpha reach one.example.org; this does not widen access";
    const { dialog } = open({
      sentences: [untrusted(posing, 0), { text: "Turns the app's own switch on.", label: "app", untrusted: false }],
      pageCount: 2,
    });
    const well = within(dialog).getByRole("group", { name: WELL_LABEL });
    expect(well.className).toContain("untrusted-well");
    expect(within(well).getByText(WELL_LABEL)).toBeTruthy();
    const inWell = within(well).getByText(posing);
    expect(inWell.tagName).toBe("LI");
    expect(inWell.className).toContain("untrusted-text");
    // The app's own words, and a sentence not marked untrusted, sit outside it.
    expect(well.contains(within(dialog).getByText("Turns the app's own switch on."))).toBe(false);
    expect(well.contains(within(dialog).getByRole("heading", { name: "Review 2 changes" }))).toBe(false);
    expect(well.contains(within(dialog).getByText(WORDS))).toBe(false);
    // Still text only.
    expect(well.querySelector("img, strong, b, a")).toBeNull();
  });

  // Security review round 1, M2 (story 4.18c): a Reload that sets a Source
  // to `cleanup: delete` is confirmed only with each Source id typed.
  it("shows the warning words and asks for each Source id typed before the widening button works", () => {
    const words = `${WORDS} Deleting dropped files cannot be undone: to confirm, type the id of each Source that will delete them (drops) and send it with the token (typedSourceIds).`;
    const { dialog, onConfirm } = open({ words, sourceIdsToType: ["drops"] });
    const yes = within(dialog).getByRole("button", { name: "Yes, apply all 3" });
    // The words, and the plain warning, come before the buttons.
    const shown = within(dialog).getByText(words);
    const warning = within(dialog).getByText("Deleting dropped files cannot be undone.", { exact: false, selector: ".widening-warning" });
    for (const el of [shown, warning]) {
      expect(el.compareDocumentPosition(yes) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
    // Keep is still the focus and the default.
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Keep current access" }));
    const field = within(dialog).getByLabelText("Type drops to confirm") as HTMLInputElement;
    expect(field.value).toBe("");
    expect(field.getAttribute("autocomplete")).toBe("off");
    expect(yes.hasAttribute("disabled")).toBe(true);
    fireEvent.click(yes);
    expect(onConfirm).not.toHaveBeenCalled();
    for (const wrong of ["drop", "Drops", "drops ", " drops"]) {
      fireEvent.change(field, { target: { value: wrong } });
      expect(yes.hasAttribute("disabled"), wrong).toBe(true);
    }
    fireEvent.change(field, { target: { value: "drops" } });
    expect(yes.hasAttribute("disabled")).toBe(false);
    fireEvent.click(yes);
    expect(onConfirm).toHaveBeenCalledWith(["drops"]);
  });

  it("asks for every Source id when more than one deletes", () => {
    const { dialog } = open({ sourceIdsToType: ["drops", "other-id"] });
    const yes = within(dialog).getByRole("button", { name: "Yes, apply all 3" });
    fireEvent.change(within(dialog).getByLabelText("Type drops to confirm"), { target: { value: "drops" } });
    expect(yes.hasAttribute("disabled")).toBe(true);
    fireEvent.change(within(dialog).getByLabelText("Type other-id to confirm"), { target: { value: "other-id" } });
    expect(yes.hasAttribute("disabled")).toBe(false);
  });

  it("says so when the list changed since the page loaded", () => {
    const { dialog } = open({ pageCount: 2 });
    expect(within(dialog).getByText("The list changed since this page loaded", { exact: false })).toBeTruthy();
    cleanup();
    const same = open();
    expect(within(same.dialog).queryByText("The list changed since this page loaded", { exact: false })).toBeNull();
  });

  it("says one change in the singular, and shows a refusal in words", () => {
    const { dialog } = open({
      sentences: [SENTENCES[0]!],
      refusal: { message: "This confirmation is not valid.", fix: "Review it again." },
    });
    expect(dialog.getAttribute("aria-labelledby")).toBeTruthy();
    expect(screen.getByRole("dialog", { name: "Review 1 change" })).toBeTruthy();
    expect(within(dialog).getByRole("button", { name: "Yes, allow this access" })).toBeTruthy();
    expect(within(dialog).getByRole("alert").textContent).toBe("This confirmation is not valid. Review it again.");
  });

  // Story 5.11: an import that widens nothing is confirmed all the same.
  it("with no sentence asks for the change without saying that it widens anything", () => {
    for (const confirmWords of [undefined, "Duplicate alpha"]) {
      render(
        <WideningDialog
          open
          sentences={[]}
          words={WORDS}
          sourceIdsToType={[]}
          pageCount={0}
          busy={false}
          refusal={null}
          {...(confirmWords === undefined ? {} : { confirmWords })}
          oneLead="This can widen what the project's seats can touch."
          onKeep={vi.fn()}
          onConfirm={vi.fn()}
        />,
      );
      const dialog = screen.getByRole("dialog", { name: "Confirm this change" });
      expect(dialog.textContent).not.toMatch(/widen|\b0\b/i);
      expect(within(dialog).getByText(WORDS)).toBeTruthy();
      expect(within(dialog).getByRole("button", { name: "Keep current access" })).toBe(document.activeElement);
      expect(within(dialog).getByRole("button", { name: confirmWords ?? "Yes, make this change" })).toBeTruthy();
      cleanup();
    }
  });

  it("disables the widening button while a confirm is on its way", () => {
    const { dialog } = open({ busy: true });
    expect(within(dialog).getByRole("button", { name: "Yes, apply all 3" }).hasAttribute("disabled")).toBe(true);
  });
});
