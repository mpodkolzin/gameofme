//! The native half of the comparison with the browser build. `web/check.mjs` is the other half
//! and reads the same file.

use gameofme_potts::{Potts, PottsParams, standard_setup};

#[test]
fn the_native_states_have_the_hashes_that_the_web_check_expects() {
    let mut lines = 0;
    for line in include_str!("../web/hashes.txt").lines() {
        if line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split(' ').collect();
        let [cells, act, seed, steps, hash] = fields[..] else {
            panic!("expected 5 fields: {line:?}");
        };
        let mut params = PottsParams::default();
        match act {
            "on" => {}
            "off" => params.kinds[0].act_strength = 0.0,
            _ => panic!("Act must be on or off: {line:?}"),
        }
        let setup = standard_setup(cells.parse().unwrap(), seed.parse().unwrap());
        let mut potts = Potts::new(params, &setup).unwrap();
        for _ in 0..steps.parse().unwrap() {
            potts.step();
        }
        assert_eq!(format!("{:016x}", potts.state_hash()), hash, "{line:?}");
        lines += 1;
    }
    assert_eq!(lines, 4);
}
