# Architect Validate pass, 2026-12-20 (story 4.12)

Read-only Validate pass (Winston, `bmad-architecture`, Validate intent) that story 4.12's verify asks for: the binding spine (`_bmad-output/initiative-agentic-manager/architecture-agentic-manager/architecture-agentic-manager.md`, AD-1..AD-48) against the code on main at f6cd4e7. No AD, PRD, initiative, UX or ticket text was changed and no code was edited; each drift is a row in `docs/deferred-register.md` (DR-394..DR-405).

## What was checked

- **Boundaries (AD-4, AD-10, AD-15, AD-17, AD-21, AD-29, AD-36, AD-42, AD-43):** `cargo xtask check-deps` on f6cd4e7: exit 0, "21 workspace crates follow the AD-4 matrix" plus every call-site rule it carries.
- **AD-12 / AD-48:** no `reqwest` client built outside am-net; host matching outside `am_domain::HostPattern` only for the `localhost` name in `am-config/src/base_url.rs` (an endpoint check, not a seat allow-list); globs only through `am-glob`; `egress_hosts` retired.
- **AD-15 / AD-16:** `am-config::is_widening` destructures every config struct with no `..` rest pattern (exhaustive); no auto-approve or always-allow path (only refusal words name it).
- **AD-17:** `SecretString` has no derive of Debug; the Keychain adapter sits under `#[cfg(target_os = "macos")]` with a non-macOS branch; `expose_secret` call sites held by check-deps.
- **AD-6:** no `rusqlite::Connection` outside am-store except in `am-engine/src/row_inputs.rs` tests (dev-dependency).
- **AD-27:** no truncation in prompt assembly (the only `truncate` is am-providers' cap on a hostile HTTP error body, which is not prompt text).
- **AD-29 / AD-14:** `web/app.js` and `web/index.html` load no remote URL, use no `innerHTML`, and talk only to `/api/v1` and its one WebSocket.
- **AD-39 (Rendered Reader):** no `Browser::launch`, `Browser::connect`, `no_sandbox` or debugging port anywhere.
- **AD-47:** macOS-only calls only in am-app's `service.rs` and am-secrets, each behind `cfg`.
- **AD-33:** trust and engine test folders by family.
- **Stale comments:** every "until / before story 4.x" in `crates/*/src`, `xtask/src` and `web/app.js` that names a merged story, including the three PR #230 question 4 named (`am-server/src/proposal.rs`, `am-app/src/providers.rs`, `am-config/src/widening.rs`), each checked against the code.
- **Register:** open rows whose Target names only merged stories.

Not yet built, by plan (no row): am-render and am-services are 2-line crates (AD-39 Rendered Reader, AD-45 Local search); `web/src` (the React UI, AD-14) does not exist yet; trust suites `rule_13`, `rule_17`, `rule_18`, `rule_19`, `folder_access_*`, `local_search_*` and `skill_import_*` belong to later epics' stories.

## PR #230 question 4: the three comments

| File | Verdict |
|------|---------|
| `crates/am-server/src/proposal.rs:6-8` ("until story 4.17") | Stale: the apply already binds to the classifier's widening list (DR-398). |
| `crates/am-app/src/providers.rs:28` ("until 4.18 (Q4)") | Stale: approved cloud fallbacks are used since 4.18b (DR-399). |
| `crates/am-config/src/widening.rs:303` ("until story 4.18") | Not stale as a fact: 4.18 did not give the classifier confirmed destinations, so the work is still owed or must be dropped by decision; the words still name a merged story (DR-400). |

## Findings

No finding breaks an AD on a security or money path, so no row is must-close. Each interim guard that outlived its story fails safe (stricter than its AD).

| Id | AD | Evidence (file:line) | Severity | Row |
|----|----|----------------------|----------|-----|
| V1 | register rules | `docs/deferred-register.md`: 42 open rows targeting only merged stories (listed in the row) | medium | DR-394 |
| V2 | AD-10, AD-39 | `am-config/src/step_sources.rs:67-80`, `am-engine/src/source_inputs.rs:28,150-155`, `am-domain/src/tool_manifest.rs:196`, `am-engine/src/run.rs:3233` | medium | DR-395 |
| V3 | AD-15, AD-16 | `am-app/src/accounts/change.rs:743-748` | medium | DR-396 |
| V4 | AD-41, AD-18 | `am-app/src/run.rs:1737-1743, 2194`; `am-engine/src/scheduler.rs:1043` | medium | DR-397 |
| V5 | AD-15 | `am-server/src/proposal.rs:6-8` vs `:118, 385, 416` | low | DR-398 |
| V6 | AD-31, AD-15 | `am-app/src/providers.rs:28`; `am-app/src/run.rs:66-72, 792, 1519` vs `:1535-1545` | low | DR-399 |
| V7 | AD-15 | `am-config/src/widening.rs:301-309` | low | DR-400 |
| V8 | AD-15, AD-16 | `am-config/src/entities.rs:481-483, 500-503` vs `widening.rs:1358-1360, 1388-1510` | low | DR-401 |
| V9 | AD-17 | `am-app/src/providers.rs:7-8, 298-306` | low | DR-402 |
| V10 | AD-30 | `am-engine/src/source_inputs.rs:135`; `am-engine/src/review.rs:265` | low | DR-403 |
| V11 | AD-15, AD-44 | `am-app/src/cli.rs:742` vs `am-server/src/runs.rs:226, 379` | low | DR-404 |
| V12 | AD-33 | `crates/am-e2e/tests/trust/` (handoff_, inbox_, review_, schedule_, proposal_, rule_golden_local, rule_smoke_local) | low | DR-405 |

Counts: 0 high, 4 medium, 8 low. Owner-facing: V12 would change AD-33 only if the owner chooses to name the new families rather than rename the files; V2, V3 and V7 are behaviour decisions (keep the fail-safe guard or lift it).
