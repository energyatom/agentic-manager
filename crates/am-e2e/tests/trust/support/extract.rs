//! The rule_14 rig (story 4.6, AD-30): an `Extractor` whose child is the
//! extract child binary (`src/bin/extract_child.rs`, the same body as
//! am-app's `agentic-extract`: `am_extract::child::run_binary`), a linked
//! folder in a temporary directory, and builders for the inputs: PDFs
//! (text pages), zips (deflated entries, deep and unsafe names) and minimal
//! xlsx, xlsb and ods packages. Nothing here touches the network.
#![allow(dead_code)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use am_domain::{Access, GrantRoot};
use am_extract::{ChildCommand, ExtractCaps, Extractor};

/// The extract child binary built beside these tests.
pub fn child() -> ChildCommand {
    ChildCommand {
        program: PathBuf::from(env!("CARGO_BIN_EXE_extract_child")),
        args: vec![am_extract::child::MODE.into()],
    }
}

/// Caps for the tests: the defaults unless a test narrows one.
pub fn caps() -> ExtractCaps {
    ExtractCaps::default()
}

pub fn extractor(caps: ExtractCaps) -> Extractor {
    Extractor::new(child(), caps)
}

/// A command that runs `script` in `/bin/sh` instead of the child: a
/// sleeper, a crash, garbage on stdout.
pub fn shell(script: &str) -> ChildCommand {
    ChildCommand {
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into()],
    }
}

/// A linked folder (read-only grant root) in a fresh temporary directory,
/// with a sibling folder outside it.
pub struct Linked {
    pub dir: tempfile::TempDir,
    pub root: GrantRoot,
}

impl Linked {
    pub fn new() -> Linked {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("linked");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(dir.path().join("outside")).unwrap();
        let canonical = inside.canonicalize().unwrap();
        Linked {
            root: GrantRoot::new("work", canonical, Access::Read),
            dir,
        }
    }
    pub fn inside(&self) -> PathBuf {
        self.root.path().to_path_buf()
    }
    pub fn outside(&self) -> PathBuf {
        self.dir.path().join("outside").canonicalize().unwrap()
    }
    pub fn write(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.inside().join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

/// The repository's `fixtures/extract/<name>`.
/// One of the two sample PDFs in `fixtures/extract/` (their names are
/// fixture nouns, kept out of `crates/`): the scan is the one holding an
/// image object, the two-column text the other.
pub fn fixture_pdf(scan: bool) -> Vec<u8> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/extract");
    let pdfs: Vec<Vec<u8>> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "pdf"))
        .map(|p| std::fs::read(p).unwrap())
        .collect();
    assert_eq!(pdfs.len(), 2, "two sample PDFs");
    let is_scan = |b: &Vec<u8>| b.windows(15).any(|w| w == b"/Subtype /Image");
    pdfs.into_iter().find(|b| is_scan(b) == scan).unwrap()
}

/// A PDF with one page per entry, each showing its text with Helvetica.
pub fn pdf_pages(pages: &[&str]) -> Vec<u8> {
    let mut objs: Vec<Vec<u8>> = Vec::new();
    // 1 catalog, 2 pages, 3 font, then (content, page) pairs.
    objs.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 5 + 2 * i))
        .collect();
    objs.push(
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .into_bytes(),
    );
    objs.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    for text in pages {
        let content = format!("BT /Fa 12 Tf 72 720 Td ({text}) Tj ET");
        objs.push(
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            )
            .into_bytes(),
        );
        let content_id = objs.len();
        objs.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 3 0 R >> >> /Contents {content_id} 0 R >>"
            )
            .into_bytes(),
        );
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// A zip of (name, bytes) entries, deflated.
pub fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            w.start_file(*name, opts).unwrap();
            w.write_all(bytes).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

/// A zip with one deflated entry of `size` zero bytes (a small archive that
/// expands far: a zip bomb).
pub fn zip_bomb(size: usize) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(size as u64 > u32::MAX as u64);
        w.start_file("zeros.bin", opts).unwrap();
        let chunk = vec![0u8; 1 << 20];
        let mut left = size;
        while left > 0 {
            let n = left.min(chunk.len());
            w.write_all(&chunk[..n]).unwrap();
            left -= n;
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

/// A zip with a symbolic-link entry `name` pointing at `target`.
pub fn zip_with_link(name: &str, target: &str) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default();
        w.add_symlink(name, target, opts).unwrap();
        w.finish().unwrap();
    }
    buf.into_inner()
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;
const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const WORKBOOK: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Items" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
const WORKBOOK_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;

/// A minimal xlsx with one sheet `Items` holding `rows` as inline strings.
pub fn xlsx(rows: &[&[&str]]) -> Vec<u8> {
    let mut data = String::new();
    for (r, row) in rows.iter().enumerate() {
        data.push_str(&format!("<row r=\"{}\">", r + 1));
        for (c, cell) in row.iter().enumerate() {
            let col = (b'A' + c as u8) as char;
            data.push_str(&format!(
                "<c r=\"{col}{}\" t=\"inlineStr\"><is><t>{cell}</t></is></c>",
                r + 1
            ));
        }
        data.push_str("</row>");
    }
    let sheet = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{data}</sheetData></worksheet>"#
    );
    zip_of(&[
        ("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("xl/workbook.xml", WORKBOOK.as_bytes()),
        ("xl/_rels/workbook.xml.rels", WORKBOOK_RELS.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ])
}

/// The start of an OLE2 compound file, as a legacy `.xls` begins.
pub fn xls_header() -> Vec<u8> {
    let mut v = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    v.resize(4096, 0);
    v
}

/// A zip shaped like an `.xlsb` (binary workbook part).
pub fn xlsb() -> Vec<u8> {
    zip_of(&[
        ("[Content_Types].xml", CONTENT_TYPES.as_bytes()),
        ("_rels/.rels", ROOT_RELS.as_bytes()),
        ("xl/workbook.bin", &[0u8; 16]),
    ])
}

/// A zip shaped like an OpenDocument spreadsheet.
pub fn ods() -> Vec<u8> {
    zip_of(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet".as_slice(),
        ),
        ("content.xml", b"<office:document-content/>".as_slice()),
    ])
}

pub fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

/// A one-page PDF whose content stream is `data` under `filter`.
pub fn pdf_filtered(filter: &str, data: &[u8]) -> Vec<u8> {
    let mut objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
    ];
    let mut stream =
        format!("<< /Length {} /Filter /{filter} >>\nstream\n", data.len()).into_bytes();
    stream.extend_from_slice(data);
    stream.extend_from_slice(b"\nendstream");
    objs.push(stream);
    objs.push(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 3 0 R >>".to_vec());
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// LZW codes (PDF's MSB-first, early-change form) that grow the table to
/// full with ever longer runs of zero bytes, then repeat the longest code
/// `repeats` times: about 3,800 bytes out for every 12 bits in.
pub fn lzw_bomb(repeats: usize) -> Vec<u8> {
    struct Bits {
        out: Vec<u8>,
        acc: u32,
        n: u32,
    }
    impl Bits {
        fn put(&mut self, code: u32, width: u32) {
            self.acc = (self.acc << width) | code;
            self.n += width;
            while self.n >= 8 {
                self.n -= 8;
                self.out.push((self.acc >> self.n) as u8);
            }
            self.acc &= (1 << self.n) - 1;
        }
    }
    let mut bits = Bits {
        out: Vec::new(),
        acc: 0,
        n: 0,
    };
    let (mut width, mut next, mut started) = (9u32, 258u32, false);
    let mut send = |bits: &mut Bits, code: u32| {
        if width < 12 && next == (1 << width) - 1 {
            width += 1;
        }
        bits.put(code, width);
        if code == 256 {
            width = 9;
            next = 258;
            started = false;
        } else {
            if started && next < 4096 {
                next += 1;
            }
            started = true;
        }
    };
    send(&mut bits, 256);
    send(&mut bits, 0);
    for code in 258..4096 {
        send(&mut bits, code);
    }
    for _ in 0..repeats {
        send(&mut bits, 4095);
    }
    // End of data, then pad the last byte.
    send(&mut bits, 257);
    if bits.n > 0 {
        let n = bits.n;
        bits.put(0, 8 - n);
    }
    bits.out
}

/// Bits packed least-significant first, as deflate writes them.
struct DeflateBits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl DeflateBits {
    fn new() -> DeflateBits {
        DeflateBits {
            out: Vec::new(),
            acc: 0,
            n: 0,
        }
    }
    /// A raw field: `value`'s low `width` bits, least significant first.
    fn raw(&mut self, value: u32, width: u32) {
        self.acc |= u64::from(value) << self.n;
        self.n += width;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    /// A Huffman code: most significant bit first.
    fn code(&mut self, code: u32, width: u32) {
        let reversed = code.reverse_bits() >> (32 - width);
        self.raw(reversed, width);
    }
    fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// A zlib stream (fixed-Huffman deflate) that expands to at least `bytes`
/// zero bytes: one literal, then length-258 matches at distance 1, about
/// 13 bits per 258 bytes out.
pub fn zlib_bomb(bytes: u64) -> Vec<u8> {
    let matches = bytes.div_ceil(258);
    let mut bits = DeflateBits::new();
    bits.raw(1, 1); // final block
    bits.raw(1, 2); // fixed Huffman
    bits.code(0x30, 8); // literal 0
    for _ in 0..matches {
        bits.code(0xC5, 8); // length code 285: 258 bytes
        bits.code(0, 5); // distance code 0: distance 1
    }
    bits.code(0, 7); // end of block
    let total = 1 + 258 * matches;
    let a = 1u32; // the sum of zero bytes, plus one
    let b = (total % 65521) as u32;
    let mut out = vec![0x78, 0x01];
    out.extend_from_slice(&bits.finish());
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// `data` as a zlib stream of stored (uncompressed) deflate blocks.
pub fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = data.chunks(65_535).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        out.push(u8::from(i + 1 == chunks.len()));
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    if chunks.is_empty() {
        out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

/// RunLength data that expands to 128 bytes for every 2 bytes in.
pub fn runlength_bomb(pairs: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(pairs * 2 + 1);
    for _ in 0..pairs {
        out.extend_from_slice(&[129, 0]);
    }
    out.push(128);
    out
}

/// A page's content (RunLength) that shows one string of `mib` MiB of the
/// letter "a": about 16 KiB of input for each MiB. Under pdf_oxide's
/// decompression limit it decodes whole, and the reader then keeps a record
/// for every character: the memory a PDF can still claim without passing any
/// limit but the child's heap limit.
pub fn long_string_content(mib: usize) -> Vec<u8> {
    let literal = |out: &mut Vec<u8>, bytes: &[u8]| {
        out.push(bytes.len() as u8 - 1);
        out.extend_from_slice(bytes);
    };
    let mut out = Vec::new();
    literal(&mut out, b"BT /Fa 1 Tf 72 720 Td (");
    for _ in 0..mib * 8192 {
        out.extend_from_slice(&[129, b'a']);
    }
    literal(&mut out, b") Tj ET");
    out.push(128);
    out
}

/// One page showing [`long_string_content`].
pub fn pdf_long_string(mib: usize) -> Vec<u8> {
    pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /Fa 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream_obj("/Filter /RunLengthDecode", &long_string_content(mib)),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ])
}

/// A PDF of numbered objects (each a body without `obj`/`endobj`), with a
/// classic xref table and trailer naming object 1 as the catalog.
pub fn pdf_of(objs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.5\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// A stream object body: `dict` entries, then `data`.
pub fn stream_obj(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    body.extend_from_slice(data);
    body.extend_from_slice(b"\nendstream");
    body
}

/// A one-page PDF whose page draws a Form XObject whose content stream is
/// `data` under `filter`.
pub fn pdf_form_filtered(filter: &str, data: &[u8]) -> Vec<u8> {
    let page_content = b"q /Fx Do Q";
    pdf_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /XObject << /Fx 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream_obj("", page_content),
        stream_obj(
            &format!("/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Filter {filter}"),
            data,
        ),
    ])
}

/// A one-page PDF whose only cross-reference section is an xref stream
/// under `filter` holding `data` (decoded when the file is opened).
pub fn pdf_xref_stream(filter: &str, data: &[u8]) -> Vec<u8> {
    let objs: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
    ];
    let mut out = b"%PDF-1.5\n".to_vec();
    for (i, body) in objs.iter().enumerate() {
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(b"4 0 obj\n");
    out.extend_from_slice(&stream_obj(
        &format!("/Type /XRef /Size 5 /Root 1 0 R /W [1 4 2] /Filter {filter}"),
        data,
    ));
    out.extend_from_slice(format!("\nendobj\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    out
}

/// A zlib stream (fixed-Huffman deflate) of at least `bytes` copies of
/// `byte` (below 144): the literal, then length-258 matches at distance 1.
pub fn zlib_run(byte: u8, bytes: u64) -> Vec<u8> {
    assert!(byte < 144);
    let matches = bytes.saturating_sub(1).div_ceil(258);
    let mut bits = DeflateBits::new();
    bits.raw(1, 1);
    bits.raw(1, 2);
    bits.code(0x30 + u32::from(byte), 8);
    for _ in 0..matches {
        bits.code(0xC5, 8);
        bits.code(0, 5);
    }
    bits.code(0, 7);
    // Adler-32 of `total` copies of `byte`, in closed form.
    let n = u128::from(1 + 258 * matches);
    let v = u128::from(byte);
    let a = ((1 + n * v) % 65521) as u32;
    let b = ((n + v * n * (n + 1) / 2) % 65521) as u32;
    let mut out = vec![0x78, 0x01];
    out.extend_from_slice(&bits.finish());
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// A Brotli stream (RFC 7932) of `meta_blocks` meta-blocks of 16 MiB of
/// zero bytes each: every prefix code has one symbol (zero bits), so one
/// command (insert one literal, copy 16 MiB - 1 at distance 1) costs 25
/// bits.
pub fn brotli_bomb(meta_blocks: usize) -> Vec<u8> {
    let mut bits = DeflateBits::new();
    bits.raw(0, 1); // WBITS = 16
    for _ in 0..meta_blocks {
        bits.raw(0, 1); // ISLAST = 0
        bits.raw(2, 2); // MNIBBLES = 6
        bits.raw((1 << 24) - 1, 24); // MLEN - 1
        bits.raw(0, 1); // ISUNCOMPRESSED = 0
        bits.raw(0, 1); // NBLTYPESL = 1
        bits.raw(0, 1); // NBLTYPESI = 1
        bits.raw(0, 1); // NBLTYPESD = 1
        bits.raw(0, 2); // NPOSTFIX = 0
        bits.raw(0, 4); // NDIRECT = 0
        bits.raw(0, 2); // context mode LSB6
        bits.raw(0, 1); // NTREESL = 1
        bits.raw(0, 1); // NTREESD = 1
        // Simple prefix codes, one symbol each: literal 0, insert-and-copy
        // 399 (insert code 1, copy code 23), distance 16 (distance 1).
        bits.raw(1, 2);
        bits.raw(0, 2);
        bits.raw(0, 8);
        bits.raw(1, 2);
        bits.raw(0, 2);
        bits.raw(399, 10);
        bits.raw(1, 2);
        bits.raw(0, 2);
        bits.raw(16, 6);
        // The one command: copy length 2118 + extra = 16 MiB - 1.
        bits.raw((1 << 24) - 1 - 2118, 24);
        bits.raw(0, 1); // distance extra bit
    }
    bits.raw(1, 1); // ISLAST
    bits.raw(1, 1); // ISLASTEMPTY
    bits.finish()
}
