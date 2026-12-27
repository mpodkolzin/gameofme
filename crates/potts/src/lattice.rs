//! The wrapped grid of cell ids, its neighbourhoods, and the rule that keeps cells whole.

/// The id of a site that belongs to no cell.
pub const MEDIUM: u16 = 0;

/// A square grid whose opposite edges are joined, with one cell id per site.
///
/// Sites are numbered row by row: `site = y * width + x`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lattice {
    width: usize,
    height: usize,
    ids: Vec<u16>,
}

impl Lattice {
    /// A grid of medium. Both sides must be at least 3, so that a site's 8 neighbours are 8
    /// different sites.
    pub(crate) fn new(width: u32, height: u32) -> Lattice {
        debug_assert!(width >= 3 && height >= 3);
        let (width, height) = (width as usize, height as usize);
        Lattice {
            width,
            height,
            ids: vec![MEDIUM; width * height],
        }
    }

    /// The width in sites.
    pub fn width(&self) -> usize {
        self.width
    }

    /// The height in sites.
    pub fn height(&self) -> usize {
        self.height
    }

    /// The id at every site, row by row.
    pub fn ids(&self) -> &[u16] {
        &self.ids
    }

    /// The number of the site `(x, y)`, wrapped into the grid.
    pub fn site(&self, x: i64, y: i64) -> usize {
        let x = x.rem_euclid(self.width as i64) as usize;
        let y = y.rem_euclid(self.height as i64) as usize;
        y * self.width + x
    }

    pub(crate) fn set(&mut self, site: usize, id: u16) {
        self.ids[site] = id;
    }

    /// The 8 neighbours of a site, in order round it: up, up-right, right, down-right, down,
    /// down-left, left, up-left (`y` grows downwards). The even entries share a side with the
    /// site, and each entry shares a side with the next.
    pub fn ring(&self, site: usize) -> [usize; 8] {
        let (w, h) = (self.width, self.height);
        let x = site % w;
        let row = site - x;
        let left = if x == 0 { w - 1 } else { x - 1 };
        let right = if x + 1 == w { 0 } else { x + 1 };
        let up = if row == 0 { (h - 1) * w } else { row - w };
        let down = if row + w == h * w { 0 } else { row + w };
        [
            up + x,
            up + right,
            row + right,
            down + right,
            down + x,
            down + left,
            row + left,
            up + left,
        ]
    }

    /// The number of separate pieces of each id, joined through shared sides. Entry 0 (the
    /// medium) stays 0. Panics when an id is not below `count`.
    pub fn pieces(&self, count: usize) -> Vec<u32> {
        let mut pieces = vec![0; count];
        let mut seen = vec![false; self.ids.len()];
        let mut open = Vec::new();
        for start in 0..self.ids.len() {
            let id = self.ids[start];
            if id == MEDIUM || seen[start] {
                continue;
            }
            pieces[id as usize] += 1;
            seen[start] = true;
            open.push(start);
            while let Some(site) = open.pop() {
                for next in self.ring(site).into_iter().step_by(2) {
                    if self.ids[next] == id && !seen[next] {
                        seen[next] = true;
                        open.push(next);
                    }
                }
            }
        }
        pieces
    }
}

/// Whether the ring round a site shows that its cell stays in one piece without it.
///
/// Bit `i` of `ring` says whether entry `i` of [`Lattice::ring`] belongs to the cell. True when
/// the cell's sites that share a side with the lost one exist and are joined to each other
/// through the ring. A cell's last site has none, so it is never lost.
///
/// The test is local, so it also refuses a loss when the sites are joined only by a longer way
/// round. It never allows a loss that breaks the cell.
pub(crate) fn stays_whole(ring: u8) -> bool {
    STAYS_WHOLE[ring as usize]
}

static STAYS_WHOLE: [bool; 256] = {
    let mut table = [false; 256];
    let mut ring = 0;
    while ring < 256 {
        table[ring] = joined(ring as u8);
        ring += 1;
    }
    table
};

const fn joined(ring: u8) -> bool {
    if ring == u8::MAX {
        return true;
    }
    // Going round the ring, a group starts at each side site that is not reached from the
    // side site before it through the corner between them.
    let mut groups = 0;
    let mut side = 0;
    while side < 8 {
        let here = 1 << side;
        let before = (1u8 << ((side + 7) % 8)) | (1 << ((side + 6) % 8));
        if ring & here != 0 && ring & before != before {
            groups += 1;
        }
        side += 2;
    }
    groups == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_wraps_and_goes_round_in_order() {
        let lattice = Lattice::new(5, 4);
        let around = [
            (0, -1),
            (1, -1),
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
        ];
        for y in 0..4 {
            for x in 0..5 {
                let expected = around.map(|(dx, dy)| lattice.site(x + dx, y + dy));
                assert_eq!(lattice.ring(lattice.site(x, y)), expected, "({x}, {y})");
            }
        }
        // Written out for the corner, so the check does not rest on `site` alone.
        assert_eq!(lattice.ring(0), [15, 16, 1, 6, 5, 9, 4, 19]);
        assert_eq!(lattice.site(-1, -1), 19);
        assert_eq!(lattice.site(5, 4), 0);
    }

    /// Floods the 3x3 block without its middle, and counts the pieces that hold a site next
    /// to the middle.
    fn pieces_beside_the_middle(ring: u8) -> usize {
        const PLACES: [(i32, i32); 8] = [
            (1, 0),
            (2, 0),
            (2, 1),
            (2, 2),
            (1, 2),
            (0, 2),
            (0, 1),
            (0, 0),
        ];
        let mut left: Vec<(i32, i32)> = (0..8)
            .filter(|bit| ring & (1 << bit) != 0)
            .map(|bit| PLACES[bit])
            .collect();
        let mut pieces = 0;
        while let Some(start) = left.pop() {
            let mut piece = vec![start];
            let mut next = 0;
            while next < piece.len() {
                let (x, y) = piece[next];
                next += 1;
                let touches = |p: &(i32, i32)| (p.0 - x).abs() + (p.1 - y).abs() == 1;
                piece.extend(left.iter().copied().filter(touches));
                left.retain(|p| !touches(p));
            }
            let beside = |p: &(i32, i32)| (p.0 - 1).abs() + (p.1 - 1).abs() == 1;
            if piece.iter().any(beside) {
                pieces += 1;
            }
        }
        pieces
    }

    #[test]
    fn the_connectivity_table_matches_brute_force_for_every_ring() {
        let mut allowed = 0;
        for ring in 0..=255 {
            let expected = pieces_beside_the_middle(ring) == 1;
            assert_eq!(stays_whole(ring), expected, "ring {ring:08b}");
            allowed += usize::from(expected);
        }
        assert!((1..255).contains(&allowed), "{allowed} of 256 allowed");
    }

    #[test]
    fn the_connectivity_table_on_rings_known_by_hand() {
        assert!(!stays_whole(0b0000_0000), "the last site");
        assert!(!stays_whole(0b1010_1010), "corners only");
        assert!(stays_whole(0b0000_0001), "the end of a line");
        assert!(!stays_whole(0b0001_0001), "the middle of a line");
        assert!(!stays_whole(0b0000_0101), "a bend without its corner");
        assert!(stays_whole(0b0000_0111), "a bend with its corner");
        assert!(
            stays_whole(0b1100_0001),
            "a bend across the end of the ring"
        );
        assert!(stays_whole(0b1111_1111), "the inside");
        assert!(stays_whole(0b1111_1101), "a ring with one gap");
    }

    #[test]
    fn pieces_are_joined_through_sides_and_across_the_edges() {
        let mut lattice = Lattice::new(6, 6);
        // Cell 1 crosses an edge, cell 2 is two sites that meet at a corner only.
        for (x, y, id) in [(0, 0, 1), (5, 0, 1), (0, 5, 1), (2, 2, 2), (3, 3, 2)] {
            let site = lattice.site(x, y);
            lattice.set(site, id);
        }
        assert_eq!(lattice.pieces(4), [0, 1, 2, 0]);
    }
}
