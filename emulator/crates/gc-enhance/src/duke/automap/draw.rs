//! Drawing the automap over the presented frame: the room panel shown in
//! play and the level map shown while paused.

use gc_core::{SCREEN_HEIGHT, SCREEN_WIDTH};

use super::explore::{EXIT, Explored, NONE, Position};
use super::layout::{Layout, Link, layout};
use super::level::Plan;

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
/// Room panel: most pixels per lane and per step, and the most pixels its
/// floor may take.
const CELL: i32 = 3;
const PANEL_WIDTH: i32 = 60;
const PANEL_HEIGHT: i32 = 44;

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

    fn polyline(&mut self, points: &[(i32, i32)], colour: Colour) {
        for pair in points.windows(2) {
            self.line(pair[0], pair[1], colour);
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
    // Up to 3 px a lane and a step, less for a segment that would not fit
    // the corner (the longest corridor is 42 steps, the widest room 25 lanes).
    let lanes = i32::from(segment.width.clamp(1, PANEL_WIDTH as u8));
    let steps = i32::from(segment.length.clamp(1, PANEL_HEIGHT as u8));
    let (cell_x, cell_y) = (
        (PANEL_WIDTH / lanes).clamp(1, CELL),
        (PANEL_HEIGHT / steps).clamp(1, CELL),
    );
    let (width, length) = (lanes * cell_x, steps * cell_y);
    // Floor at (x, y); a 1 px wall and a 1 px margin round it.
    let (x, y) = (SCREEN_WIDTH as i32 - 4 - width, 4);
    canvas.shade(x - 3, y - 3, width + 6, length + 6, PANEL, 170);
    canvas.fill(x, y, width, length, FLOOR);
    canvas.outline(x - 1, y - 1, width + 2, length + 2, WALL);
    let lane_x = |lane: u8| x + (i32::from(lane).clamp(1, lanes) - 1) * cell_x;
    for (n, door) in segment.doors.iter().enumerate() {
        let Some(door) = door else { continue };
        let colour = link_colour(explored, door.target, door.locked);
        match (segment.junction(), n) {
            (true, 1) => canvas.fill(x - 2, y, 2, cell_y.max(2), colour),
            (true, 0) => canvas.fill(x + width, y, 2, cell_y.max(2), colour),
            _ => canvas.fill(lane_x(door.lane), y - 2, cell_x.max(2), 2, colour),
        }
    }
    for (lane, target) in [(1, segment.behind[0]), (segment.width, segment.behind[1])] {
        if target != NONE {
            let colour = link_colour(explored, target, false);
            canvas.fill(lane_x(lane), y + length, cell_x.max(2), 2, colour);
        }
    }
    // The arrow is 3 px; centred on its cell when cells are smaller.
    let depth = i32::from(at.depth).min(steps - 1);
    let (cx, cy) = (
        lane_x(at.lane) + cell_x / 2,
        y + length - cell_y * (depth + 1) + cell_y / 2,
    );
    canvas.arrow(cx - 1, cy - 1);
}

/// Screen centre of each node of `layout`.
fn place(layout: &Layout, row: usize, column: usize) -> (i32, i32) {
    let rows = layout.row_sizes.len().max(1) as i32;
    // Closer rows for deeper levels, down to 3 px (40 rows fit).
    let row_gap = ((VIEW_HEIGHT - 16) / rows.max(2)).clamp(3, 28);
    let in_row = layout.row_sizes.get(row).copied().unwrap_or(1) as i32;
    let column_gap = ((SCREEN_WIDTH as i32 - 20) / in_row.max(1)).clamp(8, 48);
    let x = SCREEN_WIDTH as i32 / 2 + (2 * column as i32 - (in_row - 1)) * column_gap / 2;
    let y = VIEW_HEIGHT - 12 - row as i32 * row_gap;
    (x, y)
}

/// `colour` halfway to the panel's, for what Duke has not been to.
fn dim(colour: Colour) -> Colour {
    let mut mixed = colour;
    for (out, panel) in mixed.iter_mut().zip(PANEL) {
        *out = ((u16::from(*out) + u16::from(panel)) / 2) as u8;
    }
    mixed
}

/// The level map: rooms as dots and the corridors between them as lines
/// (see [`layout`]), with a mark above a dot whose door is the level exit.
/// What Duke has visited is bright and the rest of the level's `plan` dim;
/// without a plan, segments only seen through a door are hollow. Duke's
/// segment blinks.
pub(super) fn level_map(
    canvas: &mut Canvas,
    explored: &Explored,
    plan: Option<&Plan>,
    blink: bool,
) {
    canvas.fill(0, 0, SCREEN_WIDTH as i32, VIEW_HEIGHT, PANEL);
    // What is known of each segment: as Duke saw it, else as planned.
    let known: Plan =
        std::array::from_fn(|i| explored.segments[i].or_else(|| plan.and_then(|plan| plan[i])));
    let layout = layout(&known);
    let here = explored.at.map(|at: Position| at.segment);
    let mark_duke = |canvas: &mut Canvas, (x, y): (i32, i32)| {
        canvas.fill(x - 1, y - 1, 3, 3, DUKE);
        if blink {
            canvas.outline(x - 4, y - 4, 9, 9, DUKE);
        }
    };
    let mut duke = None;
    // Links with nothing visited first, so the others draw over them.
    for bright in [false, true] {
        for link in &layout.links {
            let visited = |segment| explored.visited(segment);
            let seen = link
                .ends
                .into_iter()
                .chain(link.via.iter().copied())
                .any(visited);
            if seen != bright {
                continue;
            }
            let route = route(&layout, link, parallel(&layout, link));
            canvas.polyline(&route, link_colour_of(explored, &known, link));
            for (n, &corridor) in link.via.iter().enumerate() {
                let point = along_route(&route, (n + 1) as i32, link.via.len() as i32 + 1);
                let colour = if visited(corridor) { ROOM } else { dim(ROOM) };
                canvas.fill(point.0 - 1, point.1 - 1, 2, 2, colour);
                if here == Some(corridor) {
                    duke = Some(point);
                }
            }
        }
    }
    for node in &layout.nodes {
        let (x, y) = place(&layout, node.row, node.column);
        let visited = explored.visited(node.segment);
        let colour = if visited { ROOM } else { dim(ROOM) };
        match known.get(usize::from(node.segment)).copied().flatten() {
            Some(segment) => {
                let exit = segment
                    .doors
                    .iter()
                    .flatten()
                    .any(|door| door.target == EXIT);
                if exit {
                    let green = if visited { EXIT_DOOR } else { dim(EXIT_DOOR) };
                    canvas.line((x, y), (x, y - 6), green);
                    canvas.fill(x - 2, y - 9, 5, 3, green);
                }
                let size = if segment.width > 1 { 5 } else { 3 };
                canvas.fill(x - size / 2, y - size / 2, size, size, colour);
            }
            None => {
                canvas.fill(x - 2, y - 2, 5, 5, PANEL);
                canvas.outline(x - 2, y - 2, 5, 5, NEW);
            }
        }
        if here == Some(node.segment) {
            duke = Some((x, y));
        }
    }
    if let Some(point) = duke {
        mark_duke(canvas, point);
    }
}

/// A link's colour: red when a door along it is locked, then grey once Duke
/// has been at both ends, cyan when he has been at one (a way on to
/// explore), and dim when at neither.
fn link_colour_of(explored: &Explored, known: &Plan, link: &Link) -> Colour {
    let chain: Vec<u8> = std::iter::once(link.ends[0])
        .chain(link.via.iter().copied())
        .chain(std::iter::once(link.ends[1]))
        .collect();
    let locked = chain.windows(2).any(|pair| {
        let locked_door = |from: u8, to: u8| {
            known[usize::from(from)].is_some_and(|segment| {
                segment
                    .doors
                    .iter()
                    .flatten()
                    .any(|door| door.target == to && door.locked)
            })
        };
        locked_door(pair[0], pair[1]) || locked_door(pair[1], pair[0])
    });
    let ends = link
        .ends
        .iter()
        .filter(|&&end| explored.visited(end))
        .count();
    match (locked, ends) {
        (true, 0) => dim(LOCKED),
        (true, _) => LOCKED,
        (false, 2) => SEEN,
        (false, 1) => NEW,
        (false, _) => dim(SEEN),
    }
}

/// How far to bow `link` from the straight line: 0 for the first link
/// between its two dots, then 6 px one side, 6 px the other, 12 px...
fn parallel(layout: &Layout, link: &Link) -> i32 {
    let same =
        |other: &&Link| other.ends == link.ends || other.ends == [link.ends[1], link.ends[0]];
    let before = layout
        .links
        .iter()
        .take_while(|other| !std::ptr::eq(*other, link))
        .filter(|other| same(other))
        .count() as i32;
    let sign = if before % 2 == 1 { 1 } else { -1 };
    sign * 6 * ((before + 1) / 2)
}

/// The points of a link's line. Linked dots are in the same row or the
/// next (rows come from a breadth-first walk). A line is straight unless
/// it is `bow`ed out at its middle (a second line between the same dots),
/// joins two dots of a row with others between them (it bows up, clear of
/// them), or loops back to its dot (a loop out to the right, or the left
/// for a second one).
fn route(layout: &Layout, link: &Link, bow: i32) -> Vec<(i32, i32)> {
    let (Some(a), Some(b)) = (layout.node(link.ends[0]), layout.node(link.ends[1])) else {
        return Vec::new();
    };
    let from = place(layout, a.row, a.column);
    let to = place(layout, b.row, b.column);
    if a.segment == b.segment {
        let side = if bow < 0 { -1 } else { 1 };
        let reach = 14 + bow.abs();
        let (x, y) = from;
        return vec![
            from,
            (x + side * reach / 2, y - 7),
            (x + side * reach, y),
            (x + side * reach / 2, y + 7),
            to,
        ];
    }
    let middle = ((from.0 + to.0) / 2, (from.1 + to.1) / 2);
    let bent = if a.row == b.row && a.column.abs_diff(b.column) > 1 {
        (middle.0, middle.1 - 8 + bow)
    } else if bow == 0 {
        return vec![from, to];
    } else if (to.0 - from.0).abs() > (to.1 - from.1).abs() {
        (middle.0, middle.1 + bow)
    } else {
        (middle.0 + bow, middle.1)
    };
    vec![from, bent, to]
}

/// The point `n / of` of the way along `route`, by length.
fn along_route(route: &[(i32, i32)], n: i32, of: i32) -> (i32, i32) {
    let length = |(a, b): ((i32, i32), (i32, i32))| (b.0 - a.0).abs().max((b.1 - a.1).abs());
    let pieces: Vec<_> = route.windows(2).map(|w| (w[0], w[1])).collect();
    let total: i32 = pieces.iter().copied().map(length).sum();
    let mut left = total * n / of.max(1);
    for piece in pieces {
        let span = length(piece);
        if left <= span && span > 0 {
            let ((x0, y0), (x1, y1)) = piece;
            return (x0 + (x1 - x0) * left / span, y0 + (y1 - y0) * left / span);
        }
        left -= span;
    }
    route.last().copied().unwrap_or_default()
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
    fn a_line_along_a_row_bows_clear_of_the_dots_between() {
        use super::super::layout::Node;
        let node = |segment, column| Node {
            segment,
            row: 1,
            column,
        };
        let layout = Layout {
            nodes: vec![node(0, 0), node(1, 1), node(2, 2)],
            row_sizes: vec![1, 3],
            links: Vec::new(),
        };
        let link = |ends| Link {
            ends,
            via: Vec::new(),
        };
        let along_row = route(&layout, &link([0, 2]), 0);
        let middle = place(&layout, 1, 1);
        assert_eq!(along_row.len(), 3);
        assert!(along_row[1].1 < middle.1 - 4, "above dot 1: {along_row:?}");
        assert_eq!(
            route(&layout, &link([0, 1]), 0).len(),
            2,
            "next to each other"
        );
        let looped = route(&layout, &link([1, 1]), 0);
        assert_eq!((looped[0], looped[4]), (middle, middle));
        assert!(looped[2].0 > middle.0, "a loop to the right");
    }

    #[test]
    fn points_along_a_route_split_it_by_length() {
        let route = [(0, 0), (10, 0), (10, 10)];
        assert_eq!(along_route(&route, 1, 4), (5, 0));
        assert_eq!(along_route(&route, 3, 4), (10, 5));
        assert_eq!(along_route(&route, 1, 0), (10, 10), "no parts");
        assert_eq!(along_route(&[(3, 4)], 1, 2), (3, 4), "a single point");
        assert_eq!(along_route(&[(3, 4), (3, 4)], 1, 2), (3, 4), "no length");
        assert_eq!(along_route(&[], 1, 2), (0, 0));
    }

    #[test]
    fn the_level_map_marks_where_duke_is() {
        let mut explored = Explored::default();
        explored.observe(&first_room());
        let mut rgba = vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
        level_map(&mut Canvas::new(&mut rgba), &explored, None, false);
        let layout = layout(&explored.segments);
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
