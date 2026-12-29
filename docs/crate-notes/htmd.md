# htmd 0.8.0

Pinned `=0.8.0` (Apache-2.0; story 12.1, AD-39; owner, 2026-12-29, in place
of 0.5.6). It turns HTML into Markdown. Used only in
`am-extract/src/html.rs`, inside the sandboxed `agentic-extract __extract`
child.

## Depth and nested tables (DR-514)

- 0.8.0 is the first release with a depth limit. We set
  `Options { nesting_depth_limit: NestingDepthLimit::Error(128), .. }`: a
  deeper page gives an `io::Error` of kind `InvalidData`, before any handler
  runs. The depth counts `<html>` and `<body>`.
- **The limit does not stop tables nested in captions.** A table with a
  caption, an empty `<thead>` and no row converts the caption twice, so the
  work doubles with each level, and 62 levels fit in a depth of 128. (In the
  `Pure` mode we use, a table with no `<th>` or `<thead>` takes another path
  and does not double.) The fix (upstream #187)
  is merged but in no release. Until then the child's time limit stops such
  a page: `rule_14_web_pages.rs`. Move the pin when a release has the fix.

## What we use

- `HtmlToMarkdown::builder().options(..).skip_tags(["script", "style"])
  .build().convert(&str)`.
- The default tree is ego-tree; the rcdom feature stays off.

## Watch out

- It cannot be interrupted. Our deadline is checked only before and after it;
  the parent's clock is what stops a long conversion.
- Links and images keep their addresses as written, `javascript:` ones too.
  The Markdown is untrusted text, shown only through the sanitising renderer.

## Do not

- Do not use `Unlimited` (its default) or `Omit`, which drops content without
  a word.
- Do not let its types into `am-domain` or a port signature (AD-5).
