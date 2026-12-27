//! A picture of the grid, one pixel per site.

use crate::{MEDIUM, Potts};

const BACKGROUND: [f64; 3] = [16.0, 18.0, 26.0];
const GLOW: [f64; 3] = [255.0, 250.0, 215.0];
/// The brightness of a cell's body, as a share of its outline's.
const BODY: f64 = 0.45;
/// How far the most active site goes from its own colour to `GLOW`.
const GLOW_SHARE: f64 = 0.9;

/// The state as rows of RGB bytes, `width * height * 3` of them.
///
/// Each cell has a colour of its own that depends only on its id: a dim body inside a bright
/// outline, so that its edge shows against the dark medium and against other cells. The active
/// front glows. The glow follows the mean activity round a site, the same mean that Act uses,
/// which is 0 as soon as one site of the cell beside it is at rest. So a region that moves
/// glows, and single sites that flicker on a resting edge do not.
pub fn render(potts: &Potts) -> Vec<u8> {
    let lattice = potts.lattice();
    let ids = lattice.ids();
    let mut pixels = Vec::with_capacity(ids.len() * 3);
    for (site, &id) in ids.iter().enumerate() {
        let mut colour = BACKGROUND;
        if let Some(kind) = potts.kind(id).filter(|_| id != MEDIUM) {
            let outline = lattice
                .ring(site)
                .into_iter()
                .step_by(2)
                .any(|other| ids[other] != id);
            colour = cell_colour(id);
            if !outline {
                colour = colour.map(|c| c * BODY);
            }
            let max = potts.params().kinds[kind].act_max;
            let glow = GLOW_SHARE * potts.mean_activity(site) / f64::from(max);
            for (channel, target) in colour.iter_mut().zip(GLOW) {
                *channel += (target - *channel) * glow;
            }
        }
        pixels.extend(colour.map(|c| c.round() as u8));
    }
    pixels
}

/// The outline's colour, bright and never near the background. Steps of the golden ratio round the hue circle keep the ids that
/// follow each other apart.
fn cell_colour(id: u16) -> [f64; 3] {
    let hue = (0.55 + f64::from(id - 1) * 0.618_033_988_749_895).fract() * 6.0;
    [0.0, 4.0, 2.0].map(|offset: f64| {
        let channel = (((hue + offset) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0);
        70.0 + 170.0 * channel
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PottsParams, standard_setup};

    #[test]
    fn a_picture_shows_the_medium_the_cells_their_outline_and_the_glow() {
        let mut potts = Potts::new(PottsParams::default(), &standard_setup(1, 1)).unwrap();
        let pixel = |pixels: &[u8], site: usize| -> [u8; 3] {
            pixels[site * 3..site * 3 + 3].try_into().unwrap()
        };
        let bright = |p: [u8; 3]| p.iter().map(|&c| u32::from(c)).sum::<u32>();
        let start = render(&potts);
        assert_eq!(start.len(), 200 * 200 * 3);
        let at = |x| potts.lattice().site(x, 100);
        let (medium, edge, inside) = (
            pixel(&start, at(0)),
            pixel(&start, at(88)),
            pixel(&start, at(100)),
        );
        assert_eq!(medium, [16, 18, 26]);
        assert!(bright(medium) < bright(inside) && 2 * bright(inside) < bright(edge));

        for _ in 0..50 {
            potts.step();
        }
        let later = render(&potts);
        let ids = potts.lattice().ids();
        let front = (0..40_000)
            .max_by(|&a, &b| potts.mean_activity(a).total_cmp(&potts.mean_activity(b)))
            .unwrap();
        assert!(bright(pixel(&later, front)) > bright(edge));
        // Sites just taken whose neighbours rest keep one of the cell's two plain colours.
        let mut lonely = 0;
        for site in (0..40_000).filter(|&s| ids[s] == 1) {
            if potts.activity(site) > 0 && potts.mean_activity(site) == 0.0 {
                assert!([edge, inside].contains(&pixel(&later, site)));
                lonely += 1;
            }
        }
        assert!(lonely > 0);
    }

    #[test]
    fn fifty_cells_have_fifty_colours() {
        let mut colours: Vec<_> = (1..=50)
            .map(|id| cell_colour(id).map(|c| c as u8))
            .collect();
        colours.sort();
        colours.dedup();
        assert_eq!(colours.len(), 50);
    }
}
