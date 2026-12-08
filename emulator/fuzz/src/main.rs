//! A stable-Rust mutation fuzzer for the targets in `lib.rs`, for machines
//! without nightly or libFuzzer (such as windows-gnu).
//!
//! ```text
//! gc-fuzz run <target|all> [--seconds N] [--seed N]   fuzz; a crash is saved and exits 1
//! gc-fuzz repro <target> <file>                       run one input
//! gc-fuzz list                                        the targets
//! ```
//!
//! It starts from each target's seeds (and any files in `corpus/<target>/`),
//! mutates them, and keeps an input that reaches an outcome not seen before.
//! A panic is a crash: the input is written to `artifacts/<target>/` and the
//! run for that target stops.

use std::panic;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gc_fuzz::{TARGETS, Target};

/// xorshift64*: deterministic for a given seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next() % n as u64) as usize }
    }
}

const INTERESTING: &[u64] = &[
    0, 1, 0x7F, 0x80, 0xFF, 0x100, 0x7FFF, 0x8000, 0xFFFF, 0x1_0000, 0x7FFF_FFFF, 0x8000_0000,
    0xFFFF_FFFF, u64::MAX >> 1, u64::MAX,
];

const MAX_LEN: usize = 1 << 20;
/// Inputs kept to mutate; past this a new one replaces a random one.
const MAX_CORPUS: usize = 4096;

fn mutate(input: &mut Vec<u8>, rng: &mut Rng, corpus: &[Vec<u8>]) {
    for _ in 0..1 + rng.below(6) {
        let len = input.len();
        match rng.below(10) {
            0 if len > 0 => {
                let i = rng.below(len);
                input[i] ^= 1 << rng.below(8);
            }
            1 if len > 0 => {
                let i = rng.below(len);
                input[i] = rng.next() as u8;
            }
            2 if len > 0 => {
                // An interesting value, 1 to 8 bytes, either byte order.
                let value = INTERESTING[rng.below(INTERESTING.len())];
                let width = 1 + rng.below(8);
                let at = rng.below(len);
                let bytes = if rng.below(2) == 0 { value.to_le_bytes() } else { value.to_be_bytes() };
                for (k, b) in bytes.iter().take(width).enumerate() {
                    if let Some(slot) = input.get_mut(at + k) {
                        *slot = *b;
                    }
                }
            }
            3 if len > 0 => {
                let at = rng.below(len);
                let end = (at + 1 + rng.below(64)).min(len);
                input.drain(at..end);
            }
            4 => {
                let at = rng.below(len + 1);
                let count = 1 + rng.below(32);
                let bytes: Vec<u8> = (0..count).map(|_| rng.next() as u8).collect();
                input.splice(at..at, bytes);
            }
            5 if len > 0 => input.truncate(rng.below(len)),
            6 if len > 1 => {
                // Copy a block within the input.
                let from = rng.below(len);
                let count = 1 + rng.below((len - from).min(256));
                let block = input[from..from + count].to_vec();
                let at = rng.below(len);
                input.splice(at..at, block);
            }
            7 if !corpus.is_empty() => {
                // Splice in part of another corpus entry.
                let other = &corpus[rng.below(corpus.len())];
                if !other.is_empty() {
                    let from = rng.below(other.len());
                    let end = (from + 1 + rng.below(512)).min(other.len());
                    let at = rng.below(len + 1);
                    input.splice(at..at, other[from..end].iter().copied());
                }
            }
            8 if len > 0 => {
                // Text formats: a random ASCII character, often a separator.
                const CHARS: &[u8] = b"|,:= \n#0123456789ABCDEFabcdefx-\"[]";
                let i = rng.below(len);
                input[i] = CHARS[rng.below(CHARS.len())];
            }
            _ if len > 0 => {
                let i = rng.below(len);
                input[i] = input[i].wrapping_add(rng.below(35) as u8).wrapping_sub(17);
            }
            _ => input.push(rng.next() as u8),
        }
    }
    input.truncate(MAX_LEN);
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn load_corpus(target: &Target) -> Vec<Vec<u8>> {
    let mut corpus = (target.seeds)();
    if let Ok(entries) = std::fs::read_dir(crate_dir().join("corpus").join(target.name)) {
        for entry in entries.flatten() {
            if let Ok(data) = std::fs::read(entry.path()) {
                corpus.push(data);
            }
        }
    }
    if corpus.is_empty() {
        corpus.push(Vec::new());
    }
    corpus
}

/// Runs `input`; `Err` holds the panic message.
fn run_one(target: &Target, input: &[u8]) -> Result<String, String> {
    panic::catch_unwind(|| (target.run)(input)).map_err(|payload| {
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "panic".to_owned())
    })
}

fn save_crash(target: &Target, input: &[u8]) -> PathBuf {
    let dir = crate_dir().join("artifacts").join(target.name);
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join(format!("crash-{:08x}.bin", gc_core::crc32::crc32(input)));
    let _ = std::fs::write(&path, input);
    path
}

/// Fuzzes one target for `seconds`; returns whether it found no crash.
fn fuzz(target: &Target, seconds: u64, seed: u64) -> bool {
    let mut rng = Rng(seed | 1);
    let mut corpus = load_corpus(target);
    let mut seen = std::collections::HashSet::new();
    for input in &corpus {
        match run_one(target, input) {
            Ok(outcome) => {
                seen.insert(outcome);
            }
            Err(message) => {
                println!("{}: a seed crashes: {message} ({})", target.name, save_crash(target, input).display());
                return false;
            }
        }
    }
    let started = Instant::now();
    let limit = Duration::from_secs(seconds);
    let mut runs: u64 = 0;
    while started.elapsed() < limit {
        let mut input = corpus[rng.below(corpus.len())].clone();
        mutate(&mut input, &mut rng, &corpus);
        runs += 1;
        match run_one(target, &input) {
            Ok(outcome) => {
                if seen.insert(outcome) {
                    if corpus.len() < MAX_CORPUS {
                        corpus.push(input);
                    } else {
                        let slot = rng.below(corpus.len());
                        corpus[slot] = input;
                    }
                }
            }
            Err(message) => {
                let path = save_crash(target, &input);
                println!("{}: CRASH after {runs} runs: {message}\n  input: {}", target.name, path.display());
                return false;
            }
        }
    }
    println!(
        "{}: ok, {runs} runs in {}s, {} outcomes, corpus {}",
        target.name,
        started.elapsed().as_secs(),
        seen.len(),
        corpus.len()
    );
    true
}

fn find(name: &str) -> Option<&'static Target> {
    TARGETS.iter().find(|t| t.name == name)
}

fn usage() -> ! {
    eprintln!("usage: gc-fuzz run <target|all> [--seconds N] [--seed N] | repro <target> <file> | list");
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Panics are reported per input, not printed by the default hook.
    panic::set_hook(Box::new(|_| {}));
    match args.first().map(String::as_str) {
        Some("list") => {
            for target in TARGETS {
                println!("{}", target.name);
            }
        }
        Some("repro") => {
            let (Some(target), Some(file)) = (args.get(1).and_then(|n| find(n)), args.get(2)) else {
                usage();
            };
            let input = std::fs::read(Path::new(file)).unwrap_or_else(|e| {
                eprintln!("{file}: {e}");
                std::process::exit(2);
            });
            match run_one(target, &input) {
                Ok(outcome) => println!("ok: {outcome}"),
                Err(message) => {
                    println!("CRASH: {message}");
                    std::process::exit(1);
                }
            }
        }
        Some("run") => {
            let mut seconds = 60;
            let mut seed = 0x9E37_79B9_7F4A_7C15;
            let mut rest = args[2..].iter();
            while let Some(flag) = rest.next() {
                let value = rest.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| usage());
                match flag.as_str() {
                    "--seconds" => seconds = value,
                    "--seed" => seed = value,
                    _ => usage(),
                }
            }
            let targets: Vec<&Target> = match args.get(1).map(String::as_str) {
                Some("all") => TARGETS.iter().collect(),
                Some(name) => vec![find(name).unwrap_or_else(|| usage())],
                None => usage(),
            };
            let mut clean = true;
            for target in targets {
                clean &= fuzz(target, seconds, seed);
            }
            if !clean {
                std::process::exit(1);
            }
        }
        _ => usage(),
    }
}
