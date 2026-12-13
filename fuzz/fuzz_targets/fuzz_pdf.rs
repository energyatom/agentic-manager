//! Fuzz target: `am_extract::parse` as `ExtractKind::PdfText` under the
//! default caps with a 2 s time limit (story 4.6). A panic is a finding,
//! and so is a parse that runs out of time (AFL would not see it as a hang
//! otherwise); any other refusal is the expected answer to most inputs.
#![forbid(unsafe_code)]

fn main() {
    afl::fuzz(true, |data: &[u8]| {
        let caps = am_extract::ExtractCaps {
            time_limit: std::time::Duration::from_secs(2),
            ..am_extract::ExtractCaps::default()
        };
        let got = am_extract::parse(am_extract::ExtractKind::PdfText, &caps, data);
        if let Err(am_extract::Refusal::TimedOut { .. }) = got {
            panic!("the parse ran past its time limit");
        }
    });
}
