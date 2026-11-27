//! Solitaire table segmentation for BIOS colour: felt, empty foundation slots
//! and cards, found by flood fill from the table edges.

use gc_core::system::{SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::detect::FRAMEBUFFER_SIZE;

/// First row of the solitaire table below the timer and score bar.
const SOLITAIRE_TABLE_TOP: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TableCell {
    Bar,
    Felt,
    Slot,
    Card,
}

/// Splits the solitaire table into felt (pen 4 reachable from the table
/// edges), empty foundation slots (pen 2 touching the felt) and cards.
pub(super) fn solitaire_table(framebuffer: &[u8; FRAMEBUFFER_SIZE]) -> Vec<TableCell> {
    let mut cells = vec![TableCell::Card; FRAMEBUFFER_SIZE];
    cells[..SOLITAIRE_TABLE_TOP * SCREEN_WIDTH].fill(TableCell::Bar);

    let edges = (0..SCREEN_WIDTH)
        .flat_map(|x| [(x, SOLITAIRE_TABLE_TOP), (x, SCREEN_HEIGHT - 1)])
        .chain((SOLITAIRE_TABLE_TOP..SCREEN_HEIGHT).flat_map(|y| [(0, y), (SCREEN_WIDTH - 1, y)]))
        .map(|(x, y)| y * SCREEN_WIDTH + x);
    let felt_seeds: Vec<usize> = edges.filter(|&i| framebuffer[i] == 4).collect();
    flood(framebuffer, &mut cells, felt_seeds, 4, TableCell::Felt);

    let slot_seeds: Vec<usize> = (SOLITAIRE_TABLE_TOP * SCREEN_WIDTH..FRAMEBUFFER_SIZE)
        .filter(|&i| {
            framebuffer[i] == 2
                && neighbours(i)
                    .any(|n| n >= SOLITAIRE_TABLE_TOP * SCREEN_WIDTH && cells[n] == TableCell::Felt)
        })
        .collect();
    flood(framebuffer, &mut cells, slot_seeds, 2, TableCell::Slot);
    cells
}

fn flood(
    framebuffer: &[u8; FRAMEBUFFER_SIZE],
    cells: &mut [TableCell],
    mut stack: Vec<usize>,
    pen: u8,
    cell: TableCell,
) {
    while let Some(index) = stack.pop() {
        if cells[index] != TableCell::Card || framebuffer[index] != pen {
            continue;
        }
        cells[index] = cell;
        stack.extend(neighbours(index));
    }
}

fn neighbours(index: usize) -> impl Iterator<Item = usize> {
    let x = index % SCREEN_WIDTH;
    let y = index / SCREEN_WIDTH;
    [
        (x > 0).then(|| index - 1),
        (x + 1 < SCREEN_WIDTH).then(|| index + 1),
        (y > 0).then(|| index - SCREEN_WIDTH),
        (y + 1 < SCREEN_HEIGHT).then(|| index + SCREEN_WIDTH),
    ]
    .into_iter()
    .flatten()
}
