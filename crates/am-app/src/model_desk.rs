//! Story 5.4 (R4; AD-9, AD-15, AD-31; DR-181, DR-278, DR-279, DR-288): the
//! seat sheet's model desk, the `am_server::ModelDesk` behind the Brain
//! section.
//!
//! - The picker: this Mac's two local servers are asked what they serve
//!   each time it is read, the rest comes from the project's config, this
//!   Mac's Accounts and the stored probes. No key is read. The policy is
//!   `am_domain::routing`'s; a chip reads tested by `am_domain::chips`' rule.
//! - A pick goes through the sheet's own editor ([`crate::config_edit`]):
//!   the config writer decides what widens. It never records where an
//!   Account's calls go; `review` says when that is still to be approved.
//! - A test is `agentic accounts probe`'s checks and calls
//!   ([`crate::accounts::probe`]), one at a time, at the cost shown.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use am_api::{
    FallbackDto, ModelChipDto, ModelGroupDto, ModelPickerDto, ModelRowDto, ModelSetDto,
    ModelTestedDto,
};
use am_config::{ConfigSnapshot, ModelRef, Seat};
use am_domain::chips::{
    Chip, ChipKind, Fact, FileChip, FileProbeFact, Known, Mark, ProbeFact, chips, file_chips,
    thousands,
};
use am_domain::net::{LOCAL_LMSTUDIO, LOCAL_OLLAMA, reserved_local_account};
use am_domain::redaction::{key_shaped_model, shown_model};
use am_domain::routing::{
    AccountGroup, Cost, ModelChoice, RouteFacts, SeatInput, SeatRoute, Source, cost_of, display,
    model_list, resolve_seat, row_warnings, struggles,
};
use am_domain::widening::WideningConsent;
use am_domain::{Actor, BoxFuture, LocalHealth, LocalModel, LocalModelKind, SecretStore};
use am_engine::scheduler::UnsavedStop;
use am_providers::local;
use am_server::{
    EditRefusal, EditRefusalKind, ModelDesk, ModelSlot, SetModelAsk, SetModelPlan, TestModelAsk,
    TestRefusal, TestRefusalKind,
};
use am_store::{FileProbeRow, ProbeRow, Store};

use crate::accounts::probe::{Found, Over, chip_names, display_zone, probe_open};
use crate::accounts::{
    Blocks, EgressFactory, OLLAMA_PROVIDER, OPENAI_COMPATIBLE_PROVIDER, hidden_model, key_as_model,
    local_server, one_line, probe,
};
use crate::config_edit::Editor;
use crate::run::PinnedAccounts;
use crate::runtime::Places;

/// What the desk works with: the open project and this Mac's adapters.
pub struct ModelDeskParts {
    pub places: Places,
    pub root: PathBuf,
    pub store: Arc<Store>,
    /// Asked only by a test of a cloud Account, after its checks.
    pub secrets: Arc<dyn SecretStore>,
    pub egress: EgressFactory,
    /// The sheet's editor, so a pick shares its Undo.
    pub editor: Arc<Editor>,
    /// The server's hold after a stop that could not be saved: no test of an
    /// Account off this Mac while it holds (story 12.40).
    pub unsaved: UnsavedStop,
}

/// The desk over `parts`. Building it asks nobody anything.
pub fn desk(parts: ModelDeskParts) -> Arc<dyn ModelDesk> {
    Arc::new(SeatModels(Arc::new(Desk {
        parts,
        testing: AtomicBool::new(false),
    })))
}

struct Desk {
    parts: ModelDeskParts,
    /// A test is running.
    testing: AtomicBool,
}

struct SeatModels(Arc<Desk>);

/// Holds [`Desk::testing`] until dropped, however the test ends.
struct Turn(Arc<Desk>);

impl Turn {
    fn take(desk: &Arc<Desk>) -> Option<Turn> {
        desk.testing
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
            .then(|| Turn(desk.clone()))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.testing.store(false, Ordering::SeqCst);
    }
}

/// The project's config and this Mac's Accounts, as they are now.
struct Project {
    snapshot: ConfigSnapshot,
    accounts: PinnedAccounts,
}

type Discovery = BTreeMap<String, LocalHealth>;

impl Desk {
    fn project(&self) -> Result<Project, String> {
        let ModelDeskParts {
            places,
            root,
            store,
            ..
        } = &self.parts;
        Ok(Project {
            snapshot: crate::run::snapshot_of(places, root, root, "Nothing was changed")?,
            accounts: PinnedAccounts::read(places, store),
        })
    }

    /// What LM Studio and Ollama serve now, both asked at once.
    async fn discover(&self) -> Discovery {
        let directory = crate::egress::LocalAccountsOnly::for_this_mac(&self.parts.places);
        let egress = (self.parts.egress)(Arc::new(directory), Arc::new(Blocks::default()));
        let limits = local::Limits::default();
        let (lm_studio, ollama) = tokio::join!(
            local::discover(egress.clone(), LOCAL_LMSTUDIO, limits),
            local::discover(egress, LOCAL_OLLAMA, limits),
        );
        BTreeMap::from([
            (LOCAL_LMSTUDIO.to_string(), lm_studio),
            (LOCAL_OLLAMA.to_string(), ollama),
        ])
    }

    fn picker(
        &self,
        project: &Project,
        seat: &Seat,
        sha256: String,
        discovery: Discovery,
    ) -> Result<ModelPickerDto, String> {
        let input = crate::routing::seat_input(seat);
        let mut dto = ModelPickerDto {
            seat: seat.id.clone(),
            seat_name: seat.name.clone(),
            role: seat.role.clone(),
            human: input.human,
            before_sha256: sha256,
            current: None,
            current_label: None,
            source: None,
            fallback: Vec::new(),
            warnings: Vec::new(),
            notes: Vec::new(),
            review: None,
            groups: Vec::new(),
        };
        if input.human {
            return Ok(dto);
        }
        let probes = |e| format!("the project's tests of models cannot be read: {e}");
        let reader = self.parts.store.reader().map_err(probes)?;
        let facts = crate::routing::facts(
            &project.snapshot,
            &project.accounts.loaded,
            Some(&discovery),
        );
        let route = resolve_seat(&input, &facts);
        let rows = Rows {
            project,
            seat: &input,
            route: &route,
            facts: &facts,
            probes: reader.latest_probes().map_err(probes)?,
            file_probes: reader.latest_file_probes().map_err(probes)?,
            zone: display_zone(),
        };
        let seats: Vec<SeatInput> = project
            .snapshot
            .seats()
            .values()
            .map(crate::routing::seat_input)
            .collect();
        dto.groups = model_list(&seats, &facts)
            .into_iter()
            .map(|group| rows.group(group))
            .collect();
        dto.current = route.model.as_ref().map(|m| rows.row(m));
        dto.current_label = route.model.as_ref().map(|m| display(m, &facts));
        dto.source = route.source.map(|s| match s {
            Source::Seat => "seat".to_string(),
            Source::CompanyDefault => "company-default".to_string(),
        });
        dto.fallback = route
            .fallback
            .iter()
            .map(|f| FallbackDto {
                account: f.account.clone(),
                model: shown_model(&f.model),
                label: display(f, &facts),
            })
            .collect();
        dto.review = review(project, &input.name, &route);
        dto.warnings = route.warnings;
        // Resolution reads no probe: a passed test here ends its tool
        // warning, as it ends the row's.
        if let Some(row) = &dto.current
            && row
                .chips
                .iter()
                .any(|c| c.kind == "tools" && c.mark == "tested")
        {
            let ended = struggles(&input);
            dto.warnings.retain(|w| *w != ended);
        }
        dto.notes = route.notes;
        Ok(dto)
    }

    /// The picker's `review` for `seat` as its file is now.
    fn review_now(&self, seat: &str) -> Option<String> {
        // The pick is saved: what cannot be read is said, never a refusal.
        let project = match self.project() {
            Ok(project) => project,
            Err(why) => {
                return Some(sentence(&format!(
                    "where the seat's calls go cannot be checked: {why}"
                )));
            }
        };
        let input = crate::routing::seat_input(project.snapshot.seats().get(seat)?);
        let facts = crate::routing::facts(&project.snapshot, &project.accounts.loaded, None);
        review(&project, &input.name, &resolve_seat(&input, &facts))
    }

    async fn test(self: Arc<Self>, by: Actor, ask: TestModelAsk) -> Tested {
        if !matches!(by, Actor::Human { .. }) {
            return Err(refused("Only a person tests a model. Nothing was sent."));
        }
        // Before the cost: a refusal there names the model.
        if let Some(words) = key_as_model(&ask.model).or_else(|| hidden_model(&ask.model)) {
            return Err(refused(&words));
        }
        let Some(_turn) = Turn::take(&self) else {
            return Err(TestRefusal {
                kind: TestRefusalKind::Running,
                words: "Another model is being tested. Wait until it ends, then test this one. Nothing was sent.".into(),
            });
        };
        let desk = self.clone();
        let project = blocking(move || desk.project())
            .await
            .map_err(|why| refused(&why))?;
        if !project.snapshot.seats().contains_key(&ask.seat) {
            return Err(refused(
                "There is no such seat in this project. Nothing was sent.",
            ));
        }
        let choice = ModelChoice::new(&ask.account, &ask.model);
        let facts = crate::routing::facts(&project.snapshot, &project.accounts.loaded, None);
        let cost = test_cost(&project, &choice, &cost_of(&choice, &facts))
            .map_err(|why| refused(&format!("{why} Nothing was sent.")))?;
        if cost != ask.cost {
            return Err(TestRefusal {
                kind: TestRefusalKind::CostChanged,
                words: format!(
                    "This test now costs something else than was shown: {cost}. Nothing was sent. Test again to accept it."
                ),
            });
        }
        let parts = &self.parts;
        let over = Over {
            places: &parts.places,
            secrets: &parts.secrets,
            egress: &parts.egress,
            store: &parts.store,
            root: &parts.root,
            snapshot: &project.snapshot,
            unsaved: &parts.unsaved,
        };
        let (said, found) = probe_open(&over, &ask.account, &ask.model).await;
        match found {
            Ok(found) => Ok(tested(found, said)),
            // What was said (a call not settled, say) goes with the refusal.
            Err(why) => {
                let all: Vec<String> = std::iter::once(&why)
                    .chain(&said)
                    .map(|w| sentence(w))
                    .collect();
                Err(refused(&all.join(" ")))
            }
        }
    }
}

type Tested = Result<ModelTestedDto, TestRefusal>;

impl ModelDesk for SeatModels {
    fn models(&self, seat: &str) -> BoxFuture<Result<Option<ModelPickerDto>, String>> {
        let (desk, id) = (self.0.clone(), seat.to_string());
        Box::pin(async move {
            let reader = desk.clone();
            let found = blocking(move || {
                if !crate::config_edit::plain_id(&id) {
                    return Ok(None);
                }
                // Hashed before the load, so the hash is never newer than
                // what is shown: a change between the two refuses the pick.
                let bytes = std::fs::read(reader.parts.root.join(format!("seats/{id}.md")));
                let project = reader.project()?;
                let Some(seat) = project.snapshot.seats().get(&id).cloned() else {
                    return Ok(None);
                };
                let bytes = bytes.map_err(|e| format!("seats/{id}.md cannot be read: {e}"))?;
                Ok(Some((project, seat, am_config::sha256_hex(&bytes))))
            })
            .await?;
            let Some((project, seat, sha256)) = found else {
                return Ok(None);
            };
            let discovery = if seat.role == crate::routing::HUMAN_ROLE {
                Discovery::new()
            } else {
                desk.discover().await
            };
            blocking(move || desk.picker(&project, &seat, sha256, discovery))
                .await
                .map(Some)
        })
    }

    fn role_models(&self, role: &str) -> BoxFuture<Result<Option<ModelPickerDto>, String>> {
        let (desk, id) = (self.0.clone(), role.to_string());
        Box::pin(async move {
            let templates = am_config::role_templates::seats();
            let Some(mut seat) = templates.into_iter().find(|s| s.id == id) else {
                return Ok(None);
            };
            let reader = desk.clone();
            let project = blocking(move || reader.project()).await?;
            // As the new seat's file would name it (org_desk.rs).
            if project.snapshot.company().default_model.is_some() {
                (seat.model, seat.fallback) = (None, Vec::new());
            }
            let discovery = if seat.role == crate::routing::HUMAN_ROLE {
                Discovery::new()
            } else {
                desk.discover().await
            };
            // There is no file to hash: a new seat's pick is not `set`'s.
            blocking(move || desk.picker(&project, &seat, String::new(), discovery))
                .await
                .map(Some)
        })
    }

    fn plan_set(&self, ask: &SetModelAsk) -> Result<SetModelPlan, EditRefusal> {
        let (diff, widenings) = self.0.parts.editor.plan_model(ask)?;
        let slot = match ask.slot {
            ModelSlot::Model => "model",
            ModelSlot::Fallback => "first fallback",
        };
        let words = match &ask.choice {
            Some(c) => format!(
                "Sets the {slot} of the seat {} to {} › {}.",
                ask.seat,
                one_line(&c.account),
                one_line(&c.model)
            ),
            None => format!("Removes the {slot} of the seat {}.", ask.seat),
        };
        Ok(SetModelPlan {
            diff,
            words,
            widenings,
        })
    }

    fn set(
        &self,
        by: Actor,
        ask: SetModelAsk,
        consent: Option<WideningConsent>,
    ) -> Result<ModelSetDto, EditRefusal> {
        if !matches!(by, Actor::Human { .. }) {
            return Err(EditRefusal {
                kind: EditRefusalKind::Refused,
                words: "Only a person chooses a seat's model here. Nothing was written.".into(),
            });
        }
        let edited = self.0.parts.editor.set_model(by, &ask, consent.as_ref())?;
        Ok(ModelSetDto {
            edited,
            review: self.0.review_now(&ask.seat),
        })
    }

    fn test(&self, by: Actor, ask: TestModelAsk) -> BoxFuture<Tested> {
        Box::pin(self.0.clone().test(by, ask))
    }
}

/// `work` off the async runtime; a panic in it goes on.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    match tokio::task::spawn_blocking(work).await {
        Ok(done) => done,
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(_) => Err("the app is closing; nothing was done".into()),
    }
}

fn refused(words: &str) -> TestRefusal {
    TestRefusal {
        kind: TestRefusalKind::Refused,
        words: sentence(words),
    }
}

/// `words` as a sentence of the page: a capital first, a full stop last.
fn sentence(words: &str) -> String {
    let mut chars = words.chars();
    let mut out: String = chars
        .next()
        .map(|c| c.to_ascii_uppercase())
        .into_iter()
        .chain(chars)
        .collect();
    if !out.ends_with(['.', '…']) {
        out.push('.');
    }
    out
}

/// Why the seat's model, or one of its fallbacks, cannot be called until a
/// person approves where its Account sends its calls (AD-15); `None` when
/// all can. An Account that is not on this Mac is `resolve_seat`'s warning.
fn review(project: &Project, name: &str, route: &SeatRoute) -> Option<String> {
    let first = route.model.iter().map(|m| (format!("{name}'s model"), m));
    let rest = route
        .fallback
        .iter()
        .map(|f| (format!("{name}'s fallback"), f));
    let mut said: Vec<String> = Vec::new();
    for (what, choice) in first.chain(rest) {
        let model = ModelRef {
            account: choice.account.clone(),
            model: choice.model.clone(),
        };
        let Ok(place) = crate::prices::locality(&project.accounts.loaded, "", &model, "") else {
            continue;
        };
        if let Err(why) = crate::providers::callable(&place, &project.accounts.approved) {
            said.push(sentence(&crate::providers::not_callable_words(
                &what, &model, &why, "",
            )));
        }
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// What "Test this model" costs at most, in words, or why it cannot be
/// tested. Always the same words for the same project, so the body's can be
/// compared.
fn test_cost(project: &Project, choice: &ModelChoice, cost: &Cost) -> Result<String, String> {
    let loaded = &project.accounts.loaded;
    if reserved_local_account(&choice.account).is_some() {
        return Ok(Cost::Local.words());
    }
    let Some(provider) = crate::routing::provider_of(&choice.account, loaded) else {
        return Err(format!(
            "This model cannot be tested: the Account {} is not on this Mac.",
            one_line(&choice.account)
        ));
    };
    if provider == OLLAMA_PROVIDER {
        return Err(
            "This model cannot be tested: an added Ollama Account is not tested in this version."
                .into(),
        );
    }
    if *cost == Cost::Local {
        return Ok(cost.words());
    }
    probe::most_words(&project.snapshot, provider, &choice.model)
}

/// The probe's result as the sheet says it. No text of the model's is in it.
fn tested(found: Found, said: Vec<String>) -> ModelTestedDto {
    let reads = |names: &[&str], one: &str, more: &str| {
        let verb = if names.len() == 1 { one } else { more };
        format!("{} {verb}", chip_names(names))
    };
    let mut words: Vec<String> = found
        .lines
        .iter()
        .filter(|l| !l.ends_with(" passed"))
        .cloned()
        .collect();
    if !found.tested.is_empty() {
        words.push(format!(
            "Its {} tested on this Mac.",
            reads(&found.tested, "reads", "read")
        ));
    }
    if !found.known.is_empty() {
        words.push(format!(
            "Its {} not read tested.",
            reads(&found.known, "does", "do")
        ));
    }
    let blocks = found.blocks.trim_start_matches(['.', ' ']);
    let notes = said
        .iter()
        .chain(&found.not_probed)
        .map(String::as_str)
        .chain((!blocks.is_empty()).then_some(blocks))
        .map(sentence)
        .collect();
    ModelTestedDto {
        passed: found.passed,
        sentence: words.join(" "),
        lines: found.lines,
        notes,
    }
}

// ----------------------------------------------------------------- the rows

/// Everything a row of the picker is read from.
struct Rows<'a> {
    project: &'a Project,
    seat: &'a SeatInput,
    route: &'a SeatRoute,
    facts: &'a RouteFacts,
    probes: Vec<ProbeRow>,
    file_probes: Vec<FileProbeRow>,
    zone: jiff::tz::TimeZone,
}

impl Rows<'_> {
    fn group(&self, group: AccountGroup) -> ModelGroupDto {
        let id = &group.account;
        let typed = crate::routing::provider_of(id, &self.project.accounts.loaded)
            == Some(OPENAI_COMPATIBLE_PROVIDER);
        // The hidden names of an Account are one row, the seat's own model's
        // if it is one: the page tells rows apart by their model.
        let current = self.route.model.as_ref().filter(|m| m.account == *id);
        let names = || group.models.iter().map(|m| &m.model);
        let hidden = names()
            .find(|m| key_shaped_model(m) && current.is_some_and(|c| c.model == **m))
            .or_else(|| names().find(|m| key_shaped_model(m)));
        let rows: Vec<ModelRowDto> = group
            .models
            .iter()
            .filter(|m| !key_shaped_model(&m.model) || Some(&m.model) == hidden)
            .map(|m| self.row(&ModelChoice::new(id, &m.model)))
            .collect();
        ModelGroupDto {
            words: rows.is_empty().then(|| self.no_rows(id, typed)),
            account: group.account,
            label: group.label,
            on_this_mac: group.local,
            typed,
            rows,
        }
    }

    /// Why the Account `id` has no row.
    fn no_rows(&self, id: &str, typed: bool) -> String {
        let Some(endpoint) = reserved_local_account(id) else {
            return if typed {
                "No model of this Account is known. Type its model's id to use it.".into()
            } else {
                "No model of this Account is known. Add one to models/capabilities.yaml or models/prices.yaml.".into()
            };
        };
        let server = local_server(id, &endpoint);
        let name = server.name;
        match self.facts.local.get(id) {
            Some(LocalHealth::Unhealthy { why }) if !why.starts_with(local::NOT_ANSWERING) => {
                sentence(&one_line(why))
            }
            Some(LocalHealth::Healthy { .. }) if id == LOCAL_OLLAMA => {
                "Ollama is running, but no model is pulled. Run ollama pull <model>, then open this list again.".into()
            }
            Some(LocalHealth::Healthy { .. }) => {
                format!("{name} is running, but lists no chat model. Get one in {name}, then open this list again.")
            }
            _ => format!(
                "{name} is not answering on this Mac. Start {}, then open this list again.",
                server.start
            ),
        }
    }

    /// The model as its local server lists it now, by either of its ids.
    fn listed(&self, choice: &ModelChoice) -> Option<&LocalModel> {
        match self.facts.local.get(&choice.account)? {
            LocalHealth::Healthy { models, .. } => models.iter().find(|m| {
                m.kind == LocalModelKind::Chat
                    && (m.id == choice.model || m.call_id() == choice.model)
            }),
            LocalHealth::Unhealthy { .. } => None,
        }
    }

    fn row(&self, choice: &ModelChoice) -> ModelRowDto {
        let snapshot = &self.project.snapshot;
        let loaded = &self.project.accounts.loaded;
        let provider = crate::routing::provider_of(&choice.account, loaded);
        let destination = probe::destination(&choice.account, loaded).unwrap_or_default();
        let of_this =
            |account: &str, model: &str| account == choice.account && model == choice.model;
        let date = |at: &str| probe::local_date(at, &self.zone);

        // The files' facts, then what the local server's own list says.
        let mut known = provider
            .and_then(|p| am_config::merged_capability(p, &choice.model, snapshot.capabilities()))
            .map(|m| m.facts())
            .unwrap_or_default();
        let listed = self.listed(choice);
        if known.tools.is_none() {
            known.tools = listed.and_then(|m| m.tools).map(|value| Fact {
                value,
                from: Known::LocalList,
            });
        }
        let window = listed.and_then(|m| m.loaded_contexts.iter().flatten().next().copied());
        let cost = cost_of(choice, self.facts);
        let probe = self
            .probes
            .iter()
            .find(|p| of_this(&p.account_id, &p.model))
            .map(|p| ProbeFact {
                passed: p.passed,
                date: date(&p.probed_at),
                destination: p.destination.clone(),
            });
        let mut all = chips(&known, &cost, probe.as_ref(), &destination);
        if let Some(window) = window
            && let Some(chip) = all.iter_mut().find(|c| c.kind == ChipKind::Context)
        {
            chip.value = format!("{} (loaded)", thousands(window.into()));
            chip.mark = Mark::Known(Known::LocalList);
        }
        let tools_tested = all
            .iter()
            .any(|c| c.kind == ChipKind::Tools && matches!(c.mark, Mark::Tested { .. }));

        let file_facts = provider
            .and_then(|p| am_config::merged_file_inputs(p, &choice.model, snapshot.capabilities()))
            .map(|m| m.file_facts())
            .unwrap_or_default();
        let file_probes: Vec<FileProbeFact> = self
            .file_probes
            .iter()
            .filter(|p| of_this(&p.account_id, &p.model))
            .filter_map(|p| {
                Some(FileProbeFact {
                    chip: FileChip::parse(&p.chip)?,
                    passed: p.passed,
                    date: date(&p.probed_at),
                    destination: p.destination.clone(),
                })
            })
            .collect();
        let shown = |chips: Vec<Chip>| -> Vec<ModelChipDto> {
            chips
                .iter()
                .filter_map(|c| chip_dto(c, &choice.account))
                .collect()
        };
        let files = shown(file_chips(&file_facts, &file_probes, &destination));
        let text_only = files.is_empty().then(|| "Files: text only".to_string());
        let mut chips = shown(all);
        chips.extend(files);

        let (test_cost, test_blocked) = match test_cost(self.project, choice, &cost) {
            Ok(words) => (Some(words), None),
            Err(why) => (None, Some(why)),
        };
        ModelRowDto {
            account: choice.account.clone(),
            // Story 12.67: the page finds the value in use by the marker,
            // and a marker that comes back is refused.
            model: shown_model(&choice.model),
            recommended: self
                .route
                .recommended
                .as_ref()
                .filter(|r| r.choice == *choice)
                .map(|r| format!("Recommended for {}", r.role)),
            cost: cost.words(),
            chips,
            files: text_only,
            warnings: row_warnings(
                self.seat,
                choice,
                known.tools.map(|f| f.value),
                tools_tested,
                self.facts,
            ),
            test_cost,
            test_blocked,
        }
    }
}

/// `chip` as the picker draws it: only one that holds, and never the cost,
/// which is the row's own text.
fn chip_dto(chip: &Chip, account: &str) -> Option<ModelChipDto> {
    let (kind, words) = match chip.kind {
        ChipKind::Cost => return None,
        ChipKind::Tools => ("tools", chip.kind.label().to_string()),
        ChipKind::StructuredOutput => ("structured-output", chip.kind.label().to_string()),
        ChipKind::Context => ("context", format!("{} {}", chip.kind.label(), chip.value)),
        ChipKind::File(_) => ("files", chip.kind.label().to_string()),
    };
    if chip.value == "no" {
        return None;
    }
    let (mark, source) = match &chip.mark {
        Mark::NotKnown => return None,
        Mark::Known(Known::LocalList) => {
            let name = reserved_local_account(account)
                .map_or("the server", |e| local_server(account, &e).name);
            ("known", format!("Known from {name}'s own list"))
        }
        Mark::Known(Known::Shipped) => (
            "known",
            format!("Known from the {}", Known::Shipped.words()),
        ),
        Mark::Known(from) => ("known", format!("Known from {}", from.words())),
        Mark::Tested { date } => ("tested", format!("Tested on this Mac, {}", day(date))),
    };
    Some(ModelChipDto {
        kind: kind.into(),
        words,
        mark: mark.into(),
        source,
    })
}

/// `2026-12-04` as `4 Dec 2026`; other text as it is.
fn day(date: &str) -> String {
    date.parse::<jiff::civil::Date>().map_or_else(
        |_| date.to_string(),
        |d| d.strftime("%-d %b %Y").to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_reads_as_a_person_writes_it() {
        assert_eq!(day("2026-12-04"), "4 Dec 2026");
        assert_eq!(day("2026-11-12"), "12 Nov 2026");
        assert_eq!(day("not a day"), "not a day");
    }

    /// A probe whose image part alone failed passed its two calls; the
    /// sentence says what failed and which chips do not read tested.
    #[test]
    fn a_result_names_what_failed_and_what_is_not_tested() {
        let dto = tested(
            Found {
                lines: vec![
                    "Tool call passed".into(),
                    "Schema output passed".into(),
                    "Reads images failed: it did not name the word.".into(),
                ],
                not_probed: vec!["Reads audio not probed: none ships".into()],
                tested: vec!["Tools", "Structured output"],
                known: vec!["Reads images"],
                passed: true,
                blocks: ". The app's network check blocked it".into(),
            },
            vec!["a probe call was not settled (busy)".into()],
        );
        assert!(dto.passed);
        assert_eq!(
            dto.sentence,
            "Reads images failed: it did not name the word. Its Tools and Structured output chips read tested on this Mac. Its Reads images chip does not read tested."
        );
        assert_eq!(
            dto.notes,
            [
                "A probe call was not settled (busy).",
                "Reads audio not probed: none ships.",
                "The app's network check blocked it.",
            ]
        );
    }
}
