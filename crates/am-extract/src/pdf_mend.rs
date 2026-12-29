//! Text pdf_oxide 0.3.82 leaves out without a word (story 5.37; DR-499,
//! DR-500, DR-501), found before the file is read for its text.
//!
//! [`readable`] looks through the page tree, the resources, and the forms the
//! pages and their annotations show, for what would hide text:
//!
//! - a layer membership rule (`/OCMD`) that hides its text with every layer
//!   on (`/AllOff`, `/AnyOff`, a `/VE` with `/Not`);
//! - a form the reader takes for something else, because its `/Subtype` is not
//!   plainly `/Form`: an escaped name, an indirect one, or one after a string
//!   that holds another `/Subtype`;
//! - a form that shows text but has no `/Font` of its own, because the font is
//!   set before the form is drawn or by an `/ExtGState`: the reader skips it as
//!   holding no text.
//!
//! What names such a rule is written again with one that shows its text, and
//! such a form is written again: it says `/Form` first, and has resources of
//! its own with an empty `/Font`. They are added to the end of the file in
//! memory, as a PDF's own incremental update; the file on disk is not touched.
//! The result is looked through again and must hold every object as written
//! and nothing left to mend; otherwise the file is refused.
//!
//! The look also says whether a form's content is so long that the reader
//! only searches it for text ([`LONG_STREAM`]): `crate::pdf` then reads the
//! pages a second way. What an annotation shows cannot be read a second way,
//! so an `ET` there that is not the operator refuses the file.
//!
//! The look is made with a reader of its own, whose warnings are dropped: it
//! meets objects the text never needs, such as pictures. The reader that
//! gives the text meets its own again, and is heard. Only an object that is
//! mended would be met repaired and in silence, so those are loaded once more
//! and heard first ([`heard`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use pdf_oxide::PdfDocument;
use pdf_oxide::content::operators::{Operator, TextElement};
use pdf_oxide::content::parser::parse_content_stream;
use pdf_oxide::lexer::name_token;
use pdf_oxide::object::{Object, ObjectRef};
use pdf_oxide::optional_content::check_ocg_excluded;

use crate::{Deadline, ExtractCaps, MissingText, Refusal, TextMarks, pdf_log, pdf_warnings};

/// Over this many bytes pdf_oxide 0.3.82 searches a content stream for `BT`
/// and `ET` instead of parsing it (`content::parser`,
/// `TEXT_PRESCAN_MIN_BYTES`), and an `ET` in a string, a name or a comment
/// ends the text there.
pub(crate) const LONG_STREAM: usize = 256 * 1024;

/// References followed one after another before giving up.
const MAX_HOPS: usize = 32;

type Dict = HashMap<String, Object>;
/// Objects to write again, by number and generation.
type Changed = BTreeMap<(u32, u16), Object>;

pub(crate) struct Readable {
    pub(crate) input: Arc<Vec<u8>>,
    /// A form's content is longer than [`LONG_STREAM`].
    pub(crate) long_form: bool,
    /// What the reader says about the objects that were mended.
    pub(crate) marks: TextMarks,
}

/// `input`, mended where the reader would leave text out without a word; a
/// file that cannot be mended is refused. One the reader cannot open, or with
/// too many pages, comes back as it is, for `crate::pdf` to say why.
pub(crate) fn readable(
    input: &[u8],
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Readable, Refusal> {
    let input = Arc::new(input.to_vec());
    let Some(found) = look(&input, caps, deadline)? else {
        return Ok(Readable {
            input,
            long_form: false,
            marks: TextMarks::default(),
        });
    };
    if found.changed.is_empty() && !found.unplaced {
        return Ok(Readable {
            input,
            long_form: found.long_form,
            marks: TextMarks::default(),
        });
    }
    let Found {
        doc,
        pages,
        changed,
        replaced,
        ..
    } = found;
    // Before the next reader opens: the heap holds one full one at a time.
    drop(doc);
    let (doc, marks) = heard(&input, changed.keys().chain(&replaced))?;
    let mended = updated(&input, &doc, &changed, deadline)?;
    let not_mended = missing(if doc.is_encrypted() {
        MissingText::Encrypted
    } else {
        MissingText::Damaged
    });
    let Some(mended) = mended else {
        return Err(not_mended);
    };
    drop(doc);
    drop(input);
    let mended = Arc::new(mended);
    match look(&mended, caps, deadline)? {
        Some(again)
            if again.changed.is_empty()
                && !again.unplaced
                && again.pages == pages
                && changed.iter().all(|(at, object)| again.holds(*at, object)) =>
        {
            Ok(Readable {
                input: mended,
                long_form: again.long_form,
                marks,
            })
        }
        _ => Err(not_mended),
    }
}

fn missing(why: MissingText) -> Refusal {
    Refusal::TextMayBeMissing { why }
}

/// A new reader of `input`, and the marks for what it says as it opens and
/// loads `objects`, those to be written again or replaced. A damaged object
/// is written as the library repaired it, so the reader that gives the text
/// has nothing left to say about it: what refuses a file there refuses it
/// here.
fn heard<'a>(
    input: &Arc<Vec<u8>>,
    objects: impl Iterator<Item = &'a (u32, u16)>,
) -> Result<(PdfDocument, TextMarks), Refusal> {
    let counts = || {
        [
            pdf_log::chars_missing(),
            pdf_log::no_char_map(),
            pdf_log::part_unread(),
        ]
    };
    let (refusing, before) = (pdf_log::refusing(), counts());
    let lost = |_| missing(MissingText::Damaged);
    let doc = PdfDocument::from_bytes(input.clone()).map_err(lost)?;
    for (id, generation) in objects {
        doc.load_object(ObjectRef::new(*id, *generation))
            .map_err(lost)?;
    }
    let said = pdf_warnings::hear(&doc.take_structured_warnings());
    if pdf_log::refusing() != refusing || said.refuses || said.cut_short {
        return Err(Refusal::DocumentNotReadWhole);
    }
    let after = counts();
    let mut marks = TextMarks {
        chars_missing: after[0] != before[0],
        no_char_map: after[1] != before[1],
        part_unread: after[2] != before[2],
    };
    marks.add(said.marks);
    Ok((doc, marks))
}

/// Whether `content` holds text under a membership rule written in the
/// content itself that hides it with every layer on. The format does not
/// allow such a rule, and it has no object to write again.
///
/// The rule can be a dictionary or, to this reader, a reference to one.
pub(crate) fn hidden_in_content(
    doc: &PdfDocument,
    content: &[u8],
    deadline: &Deadline,
) -> Result<bool, Refusal> {
    let has = |word: &[u8]| content.windows(word.len()).any(|w| w == word);
    // `#` may spell either key.
    let dictionary = || has(b"<<") && (has(b"/OCGs") || has(b"/VE") || has(b"#"));
    // An `R` standing alone.
    let reference = || {
        content.windows(3).any(|w| {
            b"\0\t\n\x0c\r ".contains(&w[0]) && w[1] == b'R' && !w[2].is_ascii_alphanumeric()
        })
    };
    // One byte is found much faster than a word, and content can be very long.
    if !(content.contains(&b'B') && has(b"BDC") && (dictionary() || reference())) {
        return Ok(false);
    }
    // Content that cannot be parsed fails the same way when it is read.
    for op in parse_content_stream(content).unwrap_or_default() {
        let Operator::BeginMarkedContentDict { tag, properties } = op else {
            continue;
        };
        if tag != "OC" {
            continue;
        }
        deadline.check()?;
        let rule = match *properties {
            Object::Reference(at) => doc.load_object(at).ok(),
            direct => Some(direct),
        };
        if rule.is_some_and(|r| r.as_dict().is_some_and(|d| hides(doc, d))) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the layer or membership rule `dict` hides text with every layer on.
fn hides(doc: &PdfDocument, dict: &Dict) -> bool {
    check_ocg_excluded(dict, doc, &HashSet::new())
}

/// What one look found.
struct Found {
    doc: PdfDocument,
    pages: usize,
    changed: Changed,
    /// Objects whose place was taken by a copy or by a rule of ours.
    replaced: BTreeSet<(u32, u16)>,
    /// Something to mend stands in a page itself. The walk of the page tree
    /// mends that object; if it did not reach it, a second look finds it here
    /// again.
    unplaced: bool,
    long_form: bool,
}

impl Found {
    /// Whether the file holds `object` at `at` as it was written.
    fn holds(&self, (id, generation): (u32, u16), object: &Object) -> bool {
        let Ok(read) = self.doc.load_object(ObjectRef::new(id, generation)) else {
            return false;
        };
        match (&read, object) {
            (Object::Stream { dict: a, data: x }, Object::Stream { dict: b, data: y }) => {
                // `/Length` is written from the data.
                let rest = |d: &Dict| d.keys().filter(|k| *k != "Length").count();
                x == y
                    && rest(a) == rest(b)
                    && a.iter().all(|(k, v)| k == "Length" || b.get(k) == Some(v))
            }
            _ => read == *object,
        }
    }
}

/// Look through the file; `None` when there are no pages to look at.
fn look(
    input: &Arc<Vec<u8>>,
    caps: &ExtractCaps,
    deadline: &Deadline,
) -> Result<Option<Found>, Refusal> {
    let open = || PdfDocument::from_bytes(input.clone());
    let (Ok(doc), Ok(untouched)) = (open(), open()) else {
        return Ok(None);
    };
    let mut look = Look {
        doc: &doc,
        untouched,
        apart: false,
        deadline,
        changed: Changed::new(),
        replaced: BTreeSet::new(),
        seen: HashSet::new(),
        forms: Vec::new(),
        long_form: false,
    };
    let pages = doc.page_count();
    let pages = pages.ok().filter(|n| *n <= caps.max_pages as usize);
    let unplaced = pages.map(|n| look.pages(n)).transpose();
    let (changed, replaced, long_form) = (look.changed, look.replaced, look.long_form);
    // Some of the reader's warnings wait in the thread for the next reader.
    doc.take_structured_warnings();
    let (Some(pages), Some(unplaced)) = (pages, unplaced?) else {
        return Ok(None);
    };
    Ok(Some(Found {
        doc,
        pages,
        changed,
        replaced,
        unplaced,
        long_form,
    }))
}

/// What an object is looked at as. One object can be met as several.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum As {
    /// A page, or a node of the page tree, which pages inherit from.
    Page,
    Resources,
    XObjects,
    /// The rules and layers the content names.
    Properties,
    Form,
    Annotations,
    Annotation,
    /// An annotation's `/AP`.
    Appearances,
    Appearance,
}

struct Look<'a> {
    doc: &'a PdfDocument,
    /// A second reader that is given no object to load. Asked what is a form,
    /// it answers from the object's first bytes, as the reader that gives the
    /// text may; one that has the object already answers from that.
    untouched: PdfDocument,
    deadline: &'a Deadline,
    changed: Changed,
    replaced: BTreeSet<(u32, u16)>,
    seen: HashSet<(ObjectRef, As, bool)>,
    /// Forms met and not yet looked at.
    forms: Vec<(ObjectRef, As, bool)>,
    /// What is looked at now is shown by an annotation. The library reads
    /// that with no way to have a long stream parsed.
    apart: bool,
    long_form: bool,
}

impl Look<'_> {
    /// The object at the end of `at`'s references and where it stands, as it
    /// is to be written if it was changed already.
    fn load(&self, mut at: ObjectRef) -> Option<(ObjectRef, Object)> {
        for _ in 0..MAX_HOPS {
            let object = match self.changed.get(&(at.id, at.r#gen)) {
                Some(changed) => changed.clone(),
                None => self.doc.load_object(at).ok()?,
            };
            match object {
                Object::Reference(next) => at = next,
                other => return Some((at, other)),
            }
        }
        None
    }

    fn resolved(&self, value: &Object) -> Option<Object> {
        match value {
            Object::Reference(at) => self.load(*at).map(|(_, object)| object),
            direct => Some(direct.clone()),
        }
    }

    /// The page tree, then each page as the reader finds it, then every form
    /// they lead to. Whether something to mend stands in a page itself.
    fn pages(&mut self, pages: usize) -> Result<bool, Refusal> {
        let catalog = self.doc.catalog().ok();
        let root = catalog.as_ref().and_then(|c| c.as_dict()?.get("Pages"));
        let mut nodes: Vec<Object> = root.cloned().into_iter().collect();
        while let Some(mut node) = nodes.pop() {
            self.deadline.check()?;
            let Object::Reference(at) = node else {
                continue;
            };
            if !self.seen.contains(&(at, As::Page, false))
                && let Some((_, object)) = self.load(at)
                && let Some(kids) = object.as_dict().and_then(|d| d.get("Kids"))
                && let Some(Object::Array(kids)) = self.resolved(kids)
            {
                nodes.extend(kids);
            }
            self.mend(&mut node, As::Page)?;
            self.forms()?;
        }
        let mut unplaced = false;
        for index in 0..pages {
            self.deadline.check()?;
            if let Ok(mut page) = self.doc.get_page(index) {
                unplaced |= self.mend(&mut page, As::Page)?;
            }
            self.forms()?;
        }
        Ok(unplaced)
    }

    fn forms(&mut self) -> Result<(), Refusal> {
        while let Some(form) = self.forms.pop() {
            self.deadline.check()?;
            self.form(form)?;
        }
        Ok(())
    }

    /// Mend `value`, met as `what`. Whether `value` itself changed; an object
    /// it refers to goes to `changed` instead.
    fn mend(&mut self, value: &mut Object, what: As) -> Result<bool, Refusal> {
        // One list can hold as many entries as the file has room for.
        self.deadline.check()?;
        let Object::Reference(at) = value else {
            return self.mend_direct(value, what);
        };
        if self.seen.insert((*at, what, self.apart))
            && let Some((at, mut object)) = self.load(*at)
            && self.mend_direct(&mut object, what)?
        {
            self.changed.insert((at.id, at.r#gen), object);
        }
        Ok(false)
    }

    fn mend_direct(&mut self, value: &mut Object, what: As) -> Result<bool, Refusal> {
        if let (Object::Array(items), As::Annotations) = (&mut *value, what) {
            let mut changed = false;
            for item in items {
                changed |= self.mend(item, As::Annotation)?;
            }
            return Ok(changed);
        }
        // The reader takes a stream for the dictionary it begins with.
        let (Object::Dictionary(dict) | Object::Stream { dict, .. }) = value else {
            return Ok(false);
        };
        match what {
            As::Page => {
                let changed = self.entry(dict, "Resources", As::Resources)?;
                self.apart = true;
                let annotations = self.entry(dict, "Annots", As::Annotations);
                self.apart = false;
                Ok(changed | annotations?)
            }
            As::Resources => {
                let changed = self.entry(dict, "XObject", As::XObjects)?;
                Ok(changed | self.entry(dict, "Properties", As::Properties)?)
            }
            As::XObjects => {
                for entry in dict.values() {
                    self.meet(entry, As::Form);
                }
                Ok(false)
            }
            As::Properties => {
                let mut changed = false;
                for entry in dict.values_mut() {
                    changed |= self.rule(entry)?;
                }
                Ok(changed)
            }
            As::Annotation => self.entry(dict, "AP", As::Appearances),
            As::Appearances => {
                // One appearance, or one for each state.
                if let Some(normal) = dict.get("N") {
                    self.meet(normal, As::Appearance);
                    let states = self.resolved(normal);
                    if let Some(Object::Dictionary(states)) = states {
                        for state in states.values() {
                            self.meet(state, As::Appearance);
                        }
                    }
                }
                Ok(false)
            }
            // An array, above; and streams, looked at by `form`.
            As::Annotations | As::Form | As::Appearance => Ok(false),
        }
    }

    /// Put a rule that shows its text in the place of one that hides it. The
    /// object `value` refers to stays: it may serve as something else too.
    fn rule(&mut self, value: &mut Object) -> Result<bool, Refusal> {
        self.deadline.check()?;
        let Some(rule) = self.resolved(value) else {
            return Ok(false);
        };
        let Some(dict) = rule.as_dict().filter(|d| hides(self.doc, d)) else {
            return Ok(false);
        };
        if dict.contains_key("Subtype") {
            // A form in a list that is read as rules too.
            return Err(missing(MissingText::Damaged));
        }
        self.replaced(value);
        // It names no layer.
        *value = Object::Dictionary(Dict::from([("Type".into(), Object::Name("OCMD".into()))]));
        Ok(true)
    }

    /// What `value` refers to, over however many references, is not read again
    /// from where it stands.
    fn replaced(&mut self, value: &Object) {
        let mut next = value.as_reference();
        while let Some(at) = next
            && self.replaced.insert((at.id, at.r#gen))
        {
            next = self.doc.load_object(at).ok().and_then(|o| o.as_reference());
        }
    }

    fn entry(&mut self, dict: &mut Dict, key: &str, what: As) -> Result<bool, Refusal> {
        match dict.get_mut(key) {
            Some(value) => self.mend(value, what),
            None => Ok(false),
        }
    }

    /// Keep the form `value` refers to, to be looked at by `form`.
    fn meet(&mut self, value: &Object, what: As) {
        if let Object::Reference(at) = value
            && self.seen.insert((*at, what, self.apart))
        {
            self.forms.push((*at, what, self.apart));
        }
    }

    /// Give a form its own resources with an empty `/Font`, if it is skipped
    /// as holding no text for want of one, though its content shows some in a
    /// font set before the form is drawn, or by an `/ExtGState`. A copy: the
    /// pages may share the object.
    fn font_for(&mut self, form: &mut Dict, content: &[u8]) -> bool {
        let Some(value) = form.get("Resources") else {
            return false;
        };
        let Some(mut own) = self.resolved(value).and_then(|r| r.as_dict().cloned()) else {
            return false;
        };
        if own.contains_key("Font") || own.contains_key("XObject") || !shows_text(content) {
            return false;
        }
        self.replaced(value);
        own.insert("Font".into(), Object::Dictionary(Dict::new()));
        form.insert("Resources".into(), Object::Dictionary(own));
        true
    }

    fn form(&mut self, (at, what, apart): (ObjectRef, As, bool)) -> Result<(), Refusal> {
        self.apart = apart;
        let done = self.form_there(at, what);
        self.apart = false;
        done
    }

    fn form_there(&mut self, at: ObjectRef, what: As) -> Result<(), Refusal> {
        let seen_as_form = self.untouched.is_form_xobject(at);
        let Some((at, mut form)) = self.load(at) else {
            return Ok(());
        };
        // One that cannot be decoded is reported when it is read.
        let content = self.doc.decode_stream_with_encryption(&form, at);
        let content = content.unwrap_or_default();
        let Object::Stream { dict, .. } = &mut form else {
            return Ok(());
        };
        let mut changed = false;
        // What an annotation shows is read whatever it calls itself.
        if what == As::Form {
            let is_form = |o: &Object| o.as_name() == Some("Form");
            let subtype = dict.get("Subtype").cloned();
            let resolved = subtype.as_ref().and_then(|s| self.resolved(s));
            if !resolved.as_ref().is_some_and(is_form) {
                return Ok(());
            }
            if !(seen_as_form && subtype.as_ref().is_some_and(is_form)) {
                dict.insert("Subtype".into(), Object::Name("Form".into()));
                changed = true;
            }
            if let Some(rule) = dict.get_mut("OC") {
                changed |= self.rule(rule)?;
            }
        }
        changed |= self.font_for(dict, &content);
        changed |= self.entry(dict, "Resources", As::Resources)?;
        if changed {
            self.changed.insert((at.id, at.r#gen), form);
        }
        if hidden_in_content(self.doc, &content, self.deadline)? {
            return Err(missing(MissingText::Damaged));
        }
        if only_searched(&content) {
            if !self.apart {
                self.long_form = true;
            } else if has_stray_end(&content) {
                return Err(missing(MissingText::LargeAnnotation));
            }
        }
        Ok(())
    }
}

/// Whether the reader may lose text of `content` because it only searches it.
/// Every operator that begins or shows text has one of these bytes, and so has
/// `Do`: the search may pass over the font set for the form it draws.
pub(crate) fn only_searched(content: &[u8]) -> bool {
    content.len() > LONG_STREAM && b"TD'\"".iter().any(|b| content.contains(b))
}

/// Whether `content` shows any text. An empty form field shows an empty
/// string or a space; two spaces may be one two-byte code.
fn shows_text(content: &[u8]) -> bool {
    let some = |text: &[u8]| !matches!(text, b"" | b" ");
    PdfDocument::may_contain_text_public(content)
        && parse_content_stream(content).is_ok_and(|operators| {
            operators.iter().any(|op| match op {
                Operator::Tj { text }
                | Operator::Quote { text }
                | Operator::DoubleQuote { text, .. } => some(text),
                Operator::TJ { array } => array
                    .iter()
                    .any(|e| matches!(e, TextElement::String(text) if some(text))),
                _ => false,
            })
        })
}

/// Whether `content` holds an `ET` that is not the operator, where the
/// reader's search may find it. It takes in a few the search passes over, as
/// in `(10 am ET)`: told apart, a real one the search does not see could make
/// up for a stray one it does.
fn has_stray_end(content: &[u8]) -> bool {
    let apart =
        |b: Option<&u8>| b.is_none_or(|b| b.is_ascii_whitespace() || b"\0()<>[]{}/%".contains(b));
    let found = content
        .windows(2)
        .enumerate()
        .filter(|(i, w)| {
            *w == b"ET"
                && apart(i.checked_sub(1).and_then(|before| content.get(before)))
                && apart(content.get(i + 2))
        })
        .count();
    let ends = parse_content_stream(content).map_or(0, |operators| {
        let ends = |op: &&Operator| matches!(op, Operator::EndText);
        operators.iter().filter(ends).count()
    });
    found > ends
}

/// `input` with the changed objects added as an incremental update (ISO
/// 32000-1 §7.5.6). `None` when it cannot be written: the file does not say
/// where its own table is, or it is encrypted and the objects hold what would
/// have to be encrypted.
fn updated(
    input: &[u8],
    doc: &PdfDocument,
    changed: &Changed,
    deadline: &Deadline,
) -> Result<Option<Vec<u8>>, Refusal> {
    if doc.is_encrypted() && changed.values().any(encrypted_when_written) {
        return Ok(None);
    }
    let (Some(old), Some(previous)) = (doc.trailer().as_dict(), last_table(input)) else {
        return Ok(None);
    };

    let mut out = input.to_vec();
    out.push(b'\n');
    let mut table = String::from("xref\n");
    let mut size = old.get("Size").and_then(Object::as_integer).unwrap_or(0);
    for ((id, generation), object) in changed {
        deadline.check()?;
        table += &format!("{id} 1\n{:010} {generation:05} n \n", out.len());
        size = size.max(i64::from(*id) + 1);
        out.extend(format!("{id} {generation} obj\n").bytes());
        write(&mut out, object);
        out.extend(b"\nendobj\n");
    }
    let mut trailer = Dict::from([
        ("Size".into(), Object::Integer(size)),
        ("Prev".into(), Object::Integer(previous)),
    ]);
    for key in ["Root", "Info", "ID", "Encrypt"] {
        if let Some(value) = old.get(key) {
            trailer.insert(key.into(), value.clone());
        }
    }
    let at = out.len();
    out.extend(table.bytes());
    out.extend(b"trailer\n");
    write(&mut out, &Object::Dictionary(trailer));
    out.extend(format!("\nstartxref\n{at}\n%%EOF\n").bytes());
    Ok(Some(out))
}

/// Where the file says its last table of objects is.
fn last_table(input: &[u8]) -> Option<i64> {
    let mark = b"startxref";
    let last = input.windows(mark.len()).rposition(|w| w == mark)?;
    let digits: Vec<u8> = input[last + mark.len()..]
        .iter()
        .copied()
        .skip_while(u8::is_ascii_whitespace)
        .take_while(u8::is_ascii_digit)
        .collect();
    std::str::from_utf8(&digits).ok()?.parse().ok()
}

/// Whether an encrypted file holds any part of `object` encrypted.
fn encrypted_when_written(object: &Object) -> bool {
    match object {
        Object::String(_) | Object::Stream { .. } => true,
        Object::Array(items) => items.iter().any(encrypted_when_written),
        Object::Dictionary(dict) => dict.values().any(encrypted_when_written),
        _ => false,
    }
}

/// `object` in PDF syntax. The library's own writer rounds numbers and sorts
/// `/Subtype` after entries that may hold another.
fn write(out: &mut Vec<u8>, object: &Object) {
    match object {
        Object::Null => out.extend(b"null"),
        Object::Boolean(b) => out.extend(b.to_string().bytes()),
        Object::Integer(i) => out.extend(i.to_string().bytes()),
        Object::Real(r) => {
            // Never an exponent, and as many digits as the value needs.
            let digits = r.to_string();
            out.extend(digits.bytes());
            if !digits.contains('.') {
                out.extend(b".0");
            }
        }
        Object::String(s) => {
            out.push(b'<');
            for byte in s {
                out.extend(format!("{byte:02X}").bytes());
            }
            out.push(b'>');
        }
        Object::Name(name) => out.extend(name_token(name).bytes()),
        Object::Array(items) => {
            out.push(b'[');
            for item in items {
                write(out, item);
                out.push(b' ');
            }
            out.push(b']');
        }
        Object::Dictionary(dict) => write_dict(out, dict),
        Object::Stream { dict, data } => {
            let mut dict = dict.clone();
            dict.insert("Length".into(), Object::Integer(data.len() as i64));
            write_dict(out, &dict);
            out.extend(b"\nstream\n");
            out.extend_from_slice(data);
            out.extend(b"\nendstream");
        }
        Object::Reference(at) => out.extend(format!("{} {} R", at.id, at.r#gen).bytes()),
    }
}

/// `/Subtype` goes first: the reader looks for it in the bytes, and must not
/// meet another before it.
fn write_dict(out: &mut Vec<u8>, dict: &Dict) {
    let mut entries: Vec<_> = dict.iter().collect();
    entries.sort_by_key(|(key, _)| (key.as_str() != "Subtype", key.as_str()));
    out.extend(b"<<");
    for (key, value) in entries {
        out.extend(name_token(key).bytes());
        out.push(b' ');
        write(out, value);
    }
    out.extend(b">>");
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdf_oxide::editor::{DocumentEditor, EncryptionConfig, SaveOptions};
    use std::time::Duration;

    const RULE: &str = "<< /Type /OCMD /OCGs [7 0 R] /P /AllOff >>";
    const PLAIN: &str = "/Subtype /Form";

    /// A page that draws a form (6) whose dictionary holds `form`, under the
    /// rule 8.
    fn pdf(form: &str, rule: &str) -> Vec<u8> {
        let stream = |dict: &str, data: &str| {
            format!(
                "<< {dict} /Length {} >>\nstream\n{data}\nendstream",
                data.len()
            )
        };
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> /XObject << /Fx 6 0 R >> /Properties << /M 8 0 R >> >> /Contents 5 0 R >>".into(),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
            stream("", "/OC /M BDC /Fx Do EMC"),
            stream(
                &format!("/Type /XObject {form} /BBox [0 0 612 792] /Resources << /Font << /Fa 4 0 R >> >>"),
                "BT /Fa 12 Tf 72 600 Td (kept) Tj ET",
            ),
            "<< /Type /OCG /Name (Layer) >>".into(),
            rule.into(),
        ];
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for (i, object) in objects.iter().enumerate() {
            table += &format!("{:010} 00000 n \n", out.len());
            out.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).bytes());
        }
        let at = out.len();
        out.extend(table.bytes());
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n",
                objects.len() + 1
            )
            .bytes(),
        );
        out
    }

    fn encrypted(pdf: Vec<u8>) -> Vec<u8> {
        let options = SaveOptions::with_encryption(EncryptionConfig::default());
        let mut editor = DocumentEditor::from_bytes(pdf).unwrap();
        editor.save_to_bytes_with_options(options).unwrap()
    }

    fn read(pdf: &[u8]) -> Result<Readable, Refusal> {
        let caps = ExtractCaps::default();
        readable(pdf, &caps, &Deadline::after(Duration::from_secs(30)))
    }

    /// The words `pdf` is refused with.
    fn why(pdf: &[u8]) -> String {
        read(pdf).map(|_| ()).unwrap_err().to_string()
    }

    fn text(input: Arc<Vec<u8>>) -> String {
        let doc = PdfDocument::from_bytes(input).unwrap();
        doc.extract_text(0).unwrap()
    }

    #[test]
    fn a_file_with_nothing_to_mend_comes_back_as_it_is() {
        let pdf = pdf(PLAIN, "<< /Type /OCMD /OCGs [7 0 R] >>");
        assert_eq!(*read(&pdf).unwrap().input, pdf);
    }

    /// Whatever else the form holds is written back as it was read.
    #[test]
    fn a_mended_form_keeps_its_other_entries() {
        let odd = "/Subtype /F#6frm /Matrix [1.0 0 0 1 0.123456789012 -.000001] /Odd#20name /V#E9 /Note (a\\(b\\)\\000\\377 /Subtype /Image) /Nothing null /Yes true /Group << /S [/A << /B 3.0 >>] >>";
        let pdf = pdf(odd, RULE);
        let mended = read(&pdf).unwrap().input;
        assert!(mended.len() > pdf.len() && mended.starts_with(&pdf));
        assert!(text(mended).contains("kept"));
    }

    /// An encrypted file is mended where nothing written would have to be
    /// encrypted, and refused where it would.
    #[test]
    fn an_encrypted_file_is_mended_or_refused() {
        let ruled = encrypted(pdf(PLAIN, RULE));
        let doc = PdfDocument::from_bytes(ruled.clone()).unwrap();
        assert!(doc.is_encrypted());
        drop(doc);
        assert!(!text(Arc::new(ruled.clone())).contains("kept"));
        assert!(text(read(&ruled).unwrap().input).contains("kept"));

        // The escape is put back after the save, which writes plain names.
        let mut odd = encrypted(pdf(PLAIN, "<< /Type /OCMD >>"));
        let plain = b"/Subtype /Form/Type /XObject";
        let at = odd.windows(plain.len()).position(|w| w == plain).unwrap();
        odd[at..at + plain.len()].copy_from_slice(b"/Subtype/F#6frm/Type/XObject");
        assert_eq!(
            why(&odd),
            "the file was refused: the PDF is encrypted, which keeps this app from reading all of it, so part of its text may be missing; nothing was kept"
        );
    }

    /// The reader finds the objects of such a file by searching for them.
    #[test]
    fn a_file_with_no_table_to_add_to_is_refused() {
        let pdf = pdf(PLAIN, RULE);
        let end = pdf.windows(9).rposition(|w| w == b"startxref").unwrap();
        // The reader reports this damage itself.
        assert_eq!(why(&pdf[..end]), Refusal::DocumentNotReadWhole.to_string());
    }
}
