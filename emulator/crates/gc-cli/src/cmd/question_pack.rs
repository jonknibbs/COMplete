//! `question-pack`: builds a text file of questions into a patch for a quiz
//! cartridge (format in `gc_host::question_pack`).

use std::path::{Path, PathBuf};

use gc_core::Cart;
use gc_host::question_pack::{self, quiz_wiz};
use gc_host::softpatch;

use crate::args::AnyResult;

#[derive(clap::Subcommand)]
pub enum QuestionPackCmd {
    /// Build a question file into a BPS patch. Categories the file leaves out
    /// keep the cartridge's questions. Only Quiz Wiz is supported so far.
    Build {
        /// The original cartridge.
        cart: PathBuf,
        /// The question file.
        questions: PathBuf,
        /// The patch to write. Named like the cartridge and put beside it, the
        /// desktop applies it by itself.
        #[arg(short, long, value_name = "FILE")]
        out: PathBuf,
    },
    /// Write the cartridge's own questions as a question file, for your own
    /// use: they are copyrighted, so do not share it.
    Export {
        /// The original cartridge.
        cart: PathBuf,
        /// The question file to write.
        #[arg(short, long, value_name = "FILE")]
        out: PathBuf,
    },
}

pub fn run(cmd: QuestionPackCmd) -> AnyResult<()> {
    match cmd {
        QuestionPackCmd::Build { cart, questions, out } => build(&cart, &questions, &out),
        QuestionPackCmd::Export { cart, out } => {
            let categories = quiz_wiz::export(&load(&cart)?)?;
            write(&out, question_pack::to_text(&categories).as_bytes())
        }
    }
}

fn build(cart: &Path, questions: &Path, out: &Path) -> AnyResult<()> {
    let cart = load(cart)?;
    let pack = question_pack::load_file(questions)?;
    let built = quiz_wiz::build(&cart, &pack).map_err(|e| format!("{}:\n{e}", questions.display()))?;
    write(out, &softpatch::create_bps(&cart, &built.image))?;
    for (name, (count, new)) in quiz_wiz::CATEGORIES.iter().zip(built.counts) {
        println!("{name:<18} {count:>5} {}", if new { "new" } else { "original" });
    }
    println!("{} of {} bytes used", built.used, built.available);
    Ok(())
}

fn load(path: &Path) -> AnyResult<Vec<u8>> {
    let cart = Cart::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(cart.file_bytes().to_vec())
}

fn write(path: &Path, data: &[u8]) -> AnyResult<()> {
    gc_core::file::write_atomic(path, data).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("wrote {} ({} bytes)", path.display(), data.len());
    Ok(())
}
