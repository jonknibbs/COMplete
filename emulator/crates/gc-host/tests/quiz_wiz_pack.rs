//! ROM integration tests of question packs for Quiz Wiz: every original
//! question survives a rebuild, and the game plays a new pack.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;

use gc_core::bus::EXT_RAM_SIZE;
use gc_core::{Bios, Cart, System, button};
use gc_host::question_pack::{Category, parse, quiz_wiz, to_text};
use gc_host::softpatch;
use roms::*;

const QUIZ_WIZ: &str = "Quiz Wiz - Cyber Trivia (1997) (71-524).tgc";
const SAMPLE: &str = include_str!("data/quiz-wiz-sample.txt");

/// From power-on to the first question (one player, Sports).
const TO_QUESTION: [(u64, u32, u32); 6] =
    [(700, 30, 40), (2620, 165, 140), (2900, 38, 95), (3000, 170, 145), (3400, 100, 80), (3700, 170, 145)];
/// Answer the first question with C.
const ANSWER_C: [(u64, u32, u32); 2] = [(4110, 60, 84), (4160, 75, 152)];
/// The question on the screen, as text with string ends.
const TEXT: usize = 0x243;

fn quiz_wiz() -> Option<(Bios, Vec<u8>)> {
    let bios = known_bios()?;
    let path = rom_dir().join(QUIZ_WIZ);
    if !path.exists() {
        skip(&format!("missing {}", path.display()));
        return None;
    }
    Some((bios, Cart::load(&path).unwrap().file_bytes().to_vec()))
}

fn sample_cart(cart: &[u8]) -> Vec<u8> {
    let built = quiz_wiz::build(cart, &parse(SAMPLE).unwrap()).unwrap();
    let patch = softpatch::create_bps(cart, &built.image);
    assert!(patch.len() < 1000, "the patch holds more than the new questions: {} bytes", patch.len());
    softpatch::apply(&patch, cart).unwrap()
}

fn power_on(bios: &Bios, image: &[u8]) -> System {
    let mut system = System::new(bios.clone());
    system.set_battery_ram(true);
    system.insert_cart(0, Cart::from_bytes(image).unwrap());
    system
}

fn shows(system: &System, text: &str) -> bool {
    system.bus().ram()[TEXT..].starts_with(text.as_bytes())
}

fn plain(categories: &[Category]) -> Vec<(String, [String; 4], usize)> {
    let questions = categories.iter().flat_map(|c| &c.questions);
    questions.map(|q| (q.text.clone(), q.answers.clone(), q.correct)).collect()
}

#[test]
fn every_original_question_survives_a_rebuild() {
    let Some((_, cart)) = quiz_wiz() else { return };
    let original = quiz_wiz::export(&cart).unwrap();
    let built = quiz_wiz::build(&cart, &parse(&to_text(&original)).unwrap()).unwrap();
    assert_eq!(built.counts, [(800, true); 5]);
    assert_eq!(plain(&quiz_wiz::questions(&built.image).unwrap()), plain(&original));
}

#[test]
fn the_game_plays_a_pack_and_starts_it_again_at_its_end() {
    let Some((bios, cart)) = quiz_wiz() else { return };
    let mut system = power_on(&bios, &sample_cart(&cart));
    let taps: Vec<_> = TO_QUESTION
        .into_iter()
        .chain(ANSWER_C)
        // Question 2: A. Question 3: B.
        .chain([(4700, 60, 84), (4750, 75, 152), (5400, 60, 84), (5460, 75, 152)])
        .collect();
    run_bios_tap(&mut system, &taps, 4100);
    assert!(shows(&system, "Which country won the"));
    run_bios_tap(&mut system, &taps, 4600);
    assert!(shows(&system, "Skateboarding,"));
    run_bios_tap(&mut system, &taps, 5300);
    assert!(shows(&system, "What is \"VAR\""));
    run_bios_tap(&mut system, &taps, 5890);
    assert!(shows(&system, "Which country won the"));
}

/// Powers on with `save` in the battery RAM and goes to the first question.
fn resume(bios: &Bios, image: &[u8], save: &[u8; EXT_RAM_SIZE]) -> System {
    // The BIOS first asks whether to keep the data it found: A keeps it.
    const PROMPT: u64 = 330;
    let mut system = power_on(bios, image);
    system.load_ext_ram(save);
    run_bios_tap(&mut system, &[], 300);
    system.bus_mut().input_mut().buttons = button::A;
    run_bios_tap(&mut system, &[], PROMPT);
    system.bus_mut().input_mut().buttons = 0;
    let taps = TO_QUESTION.map(|(frame, x, y)| (frame + PROMPT, x, y));
    run_bios_tap(&mut system, &taps, 4840);
    system
}

#[test]
fn a_player_with_an_old_save_starts_at_the_first_new_question() {
    let Some((bios, cart)) = quiz_wiz() else { return };
    // MENU, YES, ENTER, then EXIT, YES, ENTER: the game saves its place only
    // when the player leaves this way.
    let leave = [
        (5100, 170, 152),
        (5300, 77, 104),
        (5400, 100, 136),
        (5900, 22, 145),
        (6150, 75, 73),
        (6250, 100, 104),
    ];
    let taps: Vec<_> = TO_QUESTION.into_iter().chain(ANSWER_C).chain(leave).collect();
    let mut system = power_on(&bios, &cart);
    run_bios_tap(&mut system, &taps, 4100);
    assert!(shows(&system, "Who invented the game"));
    run_bios_tap(&mut system, &taps, 6900);
    let save = *system.ext_ram();

    // The save does carry the place on: the original goes on from it.
    std::thread::scope(|scope| {
        scope.spawn(|| assert!(shows(&resume(&bios, &cart, &save), "Table tennis players")));
        scope.spawn(|| assert!(shows(&resume(&bios, &sample_cart(&cart), &save), "Which country won the")));
    });
}
