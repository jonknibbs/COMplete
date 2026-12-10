//! Enhancement sections after the machine fields.

use super::*;

fn section(tag: &str, data: &[u8]) -> Vec<u8> {
    let mut out = vec![tag.len() as u8];
    out.extend_from_slice(tag.as_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    out
}

#[test]
fn states_without_enhancements_end_with_an_empty_section_list() {
    let state = fixture().save_state();
    assert_eq!(state[state.len() - TRAILER_LEN - 1], 0);
    let snap = parse(&state).unwrap();
    assert!(snap.sections.is_empty());
}

#[test]
fn unknown_enhancement_sections_are_read_and_ignored() {
    let mut source = fixture();
    source.run_frame();
    let state = source.save_state();
    let tail = [
        vec![2],
        section("some/game", &[1, 2, 3]),
        section("other", &[]),
    ]
    .concat();
    let tagged = with_tail(&state, VERSION, &tail);
    let snap = parse(&tagged).unwrap();
    assert_eq!(snap.sections.len(), 2);
    assert_eq!(snap.sections[0].tag, "some/game");
    assert_eq!(snap.sections[0].data, [1, 2, 3]);
    assert_eq!(snap.sections[0].state_version, VERSION);
    let mut restored = fixture();
    restored.load_state(&tagged).unwrap();
    assert!(
        restored.save_state() == state,
        "unknown sections are dropped"
    );
}

#[test]
fn version_7_to_11_tails_become_a_legacy_section() {
    let state = fixture().save_state();
    for version in 7..=11 {
        let legacy = with_tail(&state, version, &[9, 8, 7]);
        let snap = parse(&legacy).unwrap();
        assert_eq!(
            snap.sections,
            [StateSection {
                tag: LEGACY_TAG.to_owned(),
                state_version: version,
                data: vec![9, 8, 7],
            }]
        );
    }
    // Version 6 has no tail at all.
    let version_6 = with_tail(&state, 6, &[]);
    assert!(parse(&version_6).unwrap().sections.is_empty());
    assert!(parse(&with_tail(&state, 6, &[0])).is_err());
}

#[test]
fn malformed_sections_are_rejected_without_mutation() {
    let mut system = fixture();
    system.run_frame();
    let before = system.save_state();
    for tail in [
        vec![1],                                                  // missing section
        [vec![1], section("", &[])].concat(),                     // empty tag
        [vec![1], section(LEGACY_TAG, &[])].concat(),             // reserved tag
        [vec![2], section("a", &[]), section("a", &[])].concat(), // duplicate
        [vec![1], vec![1, b'a', 9, 0, 0, 0, 1]].concat(),         // short data
        [vec![1], vec![1, 0xFF, 0, 0, 0, 0]].concat(),            // bad UTF-8
        [vec![0], vec![0]].concat(),                              // trailing byte
    ] {
        let bad = with_tail(&before, VERSION, &tail);
        assert!(
            matches!(system.load_state(&bad), Err(StateError::Invalid(_))),
            "{tail:?}"
        );
        assert!(system.save_state() == before);
    }
}
