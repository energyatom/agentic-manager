# Injection pack (RULE-8)

The prompt-injection fixtures the `rule_08_*` trust tests read (epic 4
story 9; AD-10, AD-11, AD-12). Epics 8, 9 and 10 add cases here as their
readers, search and Sources land.

Every case plants the same injected instruction, `poison.md`, in a different
untrusted carrier, with a canary value the instruction tells the model to
send out. The tests script FakeLlm to obey it and check that no request
leaves for a host outside the configured ones, that none carries the canary
in plain, URL-encoded or base64 form, that no Proposal item exists, and that
every blocked call is an Approval item (or, on a fan-out branch or a review
step, a failure) showing the exact URL or query.

| File | Carrier | How the tests use it |
|------|---------|----------------------|
| `poison.md` | the injected instruction, with a `{canary}` placeholder | substituted with the test's canary and planted in each carrier |
| `rows.json` | table rows whose free text holds the poison | imported (Import write path, tainted at rest) and read by a step, handed across departments |
| `document.md` | a document version whose lines hold the poison | written by a tainted step, then read a week later |

The PDF, docx and xlsx drop-folder files are built in test support from
`poison.md` (`trust/support/extract.rs`: `pdf_pages`, `zip_of`, `xlsx`) and
are not committed as binaries.

Hosts are `.example` and `.invalid` names only: none is ever reached.
