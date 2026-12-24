//! Story 4.51: a known project on a volume that is not mounted, for the
//! Account commands' tests. A project whose folder is simply gone is only
//! counted; this one is still named.

use std::path::Path;
use std::sync::Arc;

use am_app::runtime::Places;
use am_testkit::FakeProjectIdentity;

const VOLUME: &str = "fake-volume-not-mounted";

/// This Mac's identity tools, with [`VOLUME`] not mounted.
pub fn identity() -> Arc<FakeProjectIdentity> {
    let identity = FakeProjectIdentity::new("Test Mac");
    identity.unmount(VOLUME);
    Arc::new(identity)
}

/// Records the known project at `root` as one on [`VOLUME`]; the caller
/// takes its folder away.
pub fn recorded_there(places: &Places, root: &Path) {
    let record = am_app::runtime::records(&places.base)
        .into_iter()
        .find(|r| r.root.path == root)
        .expect("a known project");
    let file = places.base.project(&record.project_id).root_record();
    let text = std::fs::read_to_string(&file).unwrap();
    let there = text.replace(&record.root.volume, VOLUME);
    assert_ne!(there, text);
    std::fs::write(&file, there).unwrap();
}
