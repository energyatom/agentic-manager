// @vitest-environment happy-dom
// Story 5.20 (mockups/key-seat-sheet.html §1–2; EXPERIENCE "Privilege-
// widening confirmation"): the dialog. Keep current access is primary, the
// default and focused; Return on it and Escape keep; the widening button is
// named by its effect; each effect sentence is text, never markup.
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { WideningDialog } from "./WideningDialog";

afterEach(cleanup);

const SENTENCES = [
  "Lets seat alpha reach one.example.org.",
  'Lets seat <img src="x" onerror="alert(1)"> reach **two**.example.org.',
  "Lets seat alpha reach three.example.org.",
];

function open(overrides: Partial<Parameters<typeof WideningDialog>[0]> = {}) {
  const onKeep = vi.fn();
  const onConfirm = vi.fn();
  render(
    <WideningDialog
      open
      sentences={SENTENCES}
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
    expect(items.map((li) => li.textContent)).toEqual(SENTENCES);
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

  it("disables the widening button while a confirm is on its way", () => {
    const { dialog } = open({ busy: true });
    expect(within(dialog).getByRole("button", { name: "Yes, apply all 3" }).hasAttribute("disabled")).toBe(true);
  });
});
