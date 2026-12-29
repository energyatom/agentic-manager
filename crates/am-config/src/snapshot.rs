//! The immutable `ConfigSnapshot` (AD-16): every entity by id, keyed by a
//! sha256 over the sorted (path, bytes) pairs of the files it was read from.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

use crate::entities::*;

/// One loaded project. Built only when no file had an error; never changed
/// after it is built (a reload builds a new one).
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigSnapshot {
    pub(crate) hash: String,
    pub(crate) company: Company,
    pub(crate) prices: Prices,
    pub(crate) capabilities: Capabilities,
    pub(crate) tools: ToolsConfig,
    pub(crate) seats: BTreeMap<String, Seat>,
    pub(crate) workflows: BTreeMap<String, Workflow>,
    pub(crate) tables: BTreeMap<String, Table>,
    pub(crate) schemas: BTreeMap<String, serde_json::Value>,
    pub(crate) dashboards: BTreeMap<String, Dashboard>,
    pub(crate) sources: BTreeMap<String, Source>,
    pub(crate) skills: BTreeMap<String, Skill>,
}

impl ConfigSnapshot {
    /// Story 4.17 (AD-15 *Create*; review round 1): the empty grant set a
    /// created `company.yaml` is compared against: no team, `accepts`,
    /// default model, budget, search provider, tool setting, MCP server,
    /// price, rate, seat, workflow, table, dashboard, Source, schema or
    /// skill, and the loader's default caps. Only words and facts that
    /// grant nothing are this snapshot's own (the company's name, time
    /// zone, currency and week start; the model capability facts).
    pub(crate) fn empty_grants(&self) -> ConfigSnapshot {
        let c = &self.company;
        ConfigSnapshot {
            hash: String::new(),
            company: Company {
                project_id: c.project_id.clone(),
                name: c.name.clone(),
                description: c.description.clone(),
                timezone: c.timezone.clone(),
                currency: c.currency.clone(),
                week_start: c.week_start.clone(),
                max_chain_depth: crate::kinds::DEFAULT_MAX_CHAIN_DEPTH,
                max_chain_spend: None,
                teams: Vec::new(),
                hats: Vec::new(),
                goals: Vec::new(),
                guidance: Vec::new(),
                default_model: None,
                budget: None,
            },
            prices: Prices::default(),
            capabilities: self.capabilities.clone(),
            tools: ToolsConfig::default(),
            seats: BTreeMap::new(),
            workflows: BTreeMap::new(),
            tables: BTreeMap::new(),
            schemas: BTreeMap::new(),
            dashboards: BTreeMap::new(),
            sources: BTreeMap::new(),
            skills: BTreeMap::new(),
        }
    }

    /// Lowercase hex sha256 of the project's config files; the same files
    /// give the same hash wherever the project folder is.
    pub fn hash(&self) -> &str {
        &self.hash
    }
    pub fn company(&self) -> &Company {
        &self.company
    }
    pub fn prices(&self) -> &Prices {
        &self.prices
    }
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }
    pub fn tools(&self) -> &ToolsConfig {
        &self.tools
    }
    pub fn seats(&self) -> &BTreeMap<String, Seat> {
        &self.seats
    }
    pub fn workflows(&self) -> &BTreeMap<String, Workflow> {
        &self.workflows
    }
    pub fn tables(&self) -> &BTreeMap<String, Table> {
        &self.tables
    }
    /// Step output schemas (`schemas/<id>.json`) as JSON values.
    pub fn schemas(&self) -> &BTreeMap<String, serde_json::Value> {
        &self.schemas
    }
    pub fn dashboards(&self) -> &BTreeMap<String, Dashboard> {
        &self.dashboards
    }
    pub fn sources(&self) -> &BTreeMap<String, Source> {
        &self.sources
    }
    /// Skill folders (`skills/<id>/`) by id. Instructions only (AD-38).
    pub fn skills(&self) -> &BTreeMap<String, Skill> {
        &self.skills
    }
    /// The children that run as the owner which this snapshot enables
    /// (AD-13, AD-15), one reason each in the words of
    /// [`crate::decisions_locked`]: a stdio MCP server, a Source with
    /// `render: true`. Empty when it enables none. Read from the snapshot
    /// itself, so a caller that pins the snapshot checks what it pins.
    pub fn owner_children(&self) -> Vec<String> {
        let servers = self
            .tools
            .mcp_servers
            .iter()
            .filter(|s| s.transport == "stdio")
            .map(|s| crate::stdio_server_words(&s.id));
        let sources = self
            .sources
            .values()
            .filter(|s| s.render)
            .map(|s| crate::rendering_source_words(&s.id));
        servers.chain(sources).collect()
    }
    /// The host patterns `seat` may reach (AD-12, AD-48): exactly the
    /// seat's own `allowed_hosts`, never an Account's endpoint; none for an
    /// unknown seat.
    pub fn allowed_hosts(&self, seat: &str) -> &[am_domain::HostPattern] {
        self.seats
            .get(seat)
            .map_or(&[], |s| s.allowed_hosts.as_slice())
    }
    /// Story 12.2 (AD-11): the uses per step the project's files set, by
    /// (seat, built-in tool): the seat's `tool_limits`, else `tools.yaml`'s
    /// `max_uses_per_step`. A pair not here has the tool's own default.
    pub fn tool_limits(&self) -> BTreeMap<(String, String), u32> {
        let mut limits = BTreeMap::new();
        for seat in self.seats.values() {
            // The seat's own come last, so they win.
            for t in self.tools.builtin.iter().chain(&seat.tool_limits) {
                if let Some(n) = t.max_uses_per_step {
                    limits.insert((seat.id.clone(), t.id.clone()), n);
                }
            }
        }
        limits
    }
}

/// sha256 over (path, bytes) pairs sorted by path. Each pair is framed by
/// lengths so that no two different file sets give the same input.
pub(crate) fn content_hash(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut h = Sha256::new();
    for (path, bytes) in files {
        h.update((path.len() as u64).to_le_bytes());
        h.update(path.as_bytes());
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    hex::encode(h.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
        pairs
            .iter()
            .map(|(p, b)| (p.to_string(), b.as_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn framing_separates_path_from_bytes() {
        let a = content_hash(&files(&[("ab", "c")]));
        let b = content_hash(&files(&[("a", "bc")]));
        assert_ne!(a, b);
        assert_eq!(a, content_hash(&files(&[("ab", "c")])));
        assert_eq!(a.len(), 64);
    }
}
