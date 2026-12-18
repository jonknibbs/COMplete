//! The level map's layout. The level data says which segment leads to which
//! but not where each one lies (a laid-out-to-scale trial overlapped, see
//! the design doc), so the map is a diagram: rooms are dots and the
//! corridors between them lines. The start is at the bottom, each row one
//! link further on, and within a row the dots go in the order of the doors
//! that lead to them, left to right.
//!
//! A corridor with exactly two ways (in and on) is not a dot of its own: it
//! lies along the link between the dots at the ends of its chain. Rooms,
//! the start, corridors that branch or end, and those with the level exit
//! are dots.

use super::explore::{EXIT, MAX_SEGMENTS, Segment};
use super::level::Plan;

/// A dot: a segment's place on the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) segment: u8,
    /// Rows from the start, 0 at the bottom.
    pub(super) row: usize,
    /// Place in its row, from the left.
    pub(super) column: usize,
}

/// A line between two dots, through the corridors in between; both ends
/// are the same dot for a corridor loop that comes back to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Link {
    pub(super) ends: [u8; 2],
    /// The corridors along it, from `ends[0]`.
    pub(super) via: Vec<u8>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) nodes: Vec<Node>,
    /// Dots in each row.
    pub(super) row_sizes: Vec<usize>,
    pub(super) links: Vec<Link>,
}

impl Layout {
    pub(super) fn node(&self, segment: u8) -> Option<&Node> {
        self.nodes.iter().find(|node| node.segment == segment)
    }
}

/// The segments `segment` leads to, left to right as Duke faces its far
/// wall (by door lane; a T-junction's door 1 leads left and door 0 right),
/// then those behind it.
fn ordered_links(segment: &Segment) -> Vec<u8> {
    let mut doors: Vec<(u8, u8)> = segment
        .doors
        .iter()
        .enumerate()
        .filter_map(|(n, door)| {
            let door = door.as_ref()?;
            let sideways = match (segment.junction(), n) {
                (true, 1) => 0,
                (true, 0) => u8::MAX,
                _ => door.lane,
            };
            Some((sideways, door.target))
        })
        .collect();
    doors.sort_by_key(|&(sideways, _)| sideways);
    doors
        .into_iter()
        .map(|(_, target)| target)
        .chain(segment.behind)
        .filter(|&target| segment.links().any(|link| link == target))
        .collect()
}

/// The segments joined to each segment by a link either way, the known
/// segment's own links first in [`ordered_links`] order.
fn neighbours(known: &Plan) -> Vec<Vec<u8>> {
    let mut joined = vec![Vec::new(); MAX_SEGMENTS];
    let join = |joined: &mut Vec<Vec<u8>>, a: u8, b: u8| {
        if usize::from(a.max(b)) < MAX_SEGMENTS && a != b && !joined[usize::from(a)].contains(&b) {
            joined[usize::from(a)].push(b);
        }
    };
    for (index, segment) in known.iter().enumerate() {
        let Some(segment) = segment else { continue };
        for link in ordered_links(segment) {
            join(&mut joined, index as u8, link);
        }
    }
    for (index, segment) in known.iter().enumerate() {
        let Some(segment) = segment else { continue };
        for link in segment.links() {
            join(&mut joined, link, index as u8);
        }
    }
    joined
}

/// Whether segment `index` lies along a link rather than being a dot.
fn along(known: &Plan, joined: &[Vec<u8>], index: u8) -> bool {
    let Some(Some(segment)) = known.get(usize::from(index)) else {
        return false;
    };
    let exit = segment
        .doors
        .iter()
        .flatten()
        .any(|door| door.target == EXIT);
    index != 0 && segment.width == 1 && !exit && joined[usize::from(index)].len() == 2
}

/// From dot `from` through `first` and on along any corridors: the dot it
/// reaches and the corridors on the way.
fn follow(known: &Plan, joined: &[Vec<u8>], from: u8, first: u8) -> (u8, Vec<u8>) {
    let (mut previous, mut at, mut via) = (from, first, Vec::new());
    while along(known, joined, at) && at != from && via.len() < MAX_SEGMENTS {
        via.push(at);
        let Some(&next) = joined[usize::from(at)].iter().find(|&&n| n != previous) else {
            break;
        };
        (previous, at) = (at, next);
    }
    (at, via)
}

/// Lays out every segment in `known` and every segment they link to.
pub(super) fn layout(known: &Plan) -> Layout {
    let joined = neighbours(known);
    let mut placed = [false; MAX_SEGMENTS];
    let mut layout = Layout::default();
    let is_dot = |index: usize| !joined[index].is_empty() || known[index].is_some();
    // Breadth first from the start (segment 0), then from any dot not
    // reached (as after loading a state with no level plan).
    while let Some(root) =
        (0..MAX_SEGMENTS).find(|&i| is_dot(i) && !placed[i] && !along(known, &joined, i as u8))
    {
        placed[root] = true;
        let mut row = vec![root as u8];
        while !row.is_empty() {
            let row_index = layout.row_sizes.len();
            layout.row_sizes.push(row.len());
            let mut next = Vec::new();
            for (column, &dot) in row.iter().enumerate() {
                layout.nodes.push(Node {
                    segment: dot,
                    row: row_index,
                    column,
                });
                for &first in &joined[usize::from(dot)] {
                    let (end, via) = follow(known, &joined, dot, first);
                    let same = |link: &Link| {
                        link.ends == [end, dot] && link.via.iter().rev().eq(via.iter())
                    };
                    // A corridor loop back to the same dot is kept (it is
                    // found from both of its ends; `same` drops the second).
                    if (end == dot && via.is_empty()) || layout.links.iter().any(same) {
                        continue;
                    }
                    layout.links.push(Link {
                        ends: [dot, end],
                        via,
                    });
                    let index = usize::from(end);
                    if !placed[index] {
                        placed[index] = true;
                        next.push(end);
                    }
                }
            }
            row = next;
        }
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::super::explore::{Door, NONE};
    use super::*;

    fn segment(width: u8, doors: &[(u8, u8)], behind: [u8; 2]) -> Option<Segment> {
        let mut segment = Segment {
            width,
            length: 6,
            flags: 0,
            doors: [None; 3],
            behind,
        };
        for (slot, &(lane, target)) in segment.doors.iter_mut().zip(doors) {
            *slot = Some(Door {
                lane,
                locked: false,
                target,
            });
        }
        Some(segment)
    }

    #[test]
    fn rows_go_one_link_further_and_doors_order_left_to_right() {
        let mut known: Plan = [None; MAX_SEGMENTS];
        // Segment 0: door at lane 8 to 2, lane 1 to 1, and the exit.
        known[0] = segment(9, &[(8, 2), (1, 1), (5, EXIT)], [NONE, NONE]);
        known[2] = segment(9, &[(3, 3)], [0, NONE]);
        let layout = layout(&known);
        let place = |segment| layout.node(segment).map(|n| (n.row, n.column));
        assert_eq!(place(0), Some((0, 0)));
        assert_eq!(place(1), Some((1, 0)), "lane 1 is on the left");
        assert_eq!(place(2), Some((1, 1)));
        assert_eq!(place(3), Some((2, 0)), "known only through a door");
        assert_eq!(layout.row_sizes, [1, 2, 1]);
        assert_eq!(layout.nodes.len(), 4, "the exit is not a segment");
        assert_eq!(layout.links.len(), 3, "0-1, 0-2 and 2-3, once each");
    }

    #[test]
    fn a_corridor_chain_lies_along_one_link() {
        let mut known: Plan = [None; MAX_SEGMENTS];
        known[0] = segment(9, &[(5, 1)], [NONE, NONE]);
        known[1] = segment(1, &[(0, 2)], [0, NONE]);
        known[2] = segment(1, &[(0, 3)], [1, NONE]);
        known[3] = segment(9, &[], [2, NONE]);
        let layout = layout(&known);
        assert_eq!(layout.nodes.len(), 2, "only the rooms are dots");
        assert_eq!(layout.node(3).map(|n| n.row), Some(1));
        assert_eq!(
            layout.links,
            [Link {
                ends: [0, 3],
                via: vec![1, 2]
            }]
        );
    }

    #[test]
    fn a_corridor_loop_and_a_second_way_between_two_dots_are_kept() {
        let mut known: Plan = [None; MAX_SEGMENTS];
        // Room 0 to room 1 directly and through corridor 4; room 1 has a
        // loop through corridors 2 and 3 back to itself.
        known[0] = segment(9, &[(1, 1), (5, 4)], [NONE, NONE]);
        known[1] = segment(9, &[(1, 2)], [3, NONE]);
        known[2] = segment(1, &[(0, 3)], [1, NONE]);
        known[3] = segment(1, &[(0, 1)], [2, NONE]);
        known[4] = segment(1, &[(0, 1)], [0, NONE]);
        let layout = layout(&known);
        assert_eq!(layout.nodes.len(), 2);
        let links: Vec<_> = layout
            .links
            .iter()
            .map(|l| (l.ends, l.via.clone()))
            .collect();
        assert_eq!(
            links,
            [([0, 1], vec![]), ([0, 1], vec![4]), ([1, 1], vec![2, 3])],
            "each once"
        );
    }

    #[test]
    fn segments_not_reached_from_the_start_get_rows_of_their_own() {
        let mut known: Plan = [None; MAX_SEGMENTS];
        known[5] = segment(9, &[(1, 6)], [NONE, NONE]);
        let layout = layout(&known);
        assert_eq!(layout.node(5).map(|n| n.row), Some(0));
        assert_eq!(layout.node(6).map(|n| n.row), Some(1));
    }
}
