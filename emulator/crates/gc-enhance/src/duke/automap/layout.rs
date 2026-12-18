//! The level map's layout. The level data says which segment leads to which
//! but not where each one lies (a laid-out-to-scale trial overlapped, see
//! the design doc), so the map is a diagram: the start at the bottom, each
//! row one link further on, and within a row the segments in the order of
//! the doors that lead to them, left to right.

use super::explore::{Explored, MAX_SEGMENTS, Segment};

/// A segment's place on the map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) segment: u8,
    /// Rows from the start, 0 at the bottom.
    pub(super) row: usize,
    /// Place in its row, from the left.
    pub(super) column: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Layout {
    pub(super) nodes: Vec<Node>,
    /// Segments in each row.
    pub(super) row_sizes: Vec<usize>,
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

/// Lays out every segment Duke has seen or seen a door to.
pub(super) fn layout(explored: &Explored) -> Layout {
    let mut known = [false; MAX_SEGMENTS];
    for (index, segment) in explored.segments.iter().enumerate() {
        let Some(segment) = segment else { continue };
        known[index] = true;
        for link in segment.links() {
            if let Some(known) = known.get_mut(usize::from(link)) {
                *known = true;
            }
        }
    }
    let mut placed = [false; MAX_SEGMENTS];
    let mut layout = Layout::default();
    // Breadth first from the start (segment 0), then from any segment not
    // reached (as after loading a state from part-way through a level).
    while let Some(root) = (0..MAX_SEGMENTS).find(|&i| known[i] && !placed[i]) {
        placed[root] = true;
        let mut row = vec![root as u8];
        while !row.is_empty() {
            let row_index = layout.row_sizes.len();
            layout.row_sizes.push(row.len());
            let mut next = Vec::new();
            for (column, &segment) in row.iter().enumerate() {
                layout.nodes.push(Node {
                    segment,
                    row: row_index,
                    column,
                });
                let Some(Some(seen)) = explored.segments.get(usize::from(segment)) else {
                    continue;
                };
                for link in ordered_links(seen) {
                    let index = usize::from(link);
                    if index < MAX_SEGMENTS && !placed[index] {
                        placed[index] = true;
                        next.push(link);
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
    use super::super::explore::{Door, EXIT, NONE};
    use super::*;

    fn room(doors: &[(u8, u8)], behind: [u8; 2]) -> Option<Segment> {
        let mut segment = Segment {
            width: 9,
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
        let mut explored = Explored::default();
        // Segment 0: door at lane 8 to 2, lane 1 to 1, and the exit.
        explored.segments[0] = room(&[(8, 2), (1, 1), (5, EXIT)], [NONE, NONE]);
        explored.segments[2] = room(&[(3, 3)], [0, NONE]);
        let layout = layout(&explored);
        let place = |segment| layout.node(segment).map(|n| (n.row, n.column));
        assert_eq!(place(0), Some((0, 0)));
        assert_eq!(place(1), Some((1, 0)), "lane 1 is on the left");
        assert_eq!(place(2), Some((1, 1)));
        assert_eq!(place(3), Some((2, 0)), "seen through a door, not visited");
        assert_eq!(layout.row_sizes, [1, 2, 1]);
        assert_eq!(layout.nodes.len(), 4, "the exit is not a segment");
    }

    #[test]
    fn segments_not_reached_from_the_start_get_rows_of_their_own() {
        let mut explored = Explored::default();
        explored.segments[5] = room(&[(1, 6)], [NONE, NONE]);
        let layout = layout(&explored);
        assert_eq!(layout.node(5).map(|n| n.row), Some(0));
        assert_eq!(layout.node(6).map(|n| n.row), Some(1));
    }
}
