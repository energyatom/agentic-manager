---
title: "A model's name in a suggested command is safe to paste"
type: bugfix
ticket: 45
created: '2027-01-01'
status: built
baseline_revision: 'eff7cca3b91c4d46eccc5ec4bfde11e14c331368'
route: oneshot
route_source: auto
risk: medium
review: quick
review_source: pinned
lenses_ran: []
review_loop_iteration: 0
context: []
source_seal: 063d8fb64117e7e54895589a4eb77b3d927174c9f3ed3a2fbc2f781a57425f0b
---

<intent-contract>

## Intent

**Problem:** Two messages put a model's name as it is into a command to paste (DR-627): `ollama pull {model}` and `agentic accounts test {id} --model {model}`. The name can come from an imported seat's file, and the config accepts any text, so `$(...)` in it would run a program.

**Approach (the ticket):** A function beside `shell_path` writes a value that is no path as one plain argument. For a name with control or hidden characters, or with a leading dash, there is no command: the message shows the name with such characters escaped and says what to do in words.

**Limits:** Only words change. No model name is newly refused in a config file; no call, permission or price changes. No new dependency.

</intent-contract>

## Implementation Notes

- `am_domain::shell::shell_value` shares the quoting and the refusal of unsafe characters with `shell_path`. It adds no `./`: a leading dash gives `None`.
- The two messages use it. An ordinary name reads as before, byte for byte.
- `Stop::without_key_as_model` hides a model that is shaped as a key by replacing the typed text. A quoted or escaped name is no longer that text, so it now replaces those two forms too, and the form `one_line` writes (the review's fix). Without this, a key with a quote or a line break in it would have become visible.
- "Test this model" in the app refuses an added Ollama Account earlier, in words with no command (`test_cost` in `model_desk.rs`), so the second command is reached only from `agentic accounts probe`. There a name with a leading dash is taken for an option and refused as usage; the unit test of `shell_value` covers it.

### Every message that puts a value into a command

Searched: commands in `crates/*/src` and `web/src`, in backticks, in `<code>` or on a line of their own.

Made safe here:

| Where | Command | Value from | Case |
| --- | --- | --- | --- |
| `am-domain/src/routing.rs`, `resolve_seat` | `ollama pull <model>` | a seat's file, or `default_model` in company.yaml | `am-domain/tests/routing.rs`, `am-app/tests/model_desk.rs` (a real import plan, then the picker) |
| `am-app/src/accounts/probe.rs`, `target` | `agentic accounts test <id> --model <model>` | the command line | `am-app/tests/accounts_ollama.rs`, `model_desk.rs` |

Safe already, with the reason:

| Where | Value | Why it is safe |
| --- | --- | --- |
| every caller of `shell::agentic`, `owner_only`, `remove`, `shell_path` | a path | quoted, or no command (story 12.43, which has a case for each) |
| `am-app/src/accounts.rs` (five `accounts test`), `accounts/change.rs`, `accounts/replace_key.rs`, `accounts/error_words.rs`, `key_use.rs` (`new_key_command`), and the id in `probe.rs` | an Account's id | a reserved id or one of an entry in this Mac's Accounts file; the loader drops an entry whose id is not lowercase letters, digits and single hyphens (`Fields::req_id`, `is_config_id`), and an id that is not listed is not repeated |
| `am-app/src/web_sources.rs` (`sources load`) | a Source's id | a key of the loaded snapshot, so a file name that passed `is_config_id` |
| `am-engine/src/scheduler.rs` (three), `am-app/src/cli.rs`, `am-server/src/runs.rs` (`schedules resume`) | a schedule's id | a UUID the app made (`new_id`); given only after the row with that id was found |
| `am-app/src/gate.rs` (two), `run.rs`, `golden_local.rs`, `am-server/src/inbox.rs`, `web/src/costs/Costs.tsx` (`gate`) | an Inbox item's id | a UUID the app made, read from the store |
| `am-app/src/accounts.rs`, `cli.rs`, `sources.rs` (`{what}`, `{verb}`) | a verb | one of a fixed set in the code |
| `am-app/src/accounts/server_health.rs` (`OLLAMA_HOST=<at> ollama pull <model>`) | host and port | an endpoint that parsed as `127.0.0.1` and a port number; `<model>` is printed as that placeholder |
| `am-app/src/smoke.rs` (`security delete-generic-password`) | a project id | a constant |
| `am-app/src/golden_record.rs` (`git ...` failed) | git's arguments | fixed in the code, and it reports what ran |
| `accounts.rs`, `model_desk.rs`, `accounts/card.rs` and others with `<model>`, `<id>`, `<folder>` | none | the placeholder itself is printed |

### Red run

On the unchanged source, before any `src/` edit. `cargo nextest run -p am-domain -p am-app --test routing --test model_desk --test accounts_ollama --no-fail-fast`:

```
FAIL [   0.385s] ( 4/53) am-app::accounts_ollama the_command_for_an_ollama_account_takes_the_models_name_as_one_argument
assertion `left == right` failed: in: agentic: the Account 'olla' is an Ollama Account added on this Mac, and such an Account is not probed in this version; `agentic accounts test olla --model with space` calls it once. Nothing was sent and nothing was stored
  left: [Ok(["agentic", "accounts", "test", "olla", "--model", "with", "space"])]
 right: [Ok(["agentic", "accounts", "test", "olla", "--model", "with space"])]
FAIL [   1.277s] (31/53) am-app::model_desk an_imported_models_name_is_one_argument_of_a_suggested_command
assertion `left == right` failed: in: Ollama does not list with space. Pull it with `ollama pull with space`, or choose another model for Scout.
  left: [Ok(["ollama", "pull", "with", "space"])]
 right: [Ok(["ollama", "pull", "with space"])]
FAIL [   0.007s] (39/53) am-domain::routing the_pull_command_takes_the_models_name_as_one_argument
assertion `left == right` failed: in: Ollama does not list with space. Pull it with `ollama pull with space`, or choose another model for Eta.
  left: [Ok(["ollama", "pull", "with", "space"])]
 right: [Ok(["ollama", "pull", "with space"])]
Summary [   6.750s] 53 tests run: 50 passed, 3 failed, 0 skipped
```

`an_ordinary_models_name_reads_as_before` passes before and after: it pins today's words. An earlier run also failed for a reason of the test's own (it asked the app's model test, which refuses earlier); the test was corrected before this run.

For the review's fix, on the source of de403a6, before the second `src/` edit. `cargo nextest run -p am-app --test accounts_errors --no-fail-fast`:

```
FAIL [   0.087s] (2/9) am-app::accounts_errors a_key_typed_as_the_model_is_hidden_with_a_control_character_in_it
"sk-Q7zcanary\nx": agentic: OpenAI has no model 'sk-Q7zcanary\u{000A}x' for the Account 'oa' (HTTP 404): it does not exist any more, or this Account has no access to it. Name another model
Summary [   0.395s] 9 tests run: 8 passed, 1 failed, 0 skipped
```

## Review Triage Log

- The builder read the diff again and found nothing to change.
- The separate security review on PR #419 found nothing high or medium, and asked for one fix: `without_key_as_model` missed the form `one_line` writes (`\u{000A}`), so a key with a control character in it was shown by refusals that use that form. An older gap, but the comment claimed more than the code did. Fixed here, test first. Its other findings are registered as lows outside this story.

## Verification

- `cargo nextest run -p am-domain -p am-app --no-fail-fast`, after the change: 1520 tests run, 1520 passed, 1 skipped.
- After the review's fix, `accounts_errors`, `accounts_ollama`, `accounts_probe` and `model_desk`: 77 tests run, 77 passed.
- `just check` runs in git's pre-commit, on each commit of this story.

## Finishes

- finished 2027-01-01T08:40:02Z, source d72d51cf8226
- finished 2027-01-01T09:03:31Z, source 063d8fb64117
