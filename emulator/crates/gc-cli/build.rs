//! Embeds `GC_FIXTURE_SOURCES`, a hash of the source a fixture's end state
//! depends on. It is the code part of the fixture cache key (`src/fixture.rs`),
//! so changing the emulation rebuilds the cached states, and changing another
//! gc-cli command, the desktop or a test does not.

use std::path::Path;

#[path = "src/source_hash.rs"]
mod source_hash;

fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=build.rs");
    for source in source_hash::SOURCES {
        println!("cargo:rerun-if-changed={source}");
    }
    let hash = source_hash::source_hash(Path::new(env!("CARGO_MANIFEST_DIR")))?;
    println!("cargo:rustc-env=GC_FIXTURE_SOURCES={hash}");
    Ok(())
}
