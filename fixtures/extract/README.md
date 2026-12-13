# Extract fixtures (story 4.6)

Samples for the `agentic-extract __extract` child's trust tests
(`crates/am-e2e/tests/trust/rule_14_*.rs`).

- `two-column-public-domain.pdf`: one page set in two columns. The text is
  the opening of Abraham Lincoln's Gettysburg Address (1863), which is in the
  public domain. The file was written by hand for this repository and is
  redistributable under the repository's MIT licence. It has a text layer
  (Helvetica, `Tj` operators) and no images.
- `scanned-no-text-layer.pdf`: one page that holds only a 2×2 grey image,
  the way a scan without OCR looks. It has no text layer, so extraction
  returns "no text layer" (a result, not an error). It was written by hand
  for this repository (MIT).

Other inputs (zip bombs, deep and unsafe zip entries, a PDF past the page
cap, workbooks, Windows-1252 text) are built in the tests themselves.
