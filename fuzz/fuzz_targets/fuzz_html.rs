//! Fuzz target: `am_extract::parse` as `ExtractKind::Html` under the
//! default caps with a 2 s time limit (story 12.1). A panic is a finding,
//! and so is a parse that runs out of time (AFL would not see it as a hang
//! otherwise); any other refusal is the expected answer to most inputs.
//! The seeds hold no `<caption>`: htmd's doubling work on tables nested in
//! captions is known and not fixed in a release yet (DR-514), and
//! `rule_14_web_pages.rs` tests that the helper stops it.
#![forbid(unsafe_code)]

fn main() {
    afl::fuzz(true, |data: &[u8]| {
        let caps = am_extract::ExtractCaps {
            time_limit: std::time::Duration::from_secs(2),
            ..am_extract::ExtractCaps::default()
        };
        let got = am_extract::parse(am_extract::ExtractKind::Html, &caps, data);
        if let Err(am_extract::Refusal::TimedOut { .. }) = got {
            panic!("the parse ran past its time limit");
        }
    });
}
