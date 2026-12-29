//! A web page (story 12.1, AD-39, AD-30): decoded to UTF-8, parsed once by
//! scraper for its tables and links, its main content found by dom_smoothie
//! and written as Markdown by htmd (docs/crate-notes/). Everything runs in
//! the extract child; nothing here fetches, runs a script or cleans a value.
//!
//! The walk below keeps its own place in the tree, so no page is too deep
//! for it; dom_smoothie and htmd recurse, so a page nested deeper than
//! [`MAX_DEPTH`] is refused before they see it. Neither can be interrupted:
//! the parent's clock and the child's heap limit are what stop them.

use am_domain::{PageCell, PageContent, PageLink, PageTable};
use dom_smoothie::{Config, Readability};
use encoding_rs::Encoding;
use htmd::HtmlToMarkdown;
use htmd::options::{NestingDepthLimit, Options};
use scraper::{Html, Node};

use crate::sheet::{Budget, CELL_COST};
use crate::{Deadline, ExtractCaps, Output, Refusal};

/// Nested elements, `<html>` and `<body>` included (owner, 2026-12-29).
pub(crate) const MAX_DEPTH: u32 = 128;
/// Where a `<meta>` charset is looked for (the HTML standard's prescan).
const META_WITHIN: usize = 1024;
/// The HTML standard's own limits of a cell's spans.
const MAX_COLSPAN: usize = 1000;
const MAX_ROWSPAN: usize = 65_534;
/// How many nodes are walked between two looks at the clock.
const NODES_PER_CHECK: u32 = 4096;

/// How often a page's `noscript` parts are taken out before it is refused.
const MAX_PASSES: usize = 3;

pub(crate) fn page(
    input: &[u8],
    charset: Option<&str>,
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Output, Refusal> {
    let mut text = decode(input, charset);
    let mut budget = Budget::new(caps);
    if text.len() as u64 > caps.max_expanded_bytes {
        return Err(Refusal::ExpandedTooLarge {
            cap: caps.max_expanded_bytes,
        });
    }
    let mut html = Html::parse_document(&text);
    deadline.check()?;
    // Written out, a page can parse to another tree: what is checked is the
    // tree of the text that is read below.
    let mut passes = 0;
    while take_out_noscript(&mut html) {
        passes += 1;
        if passes > MAX_PASSES {
            return Err(Refusal::Unreadable {
                reason: "its `noscript` parts cannot be taken out".into(),
            });
        }
        text = html.html();
        // Written out it can be longer.
        if text.len() as u64 > caps.max_expanded_bytes {
            return Err(Refusal::ExpandedTooLarge {
                cap: caps.max_expanded_bytes,
            });
        }
        deadline.check()?;
        html = Html::parse_document(&text);
        deadline.check()?;
    }
    let mut page = tables_and_links(&html, &mut budget, deadline)?;
    drop(html);
    deadline.check()?;
    let article = main_content(&text);
    deadline.check()?;
    let (html, skip) = match &article {
        Some((title, html)) => {
            if !title.is_empty() {
                page.title = title.clone();
            }
            (html.as_str(), vec!["script", "style", "noscript"])
        }
        // No article was found, as on a page that is mostly a table.
        None => (text.as_str(), vec!["script", "style", "noscript", "head"]),
    };
    page.markdown = markdown(html, skip)?;
    deadline.check()?;
    budget.charge((page.markdown.len() + page.title.len()) as u64)?;
    Ok(Output::Page(page))
}

/// What a page costs of the expansion budget; the parent counts it again.
pub(crate) fn cost(page: &PageContent) -> u64 {
    let link = |l: &Option<String>| l.as_ref().map_or(0, String::len);
    let mut bytes = page.title.len() + page.markdown.len() + link(&page.base);
    let mut items = page.tables.len() + page.links.len();
    for table in &page.tables {
        items += table.headers.len();
        bytes += table.headers.iter().map(String::len).sum::<usize>();
        for cell in table.rows.iter().flatten() {
            items += 1;
            bytes += cell.text.len() + link(&cell.link);
        }
    }
    for l in &page.links {
        bytes += l.text.len() + l.url.len();
    }
    bytes as u64 + items as u64 * CELL_COST
}

/// By byte-order mark, the response header, the page's `<meta>`, then as
/// UTF-8 when it is that, else windows-1252. Bytes that do not decode
/// become U+FFFD, as in a browser.
fn decode(input: &[u8], charset: Option<&str>) -> String {
    let named = |label: &str| Encoding::for_label(label.trim().as_bytes());
    if let Some((encoding, bom)) = Encoding::for_bom(input) {
        let (text, _) = encoding.decode_without_bom_handling(&input[bom..]);
        return text.into_owned();
    }
    let encoding = charset
        .and_then(named)
        .or_else(|| meta_charset(input).as_deref().and_then(named))
        .unwrap_or_else(|| match std::str::from_utf8(input) {
            Ok(_) => encoding_rs::UTF_8,
            Err(_) => encoding_rs::WINDOWS_1252,
        });
    let (text, _) = encoding.decode_without_bom_handling(input);
    text.into_owned()
}

/// The charset a `<meta>` tag near the page's start names.
fn meta_charset(input: &[u8]) -> Option<String> {
    let start = &input[..input.len().min(META_WITHIN)];
    let start = String::from_utf8_lossy(start).to_ascii_lowercase();
    start.split("<meta").skip(1).find_map(|tag| {
        let tag = tag.split('>').next()?;
        let value = tag.split_once("charset")?.1.trim_start();
        let value = value.strip_prefix('=')?.trim_start();
        let value = value.trim_start_matches(['"', '\'']);
        let end = value.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | '/'));
        let label = &value[..end.unwrap_or(value.len())];
        // A page read far enough to find its tag is not UTF-16.
        Some(match label.starts_with("utf-16") {
            true => "utf-8".to_string(),
            false => label.to_string(),
        })
    })
}

/// Takes every `<noscript>` out; whether there was one. scraper parses as a
/// browser that runs scripts, so what one holds is text to it; dom_smoothie
/// and htmd would read elements there that the walk never counted.
fn take_out_noscript(html: &mut Html) -> bool {
    let found: Vec<_> = html
        .tree
        .nodes()
        .filter(|n| {
            n.value()
                .as_element()
                .is_some_and(|e| e.name() == "noscript")
        })
        .map(|n| n.id())
        .collect();
    for id in &found {
        if let Some(mut node) = html.tree.get_mut(*id) {
            node.detach();
        }
    }
    !found.is_empty()
}

/// The title and HTML of the page's main content; `None` when none stands
/// out. Its JSON-LD reader stays off (DR-513).
fn main_content(text: &str) -> Option<(String, String)> {
    let config = Config {
        disable_json_ld: true,
        ..Config::default()
    };
    let mut reader = Readability::new(text, None, Some(config)).ok()?;
    let article = reader.parse().ok()?;
    Some((article.title, article.content.to_string()))
}

fn markdown(html: &str, skip: Vec<&str>) -> Result<String, Refusal> {
    HtmlToMarkdown::builder()
        .options(Options {
            nesting_depth_limit: NestingDepthLimit::Error(MAX_DEPTH as usize),
            // Padding makes every cell as wide as the widest one.
            pad_table_cells: false,
            ..Options::default()
        })
        .skip_tags(skip)
        .build()
        .convert(html)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::InvalidData => Refusal::NestedTooDeep { cap: MAX_DEPTH },
            _ => Refusal::Unreadable {
                reason: "its text could not be written as Markdown".into(),
            },
        })
}

/// A table still open, and where its result goes.
struct OpenTable {
    at: usize,
    /// Its first row gave its headers.
    headed: bool,
    row: Vec<PageCell>,
    cell: Option<OpenCell>,
    /// By column: the cell above that covers it, and for how many rows yet.
    above: Vec<(usize, PageCell)>,
}

struct OpenCell {
    text: String,
    link: Option<String>,
    columns: usize,
    rows: usize,
}

struct Walk<'b> {
    page: PageContent,
    budget: &'b mut Budget,
    tables: Vec<OpenTable>,
    /// Open elements whose text is not the page's.
    unread: u32,
    /// The text of the link and of the title being read.
    link: Option<PageLink>,
    title: Option<String>,
}

/// The page's tables (each its own rows; a table in a cell is another
/// table), its links, its `<title>` and its `<base>`.
fn tables_and_links(
    html: &Html,
    budget: &mut Budget,
    deadline: &Deadline,
) -> Result<PageContent, Refusal> {
    let mut walk = Walk {
        page: PageContent::default(),
        budget,
        tables: Vec::new(),
        unread: 0,
        link: None,
        title: None,
    };
    let (mut depth, mut nodes) = (0u32, 0u32);
    let mut node = html.tree.root();
    loop {
        nodes = nodes.wrapping_add(1);
        if nodes.is_multiple_of(NODES_PER_CHECK) {
            deadline.check()?;
        }
        if node.value().is_element() {
            depth += 1;
            if depth > MAX_DEPTH {
                return Err(Refusal::NestedTooDeep { cap: MAX_DEPTH });
            }
        }
        walk.enter(node.value())?;
        if let Some(child) = node.first_child() {
            node = child;
            continue;
        }
        loop {
            walk.leave(node.value())?;
            if node.value().is_element() {
                depth -= 1;
            }
            if let Some(next) = node.next_sibling() {
                node = next;
                break;
            }
            match node.parent() {
                Some(parent) => node = parent,
                None => return Ok(walk.page),
            }
        }
    }
}

impl Walk<'_> {
    fn enter(&mut self, node: &Node) -> Result<(), Refusal> {
        if let Some(text) = node.as_text() {
            if self.unread == 0 {
                self.text(text);
            }
            return Ok(());
        }
        let Some(element) = node.as_element() else {
            return Ok(());
        };
        let attr = |name: &str| element.attr(name).map(|v| v.trim().to_string());
        match element.name() {
            name if unread(name) => self.unread += 1,
            _ if self.unread > 0 => {}
            "title" if self.page.title.is_empty() => self.title = Some(String::new()),
            "base" if self.page.base.is_none() => {
                self.page.base = attr("href");
                let bytes = self.page.base.as_ref().map_or(0, String::len);
                self.budget.charge(bytes as u64)?;
            }
            "table" => {
                self.budget.charge(CELL_COST)?;
                self.tables.push(OpenTable {
                    at: self.page.tables.len(),
                    headed: false,
                    row: Vec::new(),
                    cell: None,
                    above: Vec::new(),
                });
                self.page.tables.push(PageTable::default());
            }
            "td" | "th" => {
                let span = |name: &str| attr(name).and_then(|v| v.parse::<usize>().ok());
                if let Some(table) = self.tables.last_mut() {
                    table.cell = Some(OpenCell {
                        text: String::new(),
                        link: None,
                        columns: span("colspan").unwrap_or(1).clamp(1, MAX_COLSPAN),
                        // 0 is "to the end of its part of the table".
                        rows: match span("rowspan") {
                            Some(0) => MAX_ROWSPAN,
                            n => n.unwrap_or(1).min(MAX_ROWSPAN),
                        },
                    });
                }
            }
            "a" => {
                if let Some(url) = attr("href") {
                    if let Some(cell) = self.tables.last_mut().and_then(|t| t.cell.as_mut()) {
                        cell.link.get_or_insert_with(|| url.clone());
                    }
                    self.link = Some(PageLink {
                        text: String::new(),
                        url,
                    });
                }
            }
            name if breaks_text(name) => self.text(" "),
            _ => {}
        }
        Ok(())
    }

    fn leave(&mut self, node: &Node) -> Result<(), Refusal> {
        let Some(element) = node.as_element() else {
            return Ok(());
        };
        match element.name() {
            name if unread(name) => self.unread -= 1,
            _ if self.unread > 0 => {}
            "title" => {
                if let Some(title) = self.title.take() {
                    self.page.title = spaced_once(&title);
                }
            }
            "table" => {
                self.tables.pop();
            }
            "thead" | "tbody" | "tfoot" => {
                if let Some(table) = self.tables.last_mut() {
                    table.above.clear();
                }
            }
            "tr" => self.end_row()?,
            "td" | "th" => self.end_cell()?,
            "a" => {
                if let Some(mut link) = self.link.take() {
                    link.text = spaced_once(&link.text);
                    let bytes = link.text.len() + link.url.len();
                    self.budget.cell(bytes)?;
                    self.page.links.push(link);
                }
            }
            name if breaks_text(name) => self.text(" "),
            _ => {}
        }
        Ok(())
    }

    /// Text belongs to the innermost cell alone.
    fn text(&mut self, text: &str) {
        if let Some(cell) = self.tables.last_mut().and_then(|t| t.cell.as_mut()) {
            cell.text.push_str(text);
        }
        if let Some(link) = &mut self.link {
            link.text.push_str(text);
        }
        if let Some(title) = &mut self.title {
            title.push_str(text);
        }
    }

    /// A cell stands in every column and row it covers, as the HTML table
    /// model has it, so a value never shifts under another header.
    fn end_cell(&mut self) -> Result<(), Refusal> {
        let Some(table) = self.tables.last_mut() else {
            return Ok(());
        };
        let Some(open) = table.cell.take() else {
            return Ok(());
        };
        table.covered(self.budget, false)?;
        let cell = PageCell {
            text: spaced_once(&open.text),
            link: open.link,
        };
        for _ in 0..open.columns {
            let column = table.row.len();
            if open.rows > 1 {
                if table.above.len() <= column {
                    table.above.resize(column + 1, (0, PageCell::default()));
                }
                self.budget.cell(size(&cell))?;
                table.above[column] = (open.rows - 1, cell.clone());
            }
            self.budget.cell(size(&cell))?;
            table.row.push(cell.clone());
        }
        Ok(())
    }

    fn end_row(&mut self) -> Result<(), Refusal> {
        let Some(table) = self.tables.last_mut() else {
            return Ok(());
        };
        table.covered(self.budget, true)?;
        let row = std::mem::take(&mut table.row);
        if row.is_empty() {
            return Ok(());
        }
        let Some(result) = self.page.tables.get_mut(table.at) else {
            return Ok(());
        };
        if table.headed {
            self.budget.row()?;
            result.rows.push(row);
        } else {
            table.headed = true;
            result.headers = row.into_iter().map(|c| c.text).collect();
        }
        Ok(())
    }
}

impl OpenTable {
    /// Puts the cells above that cover the next columns into the row; at
    /// its end (`whole`) every one left.
    fn covered(&mut self, budget: &mut Budget, whole: bool) -> Result<(), Refusal> {
        let last = self.above.iter().rposition(|(rows, _)| *rows > 0);
        while let Some((rows, cell)) = self.above.get_mut(self.row.len()) {
            let cell = if *rows > 0 {
                *rows -= 1;
                cell.clone()
            } else if whole && last > Some(self.row.len()) {
                PageCell::default()
            } else {
                break;
            };
            budget.cell(size(&cell))?;
            self.row.push(cell);
        }
        Ok(())
    }
}

fn size(cell: &PageCell) -> usize {
    cell.text.len() + cell.link.as_ref().map_or(0, String::len)
}

/// Whether nothing inside an element is the page's own words.
fn unread(name: &str) -> bool {
    matches!(name, "script" | "style" | "template" | "noscript")
}

/// Whether an element's edge separates words.
fn breaks_text(name: &str) -> bool {
    matches!(
        name,
        "br" | "p"
            | "div"
            | "li"
            | "ul"
            | "ol"
            | "dl"
            | "dt"
            | "dd"
            | "hr"
            | "pre"
            | "section"
            | "article"
            | "blockquote"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
    )
}

/// The text as a browser shows it: every run of white space one space.
fn spaced_once(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
