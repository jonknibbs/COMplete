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
