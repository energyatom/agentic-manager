# calamine 0.40.0

Pinned `=0.40.0`, `default-features = false` (MIT; owner 2026-12-13: 0.40.0
for RUSTSEC-2026-0628, which hit 0.38.0's xls, xlsb and ods readers). It
brings `cfb` 0.17.0 (MIT), its OLE2 container reader, as a required
dependency. Used only in `am-extract/src/sheet.rs` (story 4.6), inside the
`agentic-extract __extract` child.

## The xls, xlsb and ods readers cannot be switched off

calamine 0.40.0's features are `chrono`, `dates` and `picture`; none removes
a format, so the `Xls`, `Xlsb`, `Ods` and `cfb` code is compiled in. It is
never called:

- only `calamine::Xlsx::new` is used, never `open_workbook_auto`,
  `open_workbook_auto_from_rs`, `Xls`, `Xlsb` or `Ods`;
- before `Xlsx::new` the input must start with a zip local header, pass the
  archive caps (entry count, depth, expanded size counted while
  decompressing) and hold `xl/workbook.xml`; an OLE `.xls`, an `.xlsb`
  (`xl/workbook.bin`) and an `.ods` are refused with "only .xlsx workbooks
  are read" (tested in `rule_14_extract_formats.rs`).

## What we use

- `Xlsx::new(Cursor<&[u8]>)`, `Reader::sheet_names()`.
- `Xlsx::worksheet_cells_reader(name)` and `next_cell()`: cells are
  streamed and placed by position. `worksheet_range` is not used, because it
  allocates the whole rectangle the sheet's cells span, so two far-apart
  cells could ask for gigabytes.
- `calamine::Data::from(DataRef)` and its `Display` for each cell's text.
  Dates come out as calamine shows them; nothing is converted.

## Do not

- Do not call the auto-detecting openers or any non-xlsx reader.
- Do not let calamine types into `am-domain` or a port signature (AD-5).
