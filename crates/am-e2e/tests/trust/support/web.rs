//! The web Source rig (story 12.1, AD-39): the `web-pages` fixture project
//! and `agentic sources` run in process, its requests going through am-net's
//! real client over the scripted resolver and transport of `egress.rs`, and
//! its pages read by the real extract child. No network, no model.
#![allow(dead_code)]

use std::sync::Arc;

use am_app::cli::RunEgress;
use am_domain::EgressClient;
use am_net::{NetEgress, Seams};
use am_store::{LoadPageRow, RowRecord};
use am_testkit::FakeTerminal;
use serde_json::Value;

use crate::drop_rig::{Env, Ran, isolated};
use crate::egress::{Reply, ScriptedResolver, ScriptedTransport, roomy};

pub const LIST: &str = "https://docs.example.org/list";
pub const DOCS_ROBOTS: &str = "https://docs.example.org/robots.txt";
pub const CDN_LIST: &str = "https://cdn.example.org/list";
pub const CDN_ROBOTS: &str = "https://cdn.example.org/robots.txt";

/// Page `n` of a Source made by [`Web::add_source`].
pub fn numbered(n: usize) -> String {
    format!("https://docs.example.org/p/{n}")
}

/// `fixtures/http/web-pages/<name>`.
pub fn page(name: &str) -> String {
    let path = am_testkit::fixture(&format!("http/web-pages/{name}"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A 200 with an HTML body.
pub fn html(body: &str) -> Reply {
    Reply {
        headers: vec![("content-type".into(), "text/html; charset=utf-8".into())],
        ..Reply::ok(body)
    }
}

pub fn status(code: u16) -> Reply {
    Reply {
        status: code,
        ..Reply::ok("")
    }
}

/// am-net's client over the scripted seams, for whatever directory and
/// audit sink the command hands it.
pub fn egress_over(transport: &Arc<ScriptedTransport>) -> RunEgress {
    let transport = transport.clone();
    Arc::new(move |directory, secrets, audit| {
        Arc::new(NetEgress::with_seams(
            directory,
            secrets,
            audit,
            Seams {
                resolver: ScriptedResolver::standard(),
                transport: transport.clone(),
                limits: am_net::Limits {
                    max_response_bytes: 64 << 20,
                    ..roomy()
                },
            },
        )) as Arc<dyn EgressClient>
    })
}

pub struct Web {
    pub env: Env,
    pub transport: Arc<ScriptedTransport>,
}

impl Web {
    /// The project confirmed; both hosts answer robots.txt with a 404.
    pub fn new() -> Web {
        let transport = ScriptedTransport::new();
        transport.on(DOCS_ROBOTS, status(404));
        transport.on(CDN_ROBOTS, status(404));
        Web {
            env: Env::confirmed_project("web-pages"),
            transport,
        }
    }

    pub async fn sources(&self, args: &[&str]) -> Ran {
        self.env
            .sources(
                args,
                Ok(isolated(&self.env.helper)),
                FakeTerminal::new(),
                egress_over(&self.transport),
            )
            .await
    }

    pub async fn load(&self, source: &str) -> Ran {
        self.sources(&["load", source]).await
    }

    /// Adds an http-reader Source of `pages` pages (`/p/1`, `/p/2`, …), one
    /// row a page, with `limits` (YAML lines), and confirms the files
    /// (story 12.2). Every page answers.
    pub fn add_source(&self, id: &str, pages: usize, limits: &str) {
        let mut text = format!(
            "schema_version: 2\nname: {id}\ntype: http-reader\nowner_seat: keeper\nscope:\n  seeds:\n"
        );
        for n in 1..=pages {
            text.push_str(&format!("    - {}\n", numbered(n)));
            self.transport.on(
                &numbered(n),
                html(&format!("<title>Page {n}</title><p>Words")),
            );
        }
        text.push_str(
            "output:\n  table: pages\n  key: address\n  mapping:\n    address: url\n    title: title\n",
        );
        if !limits.is_empty() {
            text.push_str(&format!("limits:\n{limits}"));
        }
        text.push_str("terms_checked: 2026-12-01\n");
        std::fs::write(self.env.root.join(format!("sources/{id}.yaml")), text).unwrap();
        self.env.owner_confirms_files();
    }

    /// The pages requested so far, without the robots.txt files.
    pub fn pages_requested(&self) -> Vec<String> {
        let mut urls = self.requested();
        urls.retain(|u| !u.ends_with("/robots.txt"));
        urls
    }

    /// The URLs requested so far, in order.
    pub fn requested(&self) -> Vec<String> {
        self.transport.hops().into_iter().map(|h| h.url).collect()
    }

    /// The rows of `table`, by the text of their key column.
    pub fn rows(&self, table: &str, key: &str) -> Vec<(String, RowRecord)> {
        let mut rows: Vec<(String, RowRecord)> = self
            .env
            .reader()
            .table_rows_of(table)
            .unwrap()
            .into_iter()
            .map(|r| {
                let data: Value = serde_json::from_str(&r.data).unwrap();
                (data[key].as_str().unwrap_or_default().to_string(), r)
            })
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        rows
    }

    /// The ingest report of a load.
    pub fn report(&self, run_id: &str) -> Vec<LoadPageRow> {
        self.env.reader().load_pages(run_id).unwrap()
    }

    /// The args of every `source.fetched` entry of `source`.
    pub fn fetches(&self, source: &str) -> Vec<std::collections::BTreeMap<String, String>> {
        self.env
            .reader()
            .audit_args("source.fetched", &format!("source:{source}"))
            .unwrap()
    }
}
