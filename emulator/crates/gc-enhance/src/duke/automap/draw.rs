//! Drawing the automap over the presented frame: the room panel shown in
//! play and the level map shown while paused.

use gc_core::{SCREEN_HEIGHT, SCREEN_WIDTH};

use super::explore::{EXIT, Explored, NONE, Position, Segment};
use super::layout::{Layout, layout};

type Colour = [u8; 3];

const PANEL: Colour = [8, 20, 12];
const FLOOR: Colour = [36, 58, 40];
const WALL: Colour = [150, 176, 150];
const DUKE: Colour = [255, 214, 64];
/// A door to a segment not visited yet.
const NEW: Colour = [90, 220, 255];
/// A door to a visited segment.
const SEEN: Colour = [118, 136, 118];
const LOCKED: Colour = [255, 86, 64];
const EXIT_DOOR: Colour = [110, 255, 110];
const ROOM: Colour = [200, 220, 200];

/// Rows of the screen above the game's status bar.
const VIEW_HEIGHT: i32 = 136;
/// Room panel: pixels per lane and per step.
const CELL: i32 = 3;

/// The RGBA8 frame, clipped to the screen.
pub(super) struct Canvas<'a> {
    rgba: &'a mut [u8],
}

impl<'a> Canvas<'a> {
    pub(super) fn new(rgba: &'a mut [u8]) -> Self {
        Canvas { rgba }
    }

    /// Mixes `colour` into pixel (x, y): `alpha` 255 replaces it.
    fn blend(&mut self, x: i32, y: i32, colour: Colour, alpha: u16) {
        let (Ok(x), Ok(y)) = (usize::try_from(x), usize::try_from(y)) else {
            return;
        };
        if x >= SCREEN_WIDTH || y >= SCREEN_HEIGHT {
            return;
        }
        let at = (y * SCREEN_WIDTH + x) * 4;
        let Some(pixel) = self.rgba.get_mut(at..at + 3) else {
            return;
        };
        for (old, new) in pixel.iter_mut().zip(colour) {
            let mixed = (u16::from(*old) * (255 - alpha) + u16::from(new) * alpha) / 255;
            *old = mixed as u8;
        }
    }

    fn fill(&mut self, x: i32, y: i32, width: i32, height: i32, colour: Colour) {
        self.shade(x, y, width, height, colour, 255);
    }

    fn shade(&mut self, x: i32, y: i32, width: i32, height: i32, colour: Colour, alpha: u16) {
        for row in y..y + height {
            for column in x..x + width {
                self.blend(column, row, colour, alpha);
            }
        }
    }

    fn outline(&mut self, x: i32, y: i32, width: i32, height: i32, colour: Colour) {
        self.fill(x, y, width, 1, colour);
        self.fill(x, y + height - 1, width, 1, colour);
        self.fill(x, y, 1, height, colour);
        self.fill(x + width - 1, y, 1, height, colour);
    }

    fn line(&mut self, from: (i32, i32), to: (i32, i32), colour: Colour) {
        let (mut x, mut y) = from;
        let (dx, dy) = ((to.0 - x).abs(), -(to.1 - y).abs());
        let (sx, sy) = ((to.0 - x).signum(), (to.1 - y).signum());
        let mut error = dx + dy;
        loop {
            self.blend(x, y, colour, 255);
            if (x, y) == to {
                return;
            }
            let twice = 2 * error;
            if twice >= dy {
                error += dy;
                x += sx;
            }
            if twice <= dx {
                error += dx;
                y += sy;
            }
        }
    }

    /// An arrow pointing up (Duke facing the far wall) in the 3x3 block at
    /// (x, y).
    fn arrow(&mut self, x: i32, y: i32) {
        for (dx, dy) in [(1, 0), (0, 1), (1, 1), (2, 1), (0, 2), (2, 2)] {
            self.blend(x + dx, y + dy, DUKE, 255);
        }
    }
}

/// The colour of a door or link to `target`.
fn link_colour(explored: &Explored, target: u8, locked: bool) -> Colour {
    match target {
        _ if locked => LOCKED,
        EXIT => EXIT_DOOR,
        _ if explored.visited(target) => SEEN,
        _ => NEW,
    }
}

/// The segment Duke stands in, to scale, in the top right corner: the far
/// wall at the top (the view always faces it), its doors, the ways back at
/// the bottom, and Duke.
pub(super) fn room_panel(canvas: &mut Canvas, explored: &Explored) {
    let Some((at, segment)) = explored.current() else {
        return;
    };
    // In lanes and steps, kept to what fits the corner.
    let (lanes, steps) = (segment.width.clamp(1, 16), segment.length.clamp(1, 14));
    let (width, length) = (i32::from(lanes) * CELL, i32::from(steps) * CELL);
    // Floor at (x, y); a 1 px wall and a 1 px margin round it.
    let (x, y) = (SCREEN_WIDTH as i32 - 4 - width, 4);
    canvas.shade(x - 3, y - 3, width + 6, length + 6, PANEL, 170);
    canvas.fill(x, y, width, length, FLOOR);
    canvas.outline(x - 1, y - 1, width + 2, length + 2, WALL);
    let lane_x = |lane: u8| x + (i32::from(lane.clamp(1, lanes)) - 1) * CELL;
    for (n, door) in segment.doors.iter().enumerate() {
        let Some(door) = door else { continue };
        let colour = link_colour(explored, door.target, door.locked);
        match (segment.junction(), n) {
            (true, 1) => canvas.fill(x - 2, y, 2, CELL, colour),
            (true, 0) => canvas.fill(x + width, y, 2, CELL, colour),
            _ => canvas.fill(lane_x(door.lane), y - 2, CELL, 2, colour),
        }
    }
    for (lane, target) in [(1, segment.behind[0]), (lanes, segment.behind[1])] {
        if target != NONE {
            let colour = link_colour(explored, target, false);
            canvas.fill(lane_x(lane), y + length, CELL, 2, colour);
        }
    }
    let depth = i32::from(at.depth.min(steps - 1));
    canvas.arrow(lane_x(at.lane), y + length - CELL - depth * CELL);
}

/// Screen centre of each node of `layout`.
fn place(layout: &Layout, row: usize, column: usize) -> (i32, i32) {
    let rows = layout.row_sizes.len().max(1) as i32;
    // Closer rows for deeper levels, down to 3 px (40 rows fit).
    let row_gap = ((VIEW_HEIGHT - 16) / rows.max(2)).clamp(3, 18);
    let in_row = layout.row_sizes.get(row).copied().unwrap_or(1) as i32;
    let column_gap = ((SCREEN_WIDTH as i32 - 20) / in_row.max(1)).clamp(8, 32);
    let x = SCREEN_WIDTH as i32 / 2 + (2 * column as i32 - (in_row - 1)) * column_gap / 2;
    let y = VIEW_HEIGHT - 12 - row as i32 * row_gap;
    (x, y)
}

/// Every segment seen so far as a dot, rooms larger than corridors, lines
/// for the links between them; segments only seen through a door are
/// hollow, and Duke's segment blinks.
pub(super) fn level_map(canvas: &mut Canvas, explored: &Explored, blink: bool) {
    canvas.fill(0, 0, SCREEN_WIDTH as i32, VIEW_HEIGHT, PANEL);
    let layout = layout(explored);
    let centre = |segment: u8| {
        let node = layout.node(segment)?;
        Some(place(&layout, node.row, node.column))
    };
    for node in &layout.nodes {
        let Some(Some(segment)) = explored.segments.get(usize::from(node.segment)) else {
            continue;
        };
        let from = place(&layout, node.row, node.column);
        links(canvas, explored, segment, from, &centre);
    }
    let here = explored.at.map(|at: Position| at.segment);
    for node in &layout.nodes {
        let (x, y) = place(&layout, node.row, node.column);
        let seen = explored
            .segments
            .get(usize::from(node.segment))
            .copied()
            .flatten();
        match seen {
            Some(segment) if segment.width > 1 => canvas.fill(x - 2, y - 2, 5, 5, ROOM),
            Some(_) => canvas.fill(x - 1, y - 1, 3, 3, ROOM),
            None => {
                canvas.fill(x - 2, y - 2, 5, 5, PANEL);
                canvas.outline(x - 2, y - 2, 5, 5, NEW);
            }
        }
        if here == Some(node.segment) {
            canvas.fill(x - 1, y - 1, 3, 3, DUKE);
            if blink {
                canvas.outline(x - 4, y - 4, 9, 9, DUKE);
            }
        }
    }
}

/// The lines from a visited segment at `from` to the segments it links to,
/// and a mark above it for a door to the level exit.
fn links(
    canvas: &mut Canvas,
    explored: &Explored,
    segment: &Segment,
    from: (i32, i32),
    centre: &dyn Fn(u8) -> Option<(i32, i32)>,
) {
    for door in segment.doors.iter().flatten() {
        let colour = link_colour(explored, door.target, door.locked);
        if door.target == EXIT {
            canvas.line(from, (from.0, from.1 - 6), colour);
            canvas.fill(from.0 - 2, from.1 - 9, 5, 3, colour);
        } else if let Some(to) = centre(door.target) {
            canvas.line(from, to, colour);
        }
    }
    for target in segment.behind {
        if target != NONE
            && let Some(to) = centre(target)
        {
            canvas.line(from, to, SEEN);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::explore::tests::first_room;
    use super::*;

    fn pixel(rgba: &[u8], x: usize, y: usize) -> [u8; 3] {
        let at = (y * SCREEN_WIDTH + x) * 4;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    }

    #[test]
    fn the_room_panel_shows_duke_and_the_door() {
        let mut explored = Explored::default();
        explored.observe(&first_room());
        let mut rgba = vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
        room_panel(&mut Canvas::new(&mut rgba), &explored);
        // 11 lanes x 9 steps at 3 px: the floor starts at x 200-4-33 = 163.
        let (x, y) = (163, 4);
        assert_eq!(
            pixel(&rgba, x + 7 * 3, y - 1),
            NEW,
            "door at lane 8, unvisited"
        );
        // Duke at lane 2, depth 0: the bottom row of cells, arrow tip.
        assert_eq!(pixel(&rgba, x + 3 + 1, y + 27 - 3), DUKE);
        assert_eq!(pixel(&rgba, x + 3, y + 27 - 3), FLOOR, "beside the tip");
    }

    #[test]
    fn the_level_map_marks_where_duke_is() {
        let mut explored = Explored::default();
        explored.observe(&first_room());
        let mut rgba = vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
        level_map(&mut Canvas::new(&mut rgba), &explored, false);
        let layout = layout(&explored);
        let (x, y) = place(&layout, 0, 0);
        assert_eq!(pixel(&rgba, x as usize, y as usize), DUKE);
        let (x, y) = place(&layout, 1, 0);
        assert_eq!(
            pixel(&rgba, x as usize - 2, y as usize),
            NEW,
            "segment 1, seen through the door"
        );
    }
}
