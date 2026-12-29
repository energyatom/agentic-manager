# dom_smoothie 0.19.0

Pinned `=0.19.0` (MIT; story 12.1, AD-39). A port of Readability: it finds a
page's main content. Used only in `am-extract/src/html.rs`, inside the
sandboxed `agentic-extract __extract` child.

## JSON-LD stays off (DR-513)

It reads a page's JSON-LD with gjson 0.8.1, which is unmaintained and has
open unsoundness. So:

- `Config { disable_json_ld: true, .. }`, always. `parse()` then never calls
  its JSON-LD reader.
- `Readability::parse_json_ld` is public and ignores the setting. Never call
  it. `connectors_html_crates.rs` looks for the name in the source.
- `rule_14_web_pages.rs` reads a page whose title and text stand only in its
  JSON-LD, and one with a malformed `\u` escape. It fails when the switch is
  turned off.

Look at this again when dom_smoothie drops gjson.

## What we use

- `Readability::new(html, document_url, Some(config))?.parse()?` gives an
  `Article`. We take `title` and `content` (HTML, turned into Markdown by
  htmd).
- `ReadabilityError::GrabFailed` means it found no article. That is common
  for a page that is mostly a table, so the whole body is used instead.

## Watch out

- It parses the page again and its passes recurse over the tree, so the depth
  is measured before it runs.
- It retries with looser rules when it finds little text, each time over the
  whole page. The child's time limit covers it.
- `max_elements_to_parse` is left at 0 (no limit): the child's caps decide.

## Do not

- Do not let its types into `am-domain` or a port signature (AD-5).
