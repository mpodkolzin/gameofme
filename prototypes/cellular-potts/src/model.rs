//! The model itself: seeding, the energy of a copy, Act, and the step.

use crate::lattice::stays_whole;
use crate::math::mix;
use crate::params::{MAX_SIDE, MIN_SIDE};
use crate::{Kind, Lattice, LnTable, MEDIUM, PottsError, PottsParams, Rng, Setup, exp_neg};

/// The radius of a cell that starts alone.
const LONE_RADIUS: i64 = 12;
/// The radius of each cell when several start together.
const CROWD_RADIUS: i64 = 9;
/// The most that a cell of a crowd starts away from its place, along each axis.
const JITTER: i64 = 4;
/// The least distance between the places of a crowd along an axis. Two discs that both
/// moved the whole jitter towards each other still have a site of medium between them.
const PITCH: u32 = (2 * CROWD_RADIUS + 2 + 2 * JITTER) as u32;
/// How many times the largest target area goes into the square of the grid's shorter side.
/// See [`Potts::new`].
const SIDE_SQUARES_PER_AREA: i64 = 16;

/// A running model.
///
/// Cells have the ids `1..=cell_count()`, and id 0 is the medium. A cell never loses its last
/// site and never breaks into pieces that are not joined through shared sides.
#[derive(Debug, Clone)]
pub struct Potts {
    params: PottsParams,
    lattice: Lattice,
    /// Per site, the step at which its activity reaches 0.
    expiry: Vec<u64>,
    /// Per id, its row in `params.adhesion`: 0 for the medium, else its kind plus 1.
    rows: Vec<usize>,
    /// Per id, the number of sites. The medium's entry stays 0.
    areas: Vec<i64>,
    /// Per id, the pairs of a site inside and one of its 8 neighbours outside. The medium's
    /// entry stays 0.
    perimeters: Vec<i64>,
    ln: LnTable,
    rng: Rng,
    step: u64,
    accepted: u64,
    refused: u64,
}

impl Potts {
    /// Builds a model at step 0. A single cell starts as a disc of radius 12 in the centre.
    /// Several start as discs of radius 9 on a jittered grid, and grow from there.
    ///
    /// Reports the first problem found: in the parameters
    /// ([`validate`](PottsParams::validate)), the width, the height, the target areas against
    /// the grid, then the cells.
    ///
    /// A target area may be at most a sixteenth of the square of the grid's shorter side.
    /// A disc of that area is 0.28 of the side across, so a cell has to stretch to 3.5 times
    /// that length before it can reach round the grid and touch itself. The bound is on the
    /// target only: a cell with little or no `area_strength` may outgrow it.
    pub fn new(params: PottsParams, setup: &Setup) -> Result<Potts, PottsError> {
        params.validate()?;
        for (field, value) in [("width", setup.width), ("height", setup.height)] {
            if !(MIN_SIDE..=MAX_SIDE).contains(&value) {
                return Err(PottsError::InvalidSide { field, value });
            }
        }
        let shorter = i64::from(setup.width.min(setup.height));
        let max = shorter * shorter / SIDE_SQUARES_PER_AREA;
        for (kind, &Kind { target_area, .. }) in params.kinds.iter().enumerate() {
            if target_area > max {
                return Err(PottsError::TargetAreaTooLarge {
                    kind,
                    value: target_area,
                    max,
                });
            }
        }
        if setup.cells.is_empty() {
            return Err(PottsError::NoCells);
        }
        let kinds = params.kinds.len();
        for (cell, &kind) in setup.cells.iter().enumerate() {
            if usize::from(kind) >= kinds {
                return Err(PottsError::CellKindOutOfRange { cell, kind, kinds });
            }
        }

        let mut rng = Rng::new(setup.seed);
        let mut lattice = Lattice::new(setup.width, setup.height);
        if setup.cells.len() == 1 {
            let centre = (i64::from(setup.width / 2), i64::from(setup.height / 2));
            fill_disc(&mut lattice, centre, LONE_RADIUS, 1);
        } else {
            seed_crowd(&mut lattice, setup, &mut rng)?;
        }
        Ok(Potts::from_lattice(params, lattice, &setup.cells, rng))
    }

    /// Builds a model around a filled lattice whose ids are at most `cells.len()`.
    fn from_lattice(params: PottsParams, lattice: Lattice, cells: &[u16], rng: Rng) -> Potts {
        let mut rows = vec![0];
        rows.extend(cells.iter().map(|&kind| usize::from(kind) + 1));
        let (areas, perimeters) = recount(&lattice, rows.len());
        let longest = params.kinds.iter().map(|kind| kind.act_max).max();
        Potts {
            expiry: vec![0; lattice.ids().len()],
            ln: LnTable::new(longest.unwrap_or(0)),
            params,
            lattice,
            rows,
            areas,
            perimeters,
            rng,
            step: 0,
            accepted: 0,
            refused: 0,
        }
    }

    /// Advances by one step: as many copy attempts as there are sites.
    pub fn step(&mut self) {
        for _ in 0..self.lattice.ids().len() {
            self.attempt();
        }
        self.step += 1;
    }

    /// One attempt to copy the id of a random site into a random site beside it. Returns the
    /// change of `energy()` when the copy was made.
    fn attempt(&mut self) -> Option<i64> {
        let (from, to) = self.pick();
        self.try_copy(from, to)
    }

    /// A random site and a random one of the four sites that share a side with it.
    fn pick(&mut self) -> (usize, usize) {
        // One draw picks one of the four sides of one of the sites.
        let sides = 4 * self.lattice.ids().len() as u64;
        let pick = self.rng.next_below(sides);
        let from = (pick / 4) as usize;
        (from, self.lattice.ring(from)[2 * (pick % 4) as usize])
    }

    /// Copies the id of `from` into `to`, a site beside it, if the energy, the chance and the
    /// tearing rule allow it. Returns the change of `energy()` when the copy was made.
    fn try_copy(&mut self, from: usize, to: usize) -> Option<i64> {
        let gainer = self.lattice.ids()[from];
        let loser = self.lattice.ids()[to];
        if gainer == loser {
            return None;
        }

        let ring = self.lattice.ring(to);
        let change = self.energy_change(gainer, loser, &ring);
        let biased = change as f64 - self.act_bias(from, to);
        if biased >= 0.0 && self.rng.next_f64() >= exp_neg(biased / self.params.temperature) {
            return None;
        }
        // Tested last, so that `refused` counts only copies that would have been made.
        if loser != MEDIUM && !stays_whole(self.membership(loser, &ring)) {
            self.refused += 1;
            return None;
        }
        self.copy(gainer, loser, to, &ring);
        self.accepted += 1;
        Some(change)
    }

    /// The change of `energy()` if `gainer` took a site of `loser` with the neighbours `ring`.
    fn energy_change(&self, gainer: u16, loser: u16, ring: &[usize; 8]) -> i64 {
        let mut change = 0;
        for &site in ring {
            let id = self.lattice.ids()[site];
            change += self.pair_energy(gainer, id) - self.pair_energy(loser, id);
        }
        for (id, area_change, perimeter_change) in self.count_changes(gainer, loser, ring) {
            if id == MEDIUM {
                continue;
            }
            let kind = &self.params.kinds[self.rows[id as usize] - 1];
            let area = self.areas[id as usize] - kind.target_area;
            let perimeter = self.perimeters[id as usize] - kind.target_perimeter;
            // (x + d)^2 - x^2 = d (2x + d)
            change += kind.area_strength * area_change * (2 * area + area_change);
            change +=
                kind.perimeter_strength * perimeter_change * (2 * perimeter + perimeter_change);
        }
        change
    }

    /// The `(id, area change, perimeter change)` of both sides of a copy.
    fn count_changes(&self, gainer: u16, loser: u16, ring: &[usize; 8]) -> [(u16, i64, i64); 2] {
        // A site with n neighbours in its cell has 8 - n pairs of its own that cross the
        // border, and is the inside end of n pairs that would cross it if the site left.
        let inside = |id| i64::from(self.membership(id, ring).count_ones());
        [
            (gainer, 1, 8 - 2 * inside(gainer)),
            (loser, -1, 2 * inside(loser) - 8),
        ]
    }

    /// Bit `i` is set when `ring[i]` belongs to `id`.
    fn membership(&self, id: u16, ring: &[usize; 8]) -> u8 {
        ring.iter().enumerate().fold(0, |bits, (i, &site)| {
            bits | (u8::from(self.lattice.ids()[site] == id) << i)
        })
    }

    /// The adhesion of one pair of neighbouring sites with these ids.
    fn pair_energy(&self, a: u16, b: u16) -> i64 {
        if a == b {
            return 0;
        }
        let size = self.params.kinds.len() + 1;
        self.params.adhesion[self.rows[a as usize] * size + self.rows[b as usize]]
    }

    /// What Act takes off the energy change of copying `from` into `to`:
    /// `act_strength / act_max * (mean activity round from - mean activity round to)`, with
    /// the values of the cell that gains the site, or of the loser when the medium gains it.
    fn act_bias(&self, from: usize, to: usize) -> f64 {
        let ids = self.lattice.ids();
        let cell = if ids[from] == MEDIUM {
            ids[to]
        } else {
            ids[from]
        };
        let kind = &self.params.kinds[self.rows[cell as usize] - 1];
        if kind.act_strength == 0.0 {
            return 0.0;
        }
        let difference = self.mean_activity(from) - self.mean_activity(to);
        kind.act_strength / f64::from(kind.act_max) * difference
    }

    /// The geometric mean of the activities of a site and those of its 8 neighbours that are
    /// in the same cell. 0 when any of them is 0, and for the medium.
    pub(crate) fn mean_activity(&self, site: usize) -> f64 {
        let ids = self.lattice.ids();
        let own = self.activity(site);
        if own == 0 {
            return 0.0;
        }
        let mut sum = self.ln.ln(own);
        let mut count = 1.0;
        for other in self.lattice.ring(site) {
            if ids[other] == ids[site] {
                let activity = self.activity(other);
                if activity == 0 {
                    return 0.0;
                }
                sum += self.ln.ln(activity);
                count += 1.0;
            }
        }
        // `exp_neg` takes no positive exponents, so measure down from the highest activity.
        let max = self.params.kinds[self.rows[ids[site] as usize] - 1].act_max;
        f64::from(max) * exp_neg(self.ln.ln(max) - sum / count)
    }

    fn copy(&mut self, gainer: u16, loser: u16, to: usize, ring: &[usize; 8]) {
        for (id, area_change, perimeter_change) in self.count_changes(gainer, loser, ring) {
            if id != MEDIUM {
                self.areas[id as usize] += area_change;
                self.perimeters[id as usize] += perimeter_change;
            }
        }
        self.lattice.set(to, gainer);
        self.expiry[to] = if gainer == MEDIUM {
            0
        } else {
            let kind = &self.params.kinds[self.rows[gainer as usize] - 1];
            self.step + u64::from(kind.act_max)
        };
    }

    /// The energy `H`, computed from the grid alone: adhesion over every pair of neighbouring
    /// sites in different cells, plus the area and perimeter penalties. Act is not part of it.
    /// Visits every site.
    pub fn energy(&self) -> i64 {
        let ids = self.lattice.ids();
        let mut energy = 0;
        for site in 0..ids.len() {
            // Half of the ring, so that each pair counts once.
            for &other in &self.lattice.ring(site)[..4] {
                energy += self.pair_energy(ids[site], ids[other]);
            }
        }
        let (areas, perimeters) = recount(&self.lattice, self.rows.len());
        for id in 1..self.rows.len() {
            let kind = &self.params.kinds[self.rows[id] - 1];
            let area = areas[id] - kind.target_area;
            let perimeter = perimeters[id] - kind.target_perimeter;
            energy += kind.area_strength * area * area;
            energy += kind.perimeter_strength * perimeter * perimeter;
        }
        energy
    }

    /// A fingerprint of the state: the step count, the generator, and the id and activity of
    /// every site. The same on every target.
    pub fn state_hash(&self) -> u64 {
        let mut hash = mix(self.step);
        hash = mix(hash ^ self.rng.state());
        for (site, &id) in self.lattice.ids().iter().enumerate() {
            // An activity is at most 10,000, so the two never overlap.
            let word = u64::from(id) << 32 | u64::from(self.activity(site));
            hash = mix(hash.rotate_left(5) ^ word);
        }
        hash
    }

    /// The parameters.
    pub fn params(&self) -> &PottsParams {
        &self.params
    }

    /// The grid of cell ids.
    pub fn lattice(&self) -> &Lattice {
        &self.lattice
    }

    /// The number of cells. Their ids are `1..=cell_count()`.
    pub fn cell_count(&self) -> usize {
        self.rows.len() - 1
    }

    /// The kind of a cell, as an index into `params().kinds`. `None` for the medium and for
    /// an id that no cell has.
    pub fn kind(&self, id: u16) -> Option<usize> {
        self.rows.get(id as usize)?.checked_sub(1)
    }

    /// The number of sites of each id. Entry 0 (the medium) is always 0.
    pub fn areas(&self) -> &[i64] {
        &self.areas
    }

    /// The perimeter of each id: the pairs of a site inside and one of its 8 neighbours
    /// outside. Entry 0 (the medium) is always 0.
    pub fn perimeters(&self) -> &[i64] {
        &self.perimeters
    }

    /// The activity of a site: its cell's `act_max` when just taken, 1 less after each step,
    /// down to 0. Always 0 in the medium. Panics when `site` is outside the grid.
    pub fn activity(&self, site: usize) -> u32 {
        // At most `act_max`, so it fits.
        self.expiry[site].saturating_sub(self.step) as u32
    }

    /// The number of steps taken.
    pub fn step_count(&self) -> u64 {
        self.step
    }

    /// The number of copies made since the start.
    pub fn accepted(&self) -> u64 {
        self.accepted
    }

    /// The number of copies since the start that the energy allowed, but that the tearing rule
    /// refused. The rule looks only at the 8 sites round the lost one: it refuses every copy
    /// that would break a cell or take its last site, and also some that would do neither.
    pub fn refused(&self) -> u64 {
        self.refused
    }
}

/// Counts the area and perimeter of each id below `count` from the grid.
fn recount(lattice: &Lattice, count: usize) -> (Vec<i64>, Vec<i64>) {
    let ids = lattice.ids();
    let mut areas = vec![0; count];
    let mut perimeters = vec![0; count];
    for (site, &id) in ids.iter().enumerate() {
        if id != MEDIUM {
            areas[id as usize] += 1;
            let outside = lattice.ring(site).iter().filter(|&&s| ids[s] != id).count();
            perimeters[id as usize] += outside as i64;
        }
    }
    (areas, perimeters)
}

fn fill_disc(lattice: &mut Lattice, centre: (i64, i64), radius: i64, id: u16) {
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy <= radius * radius {
                let site = lattice.site(centre.0 + dx, centre.1 + dy);
                lattice.set(site, id);
            }
        }
    }
}

/// Puts the cells on an even grid of places, row by row, each moved by a random jitter.
fn seed_crowd(lattice: &mut Lattice, setup: &Setup, rng: &mut Rng) -> Result<(), PottsError> {
    let cells = setup.cells.len();
    let (width, height) = (setup.width as usize, setup.height as usize);
    let (most_columns, most_rows) = (width / PITCH as usize, height / PITCH as usize);
    // The layout with the widest gaps; the fewest columns when several are equal.
    let mut best: Option<(usize, usize)> = None;
    for columns in 1..=most_columns {
        let rows = cells.div_ceil(columns);
        let gap = |(columns, rows): (usize, usize)| (width / columns).min(height / rows);
        if rows <= most_rows && best.is_none_or(|b| gap((columns, rows)) > gap(b)) {
            best = Some((columns, rows));
        }
    }
    let Some((columns, rows)) = best else {
        return Err(PottsError::TooManyCells {
            cells,
            capacity: most_columns * most_rows,
        });
    };
    let mut jitter = || rng.next_below(2 * JITTER as u64 + 1) as i64 - JITTER;
    for cell in 0..cells {
        let (column, row) = (cell % columns, cell / columns);
        let x = ((2 * column + 1) * width / (2 * columns)) as i64 + jitter();
        let y = ((2 * row + 1) * height / (2 * rows)) as i64 + jitter();
        // The grid has room for far fewer cells than there are ids.
        fill_disc(lattice, (x, y), CROWD_RADIUS, (cell + 1) as u16);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two kinds that differ in every value.
    fn two_kinds(target_area: i64) -> PottsParams {
        PottsParams {
            temperature: 20.0,
            kinds: vec![
                Kind {
                    target_area,
                    target_perimeter: 480,
                    ..Kind::default()
                },
                Kind {
                    target_area: target_area - 60,
                    area_strength: 30,
                    target_perimeter: 420,
                    perimeter_strength: 3,
                    act_strength: 120.0,
                    act_max: 35,
                },
            ],
            adhesion: vec![0, 20, 35, 20, 100, 70, 35, 70, 90],
        }
    }

    /// 16 cells of two kinds whose targets nearly fill the grid.
    fn crowd(seed: u64) -> Potts {
        let setup = Setup {
            width: 128,
            height: 128,
            cells: (0..16).map(|i| i % 2).collect(),
            seed,
        };
        Potts::new(two_kinds(980), &setup).unwrap()
    }

    fn lone(seed: u64) -> Potts {
        let setup = Setup {
            width: 200,
            height: 200,
            cells: vec![0],
            seed,
        };
        Potts::new(PottsParams::default(), &setup).unwrap()
    }

    fn assert_counts_match(potts: &Potts) {
        let (areas, perimeters) = recount(&potts.lattice, potts.rows.len());
        assert_eq!(potts.areas, areas);
        assert_eq!(potts.perimeters, perimeters);
    }

    fn assert_whole(potts: &Potts) {
        let mut expected = vec![1; potts.cell_count() + 1];
        expected[0] = 0;
        assert_eq!(potts.lattice.pieces(expected.len()), expected);
    }

    /// Whether some cell lies on both sides of the left and right edge, and some cell on both
    /// sides of the top and bottom edge.
    fn crosses_both_edges(potts: &Potts) -> bool {
        let id = |x: usize, y: usize| potts.lattice.ids()[potts.lattice.site(x as i64, y as i64)];
        let (w, h) = (potts.lattice.width(), potts.lattice.height());
        let sideways = (0..h).any(|y| id(0, y) != MEDIUM && id(0, y) == id(w - 1, y));
        let upwards = (0..w).any(|x| id(x, 0) != MEDIUM && id(x, 0) == id(x, h - 1));
        sideways && upwards
    }

    #[test]
    fn the_energy_of_shapes_counted_by_hand() {
        let params = two_kinds(980);
        let build = |sites: &[(i64, i64, u16)]| {
            let mut lattice = Lattice::new(128, 128);
            for &(x, y, id) in sites {
                let site = lattice.site(x, y);
                lattice.set(site, id);
            }
            Potts::from_lattice(params.clone(), lattice, &[0, 1], Rng::new(1))
        };
        let penalty = |area: i64, perimeter: i64, id: usize| {
            let kind = &params.kinds[id - 1];
            kind.area_strength * (area - kind.target_area).pow(2)
                + kind.perimeter_strength * (perimeter - kind.target_perimeter).pow(2)
        };

        // One site has 8 neighbours. The other cell is absent, but still pays its penalties.
        let one = build(&[(0, 0, 1)]);
        assert_eq!(one.energy(), 8 * 20 + penalty(1, 8, 1) + penalty(0, 0, 2));

        // Each site of a 2x2 block has 5 neighbours outside it. The block lies on a corner.
        let block = build(&[(0, 0, 2), (127, 0, 2), (0, 127, 2), (127, 127, 2)]);
        assert_eq!(block.areas(), [0, 0, 4]);
        assert_eq!(block.perimeters(), [0, 0, 20]);
        assert_eq!(
            block.energy(),
            20 * 35 + penalty(0, 0, 1) + penalty(4, 20, 2)
        );

        // Two cells that touch: 7 pairs with the medium each, and one shared pair that counts
        // once in the adhesion and once in each perimeter. A corner is enough to touch.
        for (x, y) in [(6, 5), (6, 6), (5, 6), (4, 6)] {
            let two = build(&[(5, 5, 1), (x, y, 2)]);
            assert_eq!(
                two.energy(),
                7 * 20 + 7 * 35 + 70 + penalty(1, 8, 1) + penalty(1, 8, 2),
                "neighbour at ({x}, {y})"
            );
        }
    }

    #[test]
    fn the_energy_change_of_every_copy_equals_a_full_recomputation() {
        let mut potts = crowd(5);
        // Let the cells grow until they press on each other.
        for _ in 0..60 {
            potts.step();
        }
        let mut energy = potts.energy();
        // Copies into the medium, by the medium, between kinds, and within a kind.
        let mut seen = [0u32; 4];
        for _ in 0..40 {
            for _ in 0..potts.lattice.ids().len() {
                let before = potts.lattice.clone();
                let Some(change) = potts.attempt() else {
                    continue;
                };
                let after = potts.energy();
                assert_eq!(change, after - energy);
                energy = after;

                let mut changed = (0..before.ids().len())
                    .filter(|&site| before.ids()[site] != potts.lattice.ids()[site]);
                let site = changed.next().unwrap();
                assert_eq!(changed.next(), None);
                let (loser, gainer) = (before.ids()[site], potts.lattice.ids()[site]);
                let class = match (potts.kind(gainer), potts.kind(loser)) {
                    (_, None) => 0,
                    (None, _) => 1,
                    (a, b) if a != b => 2,
                    _ => 3,
                };
                seen[class] += 1;
            }
            potts.step += 1;
        }
        assert!(seen.iter().sum::<u32>() >= 2_000, "{seen:?}");
        assert!(seen.iter().all(|&count| count >= 50), "{seen:?}");
        assert_counts_match(&potts);
    }

    #[test]
    fn stored_areas_and_perimeters_equal_a_recount() {
        let mut potts = crowd(6);
        assert_counts_match(&potts);
        for _ in 0..100 {
            potts.step();
            assert_counts_match(&potts);
        }
        assert!(potts.accepted() > 10_000, "{}", potts.accepted());
    }

    #[test]
    fn mean_activity_equals_a_literal_product_and_root() {
        let mut potts = crowd(7);
        for _ in 0..60 {
            potts.step();
        }
        let ids = potts.lattice.ids();
        let literal = |site: usize| {
            if ids[site] == MEDIUM {
                return 0.0;
            }
            let mut product = f64::from(potts.activity(site));
            let mut count = 1.0;
            for other in potts.lattice.ring(site) {
                if ids[other] == ids[site] {
                    product *= f64::from(potts.activity(other));
                    count += 1.0;
                }
            }
            product.powf(1.0 / count)
        };
        let mut active = 0;
        let mut pairs = 0;
        for site in 0..ids.len() {
            let ours = potts.mean_activity(site);
            assert!((ours - literal(site)).abs() < 1e-9, "site {site}: {ours}");
            active += usize::from(ours > 0.0);

            for to in potts.lattice.ring(site).into_iter().step_by(2) {
                if ids[to] == ids[site] {
                    continue;
                }
                // Cells with an odd id are of the first kind.
                let cell = if ids[site] == MEDIUM {
                    ids[to]
                } else {
                    ids[site]
                };
                let scale = if cell % 2 == 1 {
                    200.0 / 20.0
                } else {
                    120.0 / 35.0
                };
                let bias = scale * (literal(site) - literal(to));
                assert!((potts.act_bias(site, to) - bias).abs() < 1e-7);
                pairs += usize::from(bias != 0.0);
            }
        }
        assert!(
            active > 500 && pairs > 500,
            "{active} active, {pairs} pairs"
        );
    }

    #[test]
    fn picks_are_even_over_all_sites_and_directions() {
        let mut potts = crowd(1);
        let pairs = 4 * potts.lattice.ids().len();
        let mut counts = vec![0u32; pairs];
        let per_pair = 20;
        for _ in 0..per_pair * pairs {
            let (from, to) = potts.pick();
            let sides = potts.lattice.ring(from).into_iter().step_by(2);
            let direction = sides.into_iter().position(|side| side == to);
            counts[4 * from + direction.expect("a site beside `from`")] += 1;
        }
        // Chi-squared: its mean is the degrees of freedom, its variance twice that.
        let expected = per_pair as f64;
        let distance = |count: f64, expected: f64| (count - expected).powi(2) / expected;
        let chi: f64 = counts
            .iter()
            .map(|&count| distance(f64::from(count), expected))
            .sum();
        let freedom = (pairs - 1) as f64;
        assert!(
            (chi - freedom).abs() < 4.0 * (2.0 * freedom).sqrt(),
            "{chi}"
        );
        // A small lean towards one direction would drown in the sum above.
        let chi: f64 = (0..4)
            .map(|direction| {
                let count: u32 = counts.iter().skip(direction).step_by(4).sum();
                distance(f64::from(count), expected * pairs as f64 / 4.0)
            })
            .sum();
        assert!(chi < 16.3, "{chi}: 1 in 1,000 at 3 degrees of freedom");
    }

    #[test]
    fn a_step_makes_as_many_attempts_as_there_are_sites() {
        // In a grid of medium alone, each attempt makes one draw and no more.
        let lattice = Lattice::new(131, 128);
        let mut potts = Potts::from_lattice(PottsParams::default(), lattice, &[], Rng::new(1));
        let mut expected = Rng::new(1);
        for _ in 0..131 * 128 {
            expected.next_u64();
        }
        potts.step();
        assert_eq!(potts.rng, expected);
    }

    /// The share of `trials` tries of one copy, each with its own generator state, that made it.
    fn acceptance(fixed: &Potts, from: usize, to: usize, trials: u32) -> f64 {
        let mut seeds = Rng::new(77);
        let mut potts = fixed.clone();
        let mut made = 0;
        for _ in 0..trials {
            potts.rng = Rng::new(seeds.next_u64());
            if potts.try_copy(from, to).is_some() {
                made += 1;
                potts = fixed.clone();
            }
        }
        f64::from(made) / f64::from(trials)
    }

    /// A copy whose acceptance is measured, and what the rule says of it.
    struct Case {
        from: usize,
        to: usize,
        change: f64,
        bias: f64,
        chance: f64,
    }

    /// The copies of this state that the tearing rule allows and that the energy makes neither
    /// nearly sure nor nearly impossible.
    fn uncertain_copies(potts: &Potts) -> Vec<Case> {
        let ids = potts.lattice.ids();
        let mut cases = Vec::new();
        for from in 0..ids.len() {
            for to in potts.lattice.ring(from).into_iter().step_by(2) {
                let (gainer, loser) = (ids[from], ids[to]);
                let ring = potts.lattice.ring(to);
                let torn = loser != MEDIUM && !stays_whole(potts.membership(loser, &ring));
                if gainer == loser || torn {
                    continue;
                }
                let change = potts.energy_change(gainer, loser, &ring) as f64;
                let bias = potts.act_bias(from, to);
                let chance = (-(change - bias) / potts.params.temperature).exp();
                if (0.15..0.85).contains(&chance) {
                    cases.push(Case {
                        from,
                        to,
                        change,
                        bias,
                        chance,
                    });
                }
            }
        }
        cases
    }

    #[test]
    fn uphill_copies_are_accepted_as_often_as_the_rule_says() {
        const TRIALS: u32 = 5_000;
        const EACH: usize = 4;
        // Copies that Act leaves alone, that it helps, and that it hinders.
        let class = |case: &Case| match case.bias {
            0.0 => 0,
            bias if bias > 0.0 => 1,
            _ => 2,
        };
        for (act_strength, wanted) in [(0.0, [EACH, 0, 0]), (200.0, [EACH; 3])] {
            let mut params = PottsParams::default();
            params.kinds[0].act_strength = act_strength;
            let mut potts = Potts::new(params, &crate::standard_setup(1, 1)).unwrap();
            let mut tested = [0; 3];
            // One state offers few such copies, so take one of each class from many states.
            for _ in 0..1_000 {
                potts.step();
                let cases = uncertain_copies(&potts);
                for index in 0..3 {
                    // Leave out copies for which Act missing or turned round shows too little.
                    let clear = |case: &&Case| {
                        let wrong = [case.change, case.change + case.bias];
                        class(case) == 0
                            || wrong.iter().all(|cost| {
                                ((-cost / 20.0).exp().min(1.0) - case.chance).abs() > 0.1
                            })
                    };
                    let found = cases.iter().find(|c| class(c) == index && clear(c));
                    let Some(case) = found.filter(|_| tested[index] < wanted[index]) else {
                        continue;
                    };
                    let mut after = potts.clone();
                    after.lattice.set(case.to, potts.lattice.ids()[case.from]);
                    assert_eq!(case.change, (after.energy() - potts.energy()) as f64);

                    let measured = acceptance(&potts, case.from, case.to, TRIALS);
                    let deviation = (case.chance * (1.0 - case.chance) / f64::from(TRIALS)).sqrt();
                    assert!(
                        (measured - case.chance).abs() < 4.0 * deviation,
                        "Act {act_strength}, change {}, bias {}: {measured} against {}",
                        case.change,
                        case.bias,
                        case.chance
                    );
                    tested[index] += 1;
                }
                if tested == wanted {
                    break;
                }
            }
            assert_eq!(tested, wanted, "Act {act_strength}");
        }
    }

    #[test]
    fn a_site_just_taken_is_active_and_fades_by_one_per_step() {
        let mut potts = lone(1);
        assert!((0..40_000).all(|site| potts.activity(site) == 0));
        let taken = loop {
            let before = potts.lattice.clone();
            if potts.attempt().is_some() {
                let changed = |&site: &usize| before.ids()[site] != potts.lattice.ids()[site];
                let site = (0..40_000).find(changed).unwrap();
                if potts.lattice.ids()[site] == 1 {
                    break site;
                }
            }
        };
        // Hold the grid still and let only the time pass.
        for expected in (0..=20).rev().chain([0, 0]) {
            assert_eq!(potts.activity(taken), expected);
            potts.step += 1;
        }
    }

    #[test]
    fn act_favours_copies_out_of_an_active_region() {
        let mut potts = lone(1);
        // The right half of the disc has just moved.
        for y in 0..200 {
            for x in 100..200 {
                let site = potts.lattice.site(x, y);
                if potts.lattice.ids()[site] == 1 {
                    potts.expiry[site] = 20;
                }
            }
        }
        let site = |x| potts.lattice.site(x, 100);
        assert_eq!(potts.lattice.ids()[site(112)], 1);
        assert_eq!(potts.lattice.ids()[site(113)], MEDIUM);
        // Growing at the active end gains the whole strength, shrinking there costs it.
        assert!((potts.act_bias(site(112), site(113)) - 200.0).abs() < 1e-9);
        assert!((potts.act_bias(site(113), site(112)) + 200.0).abs() < 1e-9);
        // Nothing at the resting end.
        assert_eq!(potts.act_bias(site(88), site(87)), 0.0);
    }

    #[test]
    fn every_cell_stays_in_one_piece() {
        let mut potts = crowd(8);
        assert_whole(&potts);
        let mut crossed = false;
        for _ in 0..200 {
            potts.step();
            assert_whole(&potts);
            crossed |= crosses_both_edges(&potts);
        }
        assert!(crossed, "no cell crossed the edges");
        assert!(potts.areas()[1..].iter().all(|&area| area > 0));
    }

    #[test]
    fn cells_stay_whole_when_the_energy_would_tear_them() {
        // Hot, with cells that shrink and have no wish for a smooth border: many copies would
        // tear a cell or take its last site.
        let mut params = two_kinds(980);
        params.temperature = 2_000.0;
        for kind in &mut params.kinds {
            kind.target_area = 1;
            kind.perimeter_strength = 0;
        }
        let setup = Setup {
            width: 128,
            height: 128,
            cells: (0..16).map(|i| i % 2).collect(),
            seed: 9,
        };
        let mut potts = Potts::new(params, &setup).unwrap();
        let mut smallest = i64::MAX;
        for _ in 0..200 {
            potts.step();
            assert_whole(&potts);
            smallest = smallest.min(*potts.areas()[1..].iter().min().unwrap());
        }
        assert_counts_match(&potts);
        assert_eq!(smallest, 1, "no cell came down to its last site");
        assert!(potts.refused() > 1_000, "{} refused", potts.refused());
    }

    #[test]
    fn the_same_seed_gives_the_same_state() {
        let run = |seed| {
            let mut potts = crowd(seed);
            for _ in 0..50 {
                potts.step();
            }
            potts
        };
        let (a, b) = (run(1), run(1));
        assert_eq!(a.lattice, b.lattice);
        assert_eq!(a.expiry, b.expiry);
        assert_eq!(a.state_hash(), b.state_hash());
        assert_ne!(a.state_hash(), run(2).state_hash());
    }

    #[test]
    fn the_state_hash_sees_every_part_of_the_state() {
        let potts = lone(1);
        let hash = potts.state_hash();
        let mut other = potts.clone();
        other.step += 1;
        assert_ne!(other.state_hash(), hash);
        let mut other = potts.clone();
        other.rng.next_u64();
        assert_ne!(other.state_hash(), hash);
        let mut other = potts.clone();
        other.lattice.set(0, 1);
        assert_ne!(other.state_hash(), hash);
        let mut other = potts.clone();
        other.expiry[39_999] = 1;
        assert_ne!(other.state_hash(), hash);
    }

    #[test]
    fn the_state_after_200_steps_is_pinned() {
        // Recorded from this code. It changes with any change to the draws, the arithmetic or
        // the seeding, and must be the same on every target.
        let mut one = lone(1);
        let mut many = crowd(1);
        for _ in 0..200 {
            one.step();
            many.step();
        }
        assert_eq!(
            (one.state_hash(), many.state_hash()),
            (0xff89_ee87_c333_f72f, 0x476d_925d_18ee_1bad),
            "{:#x} {:#x}",
            one.state_hash(),
            many.state_hash()
        );
    }

    #[test]
    fn a_lone_cell_starts_as_a_disc_in_the_centre() {
        let potts = lone(1);
        // The number of whole points within 12 of the origin.
        assert_eq!(potts.areas(), [0, 441]);
        let ids = potts.lattice.ids();
        let on = |x, y| ids[potts.lattice.site(x, y)] == 1;
        assert!(on(100, 100) && on(88, 100) && on(112, 100) && on(100, 88) && on(100, 112));
        assert!(!on(87, 100) && !on(113, 100) && !on(100, 87) && !on(100, 113));
        assert_eq!((potts.cell_count(), potts.kind(1)), (1, Some(0)));
        assert_eq!((potts.kind(0), potts.kind(2)), (None, None));
    }

    #[test]
    fn a_crowd_starts_with_no_two_cells_touching() {
        // Also the tightest grids, where the places are exactly `PITCH` apart.
        for (width, height, cells) in [
            (256, 256, 50),
            (140, 140, 25),
            (128, 200, 28),
            (168, 168, 2),
        ] {
            for seed in 0..40 {
                let setup = Setup {
                    width,
                    height,
                    cells: vec![0; cells],
                    seed,
                };
                let potts = Potts::new(PottsParams::default(), &setup).unwrap();
                assert_eq!(potts.cell_count(), cells);
                // The number of whole points within 9 of the origin.
                assert!(potts.areas()[1..].iter().all(|&area| area == 253));
                let ids = potts.lattice.ids();
                for (site, &id) in ids.iter().enumerate() {
                    let apart = |s: &usize| ids[*s] == MEDIUM || ids[*s] == id;
                    assert!(id == MEDIUM || potts.lattice.ring(site).iter().all(apart));
                }
            }
        }
    }

    #[test]
    fn a_bad_setup_is_refused_by_name() {
        let good = Setup {
            width: 128,
            height: 128,
            cells: vec![0; 16],
            seed: 1,
        };
        let refuse = |edit: fn(&mut Setup)| {
            let mut setup = good.clone();
            edit(&mut setup);
            Potts::new(PottsParams::default(), &setup)
                .unwrap_err()
                .to_string()
        };
        assert!(Potts::new(PottsParams::default(), &good).is_ok());
        assert!(refuse(|s| s.width = 127).starts_with("width"));
        assert!(refuse(|s| s.width = u32::MAX).starts_with("width"));
        assert!(refuse(|s| s.height = 0).starts_with("height"));
        assert!(refuse(|s| s.height = 2_049).starts_with("height"));
        assert!(refuse(|s| s.cells.clear()).starts_with("cells"));
        assert!(refuse(|s| s.cells[3] = 1).starts_with("cells[3]"));
        assert!(refuse(|s| s.cells[3] = u16::MAX).starts_with("cells[3]"));
        assert_eq!(
            refuse(|s| s.cells = vec![0; 17]),
            "cells holds 17 cells, but this grid has room for 16"
        );
        assert!(refuse(|s| s.cells = vec![0; 100_000]).starts_with("cells holds"));
        // Five places along a side need 140 sites, so 139 still has room for only four.
        let text = refuse(|s| {
            (s.width, s.height) = (139, 139);
            s.cells = vec![0; 17];
        });
        assert!(text.ends_with("has room for 16"), "{text}");

        let params = PottsParams {
            temperature: f64::NAN,
            ..PottsParams::default()
        };
        let error = Potts::new(params, &good).unwrap_err();
        assert!(matches!(error, PottsError::InvalidTemperature { .. }));
    }

    #[test]
    fn a_target_area_that_does_not_fit_the_grid_is_refused_by_name() {
        let build = |width, height, areas: [i64; 2]| {
            let mut params = two_kinds(500);
            for (kind, area) in params.kinds.iter_mut().zip(areas) {
                kind.target_area = area;
            }
            let setup = Setup {
                width,
                height,
                cells: vec![0],
                seed: 1,
            };
            Potts::new(params, &setup).map_err(|error| error.to_string())
        };
        assert!(build(128, 128, [1_024, 1_024]).is_ok());
        // The shorter side decides, whichever it is, and a kind without cells counts too.
        for (width, height) in [(128, 128), (128, 2_048), (2_048, 128)] {
            assert_eq!(
                build(width, height, [500, 1_025]).unwrap_err(),
                "kinds[1].target_area is 1025, but this grid has room for at most 1024"
            );
        }
        assert!(build(1_024, 1_024, [1 << 16; 2]).is_ok());
        let text = build(1_023, 1_024, [1 << 16; 2]).unwrap_err();
        assert!(text.starts_with("kinds[0].target_area is 65536"), "{text}");
    }

    #[test]
    fn the_largest_allowed_values_do_not_overflow() {
        // Test builds check for overflow, so an overflow would panic.
        // The smaller grid is the smallest that takes the target area.
        for (target_area, target_perimeter, side) in [(1, 0, 128), (1 << 16, 1 << 18, 1_024)] {
            let params = PottsParams {
                temperature: f64::MIN_POSITIVE,
                kinds: vec![Kind {
                    target_area,
                    area_strength: 1_000,
                    target_perimeter,
                    perimeter_strength: 1_000,
                    act_strength: 1e6,
                    act_max: 10_000,
                }],
                adhesion: vec![1 << 20; 4],
            };
            let big = Setup {
                width: 2_048,
                height: 2_048,
                cells: vec![0; 73 * 73],
                seed: 1,
            };
            assert!(Potts::new(params.clone(), &big).unwrap().energy() > 0);

            let small = Setup {
                width: side,
                height: side,
                cells: vec![0; 16],
                seed: 1,
            };
            let mut potts = Potts::new(params, &small).unwrap();
            for _ in 0..20 {
                potts.step();
            }
            assert!(potts.energy() > 0);
            assert_counts_match(&potts);
        }
    }
}
