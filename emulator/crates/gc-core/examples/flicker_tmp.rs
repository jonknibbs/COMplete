use std::path::PathBuf;

use gc_core::{Bios, Cart, System};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let state = std::fs::read(&args[1]).unwrap();
    let patched = args[2] == "1";
    let speed: u32 = args[3].parse().unwrap();
    let frames: usize = args[4].parse().unwrap();
    let out = PathBuf::from(&args[5]);
    let dir = PathBuf::from(std::env::var("GC_ROM_DIR").unwrap());
    let bios = Bios::find_in_dir(&dir).unwrap();
    let mut sonic =
        Cart::from_bytes(&std::fs::read(dir.join("Sonic Jam (USA).tgc")).unwrap()).unwrap();
    let ids: &[&str] = if patched {
        &["sonic-jam/physics", "sonic-jam/high-refresh-movement"]
    } else {
        &["sonic-jam/physics"]
    };
    let patches: Vec<_> = ids
        .iter()
        .map(|id| gc_core::patches::find(id).unwrap())
        .collect();
    sonic = sonic.with_patches(&patches).unwrap();
    let quiz = Cart::from_bytes(
        &std::fs::read(dir.join("Quiz Wiz - Cyber Trivia (1997) (71-524).tgc")).unwrap(),
    )
    .unwrap();
    let mut system = System::new(bios);
    system.set_dma_timing(true);
    system.insert_cart(0, sonic);
    system.insert_cart(1, quiz);
    system.load_state(&state).unwrap();
    system.set_overclock(speed);
    let (w, h) = (200usize, 160usize);
    let cols = 10;
    let rows = frames.div_ceil(cols);
    let mut sheet = vec![0u8; cols * (w + 2) * rows * (h + 2)];
    let sw = cols * (w + 2);
    for i in 0..frames {
        system.run_frame();
        let rgba = system.framebuffer_rgba();
        let (cx, cy) = ((i % cols) * (w + 2), (i / cols) * (h + 2));
        for y in 0..h {
            for x in 0..w {
                sheet[(cy + y) * sw + cx + x] = rgba[(y * w + x) * 4 + 1];
            }
        }
    }
    let mut pgm = format!("P5 {} {} 255\n", sw, rows * (h + 2)).into_bytes();
    pgm.extend_from_slice(&sheet);
    std::fs::write(out, pgm).unwrap();
}
