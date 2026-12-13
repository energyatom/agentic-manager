# encoding_rs 0.8.44

Pinned `=0.8.44` ((Apache-2.0 OR MIT) AND BSD-3-Clause). It was already in
the graph; story 4.6 names it directly for `am-extract/src/text.rs`.

## What we use

- `Encoding::for_bom`: a UTF-8, UTF-16LE or UTF-16BE byte-order mark
  decides the encoding.
- Otherwise valid UTF-8 stays UTF-8, and anything else is decoded as
  `WINDOWS_1252` with `decode_without_bom_handling`, which never fails
  (undecodable bytes become U+FFFD).
- After decoding, text holding NUL is refused as not text.
