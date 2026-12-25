// Story 5.23 (register DR-432): axe for a page that Playwright has already
// read, without crashing Firefox.
import AxeBuilder from "@axe-core/playwright";
import { expect, type Page } from "@playwright/test";

/**
 * An axe builder for `page`, with every rule axe has.
 *
 * Firefox before 163 crashes when two script worlds read
 * `ariaLabelledByElements` on one element (Mozilla bug 2090055). Playwright
 * reads it in its own world, for locators and for a waiting `expect`, and axe
 * reads it in the page's. So on Firefox the page's world loses the property
 * here, and axe resolves the `aria-labelledby` attribute itself, to the same
 * elements. The bug has six sibling properties; Playwright 1.65 reads none of
 * them. Covers the main frame only (the app has no other).
 * Remove this once Playwright's Firefox is 163 or later.
 */
export async function axeFor(page: Page): Promise<AxeBuilder> {
  if (page.context().browser()?.browserType().name() === "firefox") {
    const { removed, unclear } = await page.evaluate(() => ({
      removed: Reflect.deleteProperty(Element.prototype, "ariaLabelledByElements"),
      unclear: [...document.querySelectorAll("[aria-labelledby]")]
        .map((el) => el.getAttribute("aria-labelledby") ?? "")
        .filter((ids) => !/^\S+( \S+)*$/.test(ids)),
    }));
    expect(removed, "ariaLabelledByElements is gone from the page's world").toBe(true);
    // axe and the browser read these differently: "" (also what a label set by
    // script leaves behind), and ids not separated by single plain spaces.
    expect(unclear, "aria-labelledby holds ids separated by single spaces").toEqual([]);
  }
  return new AxeBuilder({ page });
}
