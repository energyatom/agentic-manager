//! The `http-reader` connector (story 12.1, AD-39): a Source's pages,
//! fetched through the [`Fetcher`], read by the isolated extract child and
//! mapped to typed rows. It calls no model, reads no table and builds its
//! requests from the Source file alone.

use std::sync::Arc;

use am_domain::{
    BoxFuture, FetchRefused, FetchedPage, Fetcher, HostPattern, PageConnector, PageContent,
    PageExtract, PageRead, PageRequest, PageRows, UntrustedContent,
};
use sha2::{Digest, Sha256};

use crate::mapping::Mapping;

/// The extract child's own input limit (AD-30).
const PAGE_MAX: u64 = 32 * 1024 * 1024;

/// What a Source file says of its pages.
#[derive(Debug, Clone)]
pub struct HttpSource {
    pub id: String,
    pub owner_seat: String,
    /// `scope.url`, then `scope.seeds`.
    pub pages: Vec<String>,
    /// `scope.allowed_hosts`.
    pub hosts: Vec<HostPattern>,
    /// `limits.rate_per_host`.
    pub min_interval_ms: u64,
    pub mapping: Mapping,
}

#[derive(Clone)]
pub struct HttpReader {
    source: Arc<HttpSource>,
    fetcher: Arc<dyn Fetcher>,
    extract: Arc<dyn PageExtract>,
}

impl HttpReader {
    pub const KIND: &'static str = "http-reader";

    pub fn new(
        source: HttpSource,
        fetcher: Arc<dyn Fetcher>,
        extract: Arc<dyn PageExtract>,
    ) -> HttpReader {
        HttpReader {
            source: Arc::new(source),
            fetcher,
            extract,
        }
    }

    async fn page(&self, url: String, max_bytes: u64) -> PageRead {
        let request = PageRequest {
            source: self.source.id.clone(),
            seat: self.source.owner_seat.clone(),
            url,
            hosts: self.source.hosts.clone(),
            max_bytes: max_bytes.min(PAGE_MAX),
            min_interval_ms: self.source.min_interval_ms,
        };
        match self.fetcher.fetch(request).await {
            Ok(page) => PageRead {
                bytes: page.body.len() as u64,
                rows: self.rows(page).await,
                used: None,
            },
            Err(why) => PageRead {
                bytes: match &why {
                    FetchRefused::Cut { bytes, .. } => *bytes,
                    _ => 0,
                },
                rows: Err(why),
                used: None,
            },
        }
    }

    async fn rows(&self, page: FetchedPage) -> Result<PageRows, FetchRefused> {
        let charset = charset_of(&page).map_err(FetchRefused::Failed)?;
        let sha256 = hex::encode(Sha256::digest(&page.body));
        let label = format!("source:{}@{sha256}", self.source.id);
        let read = self
            .extract
            .extract_page(label, charset, page.body)
            .await
            .map_err(|r| FetchRefused::Failed(r.words))?;
        let content = match read.content() {
            UntrustedContent::Text(text) => serde_json::from_str::<PageContent>(text).ok(),
            _ => None,
        }
        .ok_or_else(|| FetchRefused::Failed("the parser's answer cannot be read".into()))?;
        let mapped = self
            .source
            .mapping
            .apply(&content, &page.url)
            .map_err(FetchRefused::Failed)?;
        Ok(PageRows {
            url: page.url,
            sha256,
            rows: mapped.rows,
            rejected: mapped.rejected,
        })
    }
}

impl PageConnector for HttpReader {
    fn kind(&self) -> &'static str {
        HttpReader::KIND
    }

    fn pages(&self) -> Vec<String> {
        let mut pages: Vec<String> = Vec::new();
        for page in &self.source.pages {
            if !pages.contains(page) {
                pages.push(page.clone());
            }
        }
        pages
    }

    fn read(&self, url: String, max_bytes: u64) -> BoxFuture<PageRead> {
        let reader = self.clone();
        Box::pin(async move { reader.page(url, max_bytes).await })
    }
}

/// The header's charset, when the answer is an HTML page (or does not say
/// what it is).
fn charset_of(page: &FetchedPage) -> Result<Option<String>, String> {
    let Some(header) = &page.content_type else {
        return Ok(None);
    };
    let mut parts = header.split(';').map(str::trim);
    let media = parts.next().unwrap_or_default().to_ascii_lowercase();
    if !matches!(media.as_str(), "" | "text/html" | "application/xhtml+xml") {
        return Err("it is not an HTML page".into());
    }
    Ok(parts
        .filter_map(|p| p.split_once('='))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case("charset"))
        .map(|(_, value)| value.trim().trim_matches('"').to_string()))
}
