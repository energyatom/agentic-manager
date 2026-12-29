# scraper 0.29.0

Pinned `=0.29.0`, `default-features = false, features = ["errors"]` (ISC;
story 12.1, AD-39). The default features add a command-line program's
dependencies. Used only in `am-extract/src/html.rs`, inside the sandboxed
`agentic-extract __extract` child. It parses with html5ever and keeps the
tree in ego-tree.

## What we use

- `Html::parse_document(&str)`: never fails; broken markup is repaired as a
  browser does.
- `Html::tree` and `ElementRef::wrap`: our own walk over the nodes, with a
  stack we hold, for the depth, the tables and the links.
- `ElementRef::value().name()` and `.attr(name)`.

## Watch out

- **Depth.** The tree itself is flat in memory and dropping it does not
  recurse, but `ElementRef::html()` and other crates' walks do. The depth is
  measured first and a page deeper than the limit is refused.
- **Nested tables.** `ElementRef::text()` and `select()` go through nested
  tables too. `html.rs` walks a table's own rows only.
- The parser keeps every attribute and text node, so a page can cost many
  times its size in memory. The child's heap limit stops it.

## Do not

- Do not use it in another crate: all HTML parsing stays in the child
  (AD-13). `connectors_html_crates.rs` checks it.
- Do not let its types into `am-domain` or a port signature (AD-5).
