use super::*;

fn table(text: &str) -> Table {
    text.parse::<DocumentMut>().unwrap().as_table().clone()
}

fn error(result: AnyResult<impl Sized>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn ram_entries_are_hex_address_and_byte() {
    assert_eq!(parse_ram("E1=05").unwrap(), (0xE1, 5));
    assert_eq!(parse_ram(" 3F2A = ff ").unwrap(), (0x3F2A, 0xFF));
    assert!(parse_ram("E1").is_err());
    assert!(parse_ram("10000=00").is_err());
    assert!(parse_ram("E1=100").is_err());
}

#[test]
fn hashes_are_hex_strings() {
    let t = table("good = \"61168A80\"\nbad = \"xyz\"\nnumber = 5");
    assert_eq!(hex_hash(&t, "good").unwrap(), Some(0x6116_8A80));
    assert_eq!(hex_hash(&t, "missing").unwrap(), None);
    assert!(hex_hash(&t, "bad").is_err());
    assert!(hex_hash(&t, "number").is_err());
}

#[test]
fn checks_need_a_frame_and_known_keys() {
    let c = parse_check(&table(
        "frame = 300\nhash = \"0000ABCD\"\nram = [\"E1=05\"]\nnot_blank = true\nlink_sent = \"\"",
    ))
    .unwrap();
    assert_eq!(c.frame, 300);
    assert_eq!(c.hash, Some(0xABCD));
    assert_eq!(c.ram, vec![(0xE1, 5)]);
    assert!(c.not_blank);
    assert_eq!(c.link_sent, Some(Vec::new()));
    assert!(error(parse_check(&table("frame = 0"))).contains("frame"));
    assert!(error(parse_check(&table("hash = \"00\""))).contains("frame"));
    assert!(error(parse_check(&table("frame = 1\nhsah = \"00\""))).contains("`hsah`"));
}

#[test]
fn unknown_keys_are_named() {
    let t = table("frames = 1\nprses = []");
    let e = error(reject_unknown(&t, &["frames", "press"], "scenario"));
    assert!(e.contains("unknown scenario key `prses`"), "{e}");
    assert!(reject_unknown(&table("frames = 1"), &["frames"], "scenario").is_ok());
}

#[test]
fn jobs_start_longest_first_and_new_ones_before_all() {
    let names: Vec<String> = ["a", "b", "c", "d", "e"].map(String::from).to_vec();
    let times: HashMap<String, f32> = [("a", 1.0), ("b", 30.0), ("d", 5.0), ("e", 5.0)]
        .map(|(n, s)| (n.to_owned(), s))
        .into();
    // c has no record; d and e tie and keep name order.
    assert_eq!(longest_first(&names, &times), vec![2, 1, 3, 4, 0]);
}

#[test]
fn times_file_round_trips_and_skips_bad_lines() {
    let dir = std::env::temp_dir().join(format!("gc-cli-times-{}", std::process::id()));
    let path = dir.join("times.tsv");
    fs::create_dir_all(&dir).unwrap();
    fs::write(&path, "a\t1.5\nbroken\nb\tnan?\nc\t20.0\n").unwrap();
    let times = read_times(&path);
    assert_eq!(times.len(), 2);
    assert_eq!(times["a"], 1.5);
    assert_eq!(times["c"], 20.0);
    assert!(read_times(&dir.join("missing.tsv")).is_empty());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_hash_mismatch_fails_unless_blessing_but_a_ram_check_always_can() {
    let sys = crate::harness::test_system();
    let good = crc32(&sys.framebuffer()[..]);
    let ck = parse_check(&table(&format!(
        "frame = 1\nhash = \"{:08X}\"\nram = [\"0030=A5\"]",
        good ^ 1
    )))
    .unwrap();
    let errs = check_errors(&ck, &sys, None, (good, 0), false, 0);
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].starts_with("hash"), "{errs:?}");
    assert!(check_errors(&ck, &sys, None, (good, 0), true, 0).is_empty());

    let wrong_ram = parse_check(&table("frame = 1\nram = [\"0030=00\"]")).unwrap();
    for bless in [false, true] {
        let errs = check_errors(&wrong_ram, &sys, None, (good, 0), bless, 0);
        assert!(errs.iter().any(|e| e.contains("[0030]=A5 want 00")), "{errs:?}");
    }
}

#[test]
fn a_check_that_asserts_nothing_fails_until_blessed() {
    let sys = crate::harness::test_system();
    let ck = parse_check(&table("frame = 1")).unwrap();
    let errs = check_errors(&ck, &sys, None, (0, 0), false, 0);
    assert!(errs.iter().any(|e| e.contains("checks nothing")), "{errs:?}");
    assert!(check_errors(&ck, &sys, None, (0, 0), true, 0).is_empty());
}

#[test]
fn blessing_writes_reached_hashes_and_keeps_rgba_opt_in() {
    let mut doc: DocumentMut = "[[check]]\nframe = 1\n\n[[check]]\nframe = 2\nrgba_hash = \"0\"\n\n\
                                [[check]]\nframe = 3\nhash = \"00000007\"\n"
        .parse()
        .unwrap();
    let changed = bless_hashes(&mut doc, &[Some((0xA, 0xB)), Some((0xC, 0xD)), None]);
    assert!(changed);
    let checks = doc["check"].as_array_of_tables().unwrap();
    let get = |i: usize, key: &str| checks.get(i).unwrap().get(key).and_then(Item::as_str);
    assert_eq!(get(0, "hash"), Some("0000000A"));
    assert_eq!(get(0, "rgba_hash"), None, "rgba_hash is only updated where it exists");
    assert_eq!(get(1, "rgba_hash"), Some("0000000D"));
    assert_eq!(get(2, "hash"), Some("00000007"), "an unreached check keeps its hash");
    assert!(!bless_hashes(&mut doc, &[Some((0xA, 0xB)), Some((0xC, 0xD)), None]));
}
