---
title: 'A command that the start suggests is safe to paste'
type: bugfix
ticket: 43
created: '2027-01-01'
status: built
baseline_revision: 'fcbf93084f46e6c7c516068eed305ea8c4c105c5'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: [quick]
review_loop_iteration: 0
context: []
source_seal: 444dfd4b31f00538947966df45847b5d27c3586782a59700d52ac63223a13ddd
---

<intent-contract>

## Intent

**Problem:** A refused start names a repair command with the path written into it as it is (DR-622). A file called `$(...)`, or one with a space, a quote, `;`, a backtick or a line break, turns that command into another one when a person pastes it. Other messages put a path into a command in the same way.

**Approach (the ticket):** One helper writes the path as one plain argument for a shell. For a path with control characters there is no command: the path is shown with those characters escaped, and words say what to do. Every message of the list below uses the helper.

**Limits:** Only words change. What is refused, and when, stays the same. No new dependency.

</intent-contract>

## Implementation Notes

- **The helper** is `am_domain::shell` (new, std only), the one crate that am-store, am-config, am-engine and am-app all depend on. A path of letters, digits and `/._-+@:,` is written as it is, as today. Any other path stands in single quotes, `'` as `'\''`. A relative path with a leading dash gets `./` in front, so that no command takes it for an option.
- **No command** for a control character, and, on the safe side, also for a hidden character (`am_domain::text::is_hidden`: bidirectional, zero-width) and for a path that is not UTF-8: what a person sees would not be what they paste.
- **The same path elsewhere in such a message** is shown with those characters escaped (`shown_path`). `am_app::user::shown` had the same rule and now calls the helper.
- `gate::project_flag` and the quoting in `scheduler::validate_words` were two earlier copies of this; the helper replaces both. `validate_words` left `~` unquoted and a line break raw.

### The messages (each has a case)

| Where | Command | Case |
| --- | --- | --- |
| `am-app/src/serving.rs`, six: top or child cannot be checked, symbolic link, loose file, loose folder, unreadable folder | `chmod 700`, `chmod 600`, `rm` | `trust/rule_15_permissions.rs` |
| `am-app/src/user.rs`, two: the app data folder, a file in it | `chmod 700`, `chmod 600` | `pasted_commands.rs` |
| `am-store/src/lib.rs`, `LoosePermissions` | `chmod 700` | `pasted_commands.rs` |
| `am-app/src/service.rs`, eight | `agentic serve`, `agentic service install`, `uninstall`, `rm`, `chmod 600` | `service_cli.rs` |
| `am-app/src/runtime.rs`, `open_project`, two | `agentic serve` with `--confirm-move`, `--take-over` | `pasted_commands.rs` |
| `am-app/src/runtime.rs`, `find_runtime` (three), `recorded_runtime` (two), `open_project_unchanged` | `agentic serve` | `pasted_commands.rs` |
| `am-app/src/run.rs`, `no_owner_child`, `snapshot_of` (two), `read_runs` (two) | `agentic validate`, `agentic serve` | `pasted_commands.rs` |
| `am-app/src/lineage.rs`, two | `agentic serve` | `pasted_commands.rs` |
| `am-app/src/gate.rs`, `department.rs`, `cli.rs`, `sources.rs`, `stop_hold.rs`: a file with an error | `agentic validate` | `pasted_commands.rs` |
| `am-app/src/gate.rs`, the item that still waits | `agentic gate <id>` | `gate_cli.rs` |
| `am-app/src/golden_local.rs`, the endings, the waiting item, the checklist, the seed | `agentic status`, `gate`, `lineage`, `validate --project` | `golden_local.rs` |
| `am-app/src/golden_local.rs`, a template that does not load | `agentic validate --template` | unit test in the file (only a folder of the repository gets that far) |
| `am-app/src/smoke.rs`, two | `agentic gate`, `agentic status` | `smoke_local.rs` |
| `am-config/src/department.rs`, `ExportRefusal::Invalid`, `ImportRefusal::Invalid` | `agentic validate` | `pasted_commands.rs` |
| `am-engine/src/scheduler.rs`, the two notices of a paused schedule | `agentic validate` | `pasted_commands.rs` |

Not in the list, because no path goes into a command to paste: the words for a lock's holder (`am-store/src/project.rs`, `run.rs`) show another process's own command line as a description; `audit_key.rs` says "run `chmod 600` on it"; the `agentic accounts ...` commands hold ids only.

### Red run

On the unchanged source, before any `src/` edit (temporary folder names shortened to `<tmp>`). `cargo nextest run -p am-app -p am-e2e --test pasted_commands --test service_cli --test gate_cli --test smoke_local --test golden_local --test rule_15_permissions --no-fail-fast`:

```
FAIL [   3.179s] ( 73/190) am-app::gate_cli the_still_waiting_command_quotes_a_folder_with_a_space
FAIL [   0.976s] ( 86/190) am-app::golden_local late_interrupt::a_gate_error_after_a_succeeded_run_does_not_say_the_run_failed
FAIL [   2.669s] ( 88/190) am-app::golden_local an_escalated_review_waits_for_the_owner_and_says_how_to_answer_it
FAIL [   0.949s] ( 94/190) am-app::golden_local the_command_for_a_waiting_item_pastes_as_it_is
FAIL [   0.048s] ( 96/190) am-app::golden_local the_seeds_validate_command_pastes_as_it_is
FAIL [   0.851s] ( 97/190) am-app::golden_local the_printed_commands_paste_as_they_are
FAIL [   0.066s] ( 99/190) am-app::pasted_commands a_broken_tools_file_takes_the_project_as_one_argument
FAIL [   0.009s] (103/190) am-app::pasted_commands a_notice_takes_the_project_as_one_argument
FAIL [   0.042s] (104/190) am-app::pasted_commands a_project_open_on_another_mac_takes_the_project_as_one_argument
FAIL [   0.015s] (106/190) am-app::pasted_commands an_export_or_import_of_a_broken_project_takes_it_as_one_argument
FAIL [   0.015s] (108/190) am-app::pasted_commands the_app_data_check_takes_the_path_as_one_argument
FAIL [   0.013s] (109/190) am-app::pasted_commands the_read_only_lookup_takes_the_project_as_one_argument
FAIL [   0.009s] (110/190) am-app::pasted_commands the_stores_chmod_takes_the_folder_as_one_argument
FAIL [   0.725s] (113/190) am-app::pasted_commands a_config_no_run_starts_on_takes_the_project_as_one_argument
FAIL [   0.858s] (116/190) am-app::pasted_commands a_disk_that_is_away_takes_the_project_as_one_argument
FAIL [   0.748s] (117/190) am-app::pasted_commands a_stop_on_a_changed_or_copied_project_takes_it_as_one_argument
FAIL [   0.856s] (118/190) am-app::pasted_commands a_missing_or_older_database_takes_the_project_as_one_argument
FAIL [   1.045s] (131/190) am-app::service_cli on_macos::suggested_commands_take_the_path_as_one_argument
FAIL [   0.883s] (155/190) am-app::smoke_local the_commands_of_an_unfinished_smoke_run_paste_as_they_are
FAIL [   0.042s] (182/190) am-e2e::rule_15_permissions the_suggested_command_takes_any_name_as_one_argument
Summary [  19.069s] 190 tests run: 170 passed, 20 failed, 0 skipped
```

The start itself (`rule_15_permissions`), a file called `with space`:

```
no command ["chmod", "600", "<tmp>/rt/with space"]; found [
    Ok(["chmod", "600", "<tmp>/rt/with", "space"]),
] in: agentic serve did not start: <tmp>/rt/with space can be read by other users (mode 644); run `chmod 600 <tmp>/rt/with space`, then run agentic serve again
```

A name with a line break (`gate_cli`):

```
the raw path: " in the Inbox and nothing was decided; answer it with `agentic gate 01a2cf9c-5278-729d-b759-a35494bb73b9 --project '<tmp>/projects/line\nbreak'`\n"
```

`the_command_for_a_waiting_item_pastes_as_it_is` and `the_printed_commands_paste_as_they_are` also compared with the temporary folder's name before its link was resolved (`/var` for `/private/var`); the tests now resolve it. Run again with that, and with the unit test of the template's message (in the test module of `golden_local.rs`, added after the run above), the messages still unchanged:

```
FAIL [   0.013s] (1/4) am-app golden_local::tests::the_templates_validate_command_pastes_as_it_is
FAIL [   0.093s] (2/4) am-app::golden_local the_seeds_validate_command_pastes_as_it_is
FAIL [   0.512s] (3/4) am-app::golden_local the_printed_commands_paste_as_they_are
FAIL [   1.005s] (4/4) am-app::golden_local the_command_for_a_waiting_item_pastes_as_it_is
Summary [   1.005s] 4 tests run: 0 passed, 4 failed, 111 skipped
```

## Review Triage Log

Quick lens, by the builder over the diff. Two findings, both fixed: messages of the list also showed a second path as it is (the recorded project, the runtime folder, the database), and `cli.rs` put the raw project folder in front of two of them (`agentic lineage`, `agentic schedules list`). All of these now use `shown_path`. A separate verify-only review (security) follows on the PR.

## Verification

- All tests of the six changed crates, once: 5,140 of 5,146 passed. The six: four existing tests expected `chmod 700 <path>` without quotes for a path under `Application Support` (`accounts_local`, `user_accounts`, `serve_project` twice; they now expect the quotes), one new test used a fixture that is refused earlier, and one new test found the raw folder in `agentic lineage`. After the fixes the nine affected test files ran again: 299 of 299 passed. The full gate runs in the commit.
- The first commit gate was red: the seam guard allows no path attribute on a module in shipped source, which the unit test in `golden_local.rs` used to share the splitter. That test now compares with the exact words instead.
- A search of `crates/*/src` and `xtask/src` for commands in backticks built from a value leaves only ids, verbs and git arguments, no path.
- No command is run by a test: a small splitter (`tests/support/pasted.rs`) follows the shell's rules and fails on a character the shell would act on.
- No Cargo.toml, licence, API type or migration changes.

## Finishes

- finished 2027-01-01T05:12:32Z, source 2e4d86342b22
- finished 2027-01-01T05:25:03Z, source 444dfd4b31f0
