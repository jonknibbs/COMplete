//! Every shipped colour pack parses, and writing it back out and parsing that
//! gives the same pack. Several packs are loaded by no scenario, so this is
//! their only check.

use gc_host::colour_pack::ColourPack;
use std::path::Path;

#[test]
fn shipped_colour_packs_parse_and_round_trip() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../colour-packs"));
    let mut packs: Vec<_> = std::fs::read_dir(dir)
        .expect("colour-packs folder")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "gcpack"))
        .collect();
    packs.sort();
    assert!(!packs.is_empty(), "no .gcpack files in {}", dir.display());
    for path in packs {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let pack = ColourPack::parse(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let again = ColourPack::parse(&pack.to_text())
            .unwrap_or_else(|e| panic!("{name}: written pack does not parse: {e}"));
        assert!(again == pack, "{name}: pack changes when written and parsed again");
    }
}
