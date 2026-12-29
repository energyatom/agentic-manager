# texting_robots 0.2.2

Pinned `=0.2.2` (MIT OR Apache-2.0; story 12.1, AD-39). Used only in
`am-connectors/src/robots.rs`. It parses robots.txt text; it fetches nothing
and caches nothing. Its last release is old, so read this before a change.

It brings bstr 0.2, nom 7, regex-automata 0.1, lazy_static and
minimal-lexical. No `build.rs`, no `unsafe` of its own.

## What we use

- `Robot::new(agent, &[u8]) -> Result<Robot, anyhow::Error>`: the rules for
  one agent. The agent name is `AgenticManager`, never the whole user agent
  string: the name is matched whole, in lower case, and `*` applies when no
  group names it.
- `Robot::allowed(url) -> bool` and `Robot::delay: Option<f32>`.

## What it does that a caller must handle

- **A rule that is not UTF-8 is dropped without a word**, which turns a
  `Disallow` into an allow. `robots.rs` looks for such bytes outside comments
  first, and disallows the whole host.
- **`Crawl-delay: inf` parses** (and so does a huge number).
  `Duration::from_secs_f32` panics on it. Clamp it first.
- **One oversized rule with `$`** passes its regex size limit and makes
  `Robot::new` fail for the whole file. Any error counts as "disallow all".
- **It reads a NUL byte as a line end.** A check made line by line before it
  must too, or a rule hides from it behind a NUL.
- **It compares percent-encoded text as written**: `/%70rivate` passes
  `Disallow: /private`. `robots.rs` first writes rules and addresses in one
  spelling (RFC 9309, 2.2.2), with the characters that only one of `url` and
  the crate encodes (`{ } | \ ^ ' " < >` and the backtick) encoded too.
- **It parses a whole address again**, and resolves dots that a spelling
  change made. Give it the path and query alone.
- **`Disallow:` with no value becomes `Allow: /`**, which wins over
  `Disallow: /`. `robots.rs` writes `Allow:` instead, which loses to any
  rule.
- **A `$` anywhere compiles the rule to a regular expression** of up to
  42 KiB, kept with the file. `robots.rs` encodes a `$` before the end (it
  means itself there) and caps what the others cost.
- It matches a group's name whole, so `User-agent: AgenticManager/0.1` would
  not be ours. `robots.rs` cuts the name at the first character that is not
  a letter, `-` or `_`.
- It sets no size limit. We cut the text at 500 KiB, at a line end.
- A file with no `User-agent` line applies all its rules to everyone.
- `/robots.txt` itself is always allowed.
- 4xx, 5xx, redirects and caching are the caller's: `fetcher.rs`.

## Do not

- Do not let `Robot` or its error into `am-domain` or a port signature.
- Do not pass it a response body before the checks above.
