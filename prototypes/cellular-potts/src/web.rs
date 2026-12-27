//! The functions that the web page calls, as plain WebAssembly exports.
//!
//! The page holds one model at a time. Every function may be called in any order: before the
//! first [`start`] they do nothing and return 0. None of them takes a pointer, and there is no
//! `unsafe` block. The `unsafe` in `#[unsafe(no_mangle)]` is only the promise that no other
//! function of the program has the same name.

use std::cell::RefCell;

use crate::{Potts, PottsParams, render, standard_setup};

struct Page {
    potts: Potts,
    /// The last picture, 4 bytes (red, green, blue, opaque) per site.
    picture: Vec<u8>,
}

thread_local! {
    static PAGE: RefCell<Option<Page>> = const { RefCell::new(None) };
}

/// The result of `read` on the model, or `T::default()` (0) when there is none.
fn with_page<T: Default>(read: impl FnOnce(&mut Page) -> T) -> T {
    PAGE.with_borrow_mut(|page| page.as_mut().map(read).unwrap_or_default())
}

/// Replaces the model by a new one at step 0: 1 cell on 200x200 sites or 50 cells on 256x256,
/// with the default parameters, and with the Act strength at 0 when `act` is 0.
///
/// Returns 1. For any other number of cells it returns 0 and changes nothing.
#[unsafe(no_mangle)]
pub extern "C" fn start(cells: u32, seed: u64, act: u32) -> u32 {
    if cells != 1 && cells != 50 {
        return 0;
    }
    let mut params = PottsParams::default();
    if act == 0 {
        for kind in &mut params.kinds {
            kind.act_strength = 0.0;
        }
    }
    let Ok(potts) = Potts::new(params, &standard_setup(cells as usize, seed)) else {
        return 0;
    };
    let page = Page {
        potts,
        picture: Vec::new(),
    };
    PAGE.set(Some(page));
    1
}

/// Advances the model by one step.
#[unsafe(no_mangle)]
pub extern "C" fn step() {
    with_page(|page| page.potts.step());
}

/// The number of steps since the start.
#[unsafe(no_mangle)]
pub extern "C" fn step_count() -> u64 {
    with_page(|page| page.potts.step_count())
}

/// The fingerprint of the state. JavaScript sees it as a signed number.
#[unsafe(no_mangle)]
pub extern "C" fn state_hash() -> u64 {
    with_page(|page| page.potts.state_hash())
}

/// The width of the grid and of the picture.
#[unsafe(no_mangle)]
pub extern "C" fn width() -> u32 {
    with_page(|page| page.potts.lattice().width() as u32)
}

/// The height of the grid and of the picture.
#[unsafe(no_mangle)]
pub extern "C" fn height() -> u32 {
    with_page(|page| page.potts.lattice().height() as u32)
}

/// Draws the model and returns the address of the picture, `picture_len()` bytes in rows of
/// red, green, blue and opacity. 0 when there is no model.
///
/// Copy the picture before the next call of any function: a later call may free it or move the
/// memory it lies in.
#[unsafe(no_mangle)]
pub extern "C" fn picture() -> usize {
    with_page(|page| {
        page.picture.clear();
        for &[red, green, blue] in render(&page.potts).as_chunks().0 {
            page.picture.extend([red, green, blue, u8::MAX]);
        }
        page.picture.as_ptr() as usize
    })
}

/// The length in bytes of the picture that `picture()` drew last. 0 before the first.
#[unsafe(no_mangle)]
pub extern "C" fn picture_len() -> usize {
    with_page(|page| page.picture.len())
}
