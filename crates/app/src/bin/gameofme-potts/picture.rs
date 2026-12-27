//! Draws the model as one sprite, one pixel per site and one world unit per pixel.
//!
//! The look is defined by [`gameofme_potts::render`] alone. This module only turns its bytes into
//! a texture and keeps that in step with the model.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use gameofme_app::camera::WorldSize;
use gameofme_potts::{Potts, render};

use crate::state::{PottsState, PottsWrites};

/// The colour round the grid, darker than the picture's own background so that the grid's edge
/// shows.
pub const SURROUND: Color = Color::srgb_u8(0x07, 0x08, 0x0c);

/// Marks the one sprite that shows the model, and names the state it shows.
#[derive(Component)]
pub struct Picture {
    generation: u64,
    step: u64,
}

/// The size of the grid in sites, which is also its size in the world.
pub fn grid_size(potts: &Potts) -> Vec2 {
    let lattice = potts.lattice();
    Vec2::new(lattice.width() as f32, lattice.height() as f32)
}

/// Copies RGB pixels into RGBA ones and makes them opaque.
pub fn write_rgba(rgb: &[u8], rgba: &mut [u8]) {
    debug_assert_eq!(rgb.len() / 3, rgba.len() / 4);
    let pixels = rgb.as_chunks().0;
    for (&[red, green, blue], to) in pixels.iter().zip(rgba.as_chunks_mut().0) {
        *to = [red, green, blue, u8::MAX];
    }
}

/// The model as an image with sharp pixels, row 0 at the top. It keeps its bytes on the CPU, so
/// that a later step can be written into it.
pub fn picture_image(potts: &Potts) -> Image {
    let rgb = render(potts);
    let mut rgba = vec![0; rgb.len() / 3 * 4];
    write_rgba(&rgb, &mut rgba);
    let mut image = Image::new(
        Extent3d {
            width: potts.lattice().width() as u32,
            height: potts.lattice().height() as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// Spawns the picture and keeps it, and [`WorldSize`], in step with [`PottsState`].
pub struct PicturePlugin;

impl Plugin for PicturePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_picture)
            .add_systems(Update, update_picture.after(PottsWrites));
    }
}

fn spawn_picture(
    mut commands: Commands,
    state: Res<PottsState>,
    mut images: ResMut<Assets<Image>>,
) {
    let size = grid_size(&state.potts);
    commands.spawn((
        Picture {
            generation: state.generation,
            step: state.potts.step_count(),
        },
        Sprite {
            image: images.add(picture_image(&state.potts)),
            custom_size: Some(size),
            ..default()
        },
        Transform::from_translation((size / 2.0).extend(0.0)),
    ));
}

/// Redraws only when the model has moved on, so a paused window uploads nothing.
fn update_picture(
    state: Res<PottsState>,
    mut images: ResMut<Assets<Image>>,
    mut world: ResMut<WorldSize>,
    picture: Single<(&mut Picture, &mut Sprite, &mut Transform)>,
) {
    let (mut shown, mut sprite, mut transform) = picture.into_inner();
    let step = state.potts.step_count();
    if shown.generation != state.generation {
        // A new image, set together with its size and place: the grid may have another size.
        let size = grid_size(&state.potts);
        sprite.image = images.add(picture_image(&state.potts));
        sprite.custom_size = Some(size);
        transform.translation = (size / 2.0).extend(0.0);
        world.set_if_neq(WorldSize(size));
    } else if shown.step != step {
        if let Some(mut image) = images.get_mut(&sprite.image)
            && let Some(rgba) = image.data.as_mut()
        {
            write_rgba(&render(&state.potts), rgba);
        }
    } else {
        return;
    }
    *shown = Picture {
        generation: state.generation,
        step,
    };
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::camera::ScalingMode;
    use bevy::image::ImageFilterMode;
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::state::{Start, build};
    use crate::testing::{headless, state, tap};

    /// The sprite, its transform and the image it shows.
    fn shown(app: &mut App) -> (Sprite, Transform, Image) {
        let world = app.world_mut();
        let (sprite, transform) = world
            .query_filtered::<(&Sprite, &Transform), With<Picture>>()
            .single(world)
            .expect("exactly one picture");
        let (sprite, transform) = (sprite.clone(), *transform);
        let image = world.resource::<Assets<Image>>().get(&sprite.image);
        (sprite, transform, image.unwrap().clone())
    }

    fn opaque(potts: &Potts) -> Vec<u8> {
        let rgb = render(potts);
        let pixels = rgb.chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]);
        pixels.collect()
    }

    fn assert_shows_the_model(app: &mut App, side: f32) {
        let (sprite, transform, image) = shown(app);
        assert_eq!(image.data.unwrap(), opaque(&state(app).potts));
        assert_eq!(image.texture_descriptor.size.width as f32, side);
        assert_eq!(image.texture_descriptor.size.height as f32, side);
        assert_eq!(sprite.custom_size, Some(Vec2::splat(side)));
        assert_eq!(sprite.color, Color::WHITE);
        // Neither the sprite nor its transform mirrors the picture, so row 0 is at the top.
        assert_eq!((sprite.flip_x, sprite.flip_y), (false, false));
        assert_eq!(transform, Transform::from_xyz(side / 2.0, side / 2.0, 0.0));
        let world = *app.world().resource::<WorldSize>();
        assert_eq!(world, WorldSize(Vec2::splat(side)));
    }

    /// The number of image changes announced in `frames` frames of 1/60 s.
    fn image_changes(app: &mut App, frames: u32) -> usize {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            17,
        )));
        let mut changes = 0;
        for _ in 0..frames {
            app.update();
            let mut messages = app
                .world_mut()
                .resource_mut::<Messages<AssetEvent<Image>>>();
            changes += messages
                .drain()
                .filter(|event| matches!(event, AssetEvent::Modified { .. }))
                .count();
        }
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        changes
    }

    /// The camera's position, scale and framed width.
    fn view(app: &mut App) -> (Vec2, f32, f32) {
        let world = app.world_mut();
        let (transform, projection) = world
            .query_filtered::<(&Transform, &Projection), With<Camera2d>>()
            .single(world)
            .expect("exactly one camera");
        let Projection::Orthographic(ortho) = projection else {
            panic!("the camera is not orthographic");
        };
        let ScalingMode::AutoMin { min_width, .. } = ortho.scaling_mode else {
            panic!("the camera does not use ScalingMode::AutoMin");
        };
        (transform.translation.xy(), ortho.scale, min_width)
    }

    #[test]
    fn rgba_is_rgb_plus_an_opaque_byte() {
        let mut rgba = [0; 8];
        write_rgba(&[1, 2, 3, 4, 5, 6], &mut rgba);
        assert_eq!(rgba, [1, 2, 3, 255, 4, 5, 6, 255]);
    }

    #[test]
    fn the_image_is_the_render_in_srgb_with_sharp_pixels() {
        let mut potts = build(&Start::default()).unwrap();
        for _ in 0..30 {
            potts.step();
        }
        let image = picture_image(&potts);
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb
        );
        let ImageSampler::Descriptor(sampler) = &image.sampler else {
            panic!("the image has no sampler of its own");
        };
        assert_eq!(sampler.mag_filter, ImageFilterMode::Nearest);
        assert_eq!(sampler.min_filter, ImageFilterMode::Nearest);
        assert_eq!(image.asset_usage, RenderAssetUsages::default());
        assert_eq!(image.data.unwrap(), opaque(&potts));
    }

    #[test]
    fn the_picture_follows_the_run_in_one_image() {
        let mut app = headless(Start::default());
        assert_shows_the_model(&mut app, 200.0);
        let first = shown(&mut app);
        assert_eq!(image_changes(&mut app, 10), 10, "one change per frame");
        assert!(state(&app).potts.step_count() > 0);
        assert_shows_the_model(&mut app, 200.0);
        let later = shown(&mut app);
        assert_eq!(later.0.image, first.0.image);
        assert_ne!(later.2.data, first.2.data);
    }

    #[test]
    fn a_paused_window_changes_no_image_except_on_a_single_step() {
        let mut app = headless(Start::default());
        image_changes(&mut app, 5);
        tap(&mut app, KeyCode::Space);
        image_changes(&mut app, 1);
        assert_eq!(image_changes(&mut app, 30), 0);
        tap(&mut app, KeyCode::Period);
        assert_shows_the_model(&mut app, 200.0);
        assert_eq!(image_changes(&mut app, 30), 1);
    }

    #[test]
    fn a_restart_shows_at_once_at_the_right_size_and_frees_the_old_image() {
        let mut app = headless(Start::default());
        image_changes(&mut app, 5);
        for (key, side) in [
            (KeyCode::KeyR, 200.0),
            (KeyCode::KeyC, 256.0),
            (KeyCode::KeyA, 256.0),
            (KeyCode::KeyC, 200.0),
        ] {
            let images = app.world().resource::<Assets<Image>>().len();
            let old = shown(&mut app).0.image.id();
            tap(&mut app, key);
            assert_eq!(state(&app).potts.step_count(), 0);
            assert_shows_the_model(&mut app, side);
            app.update();
            let after = app.world().resource::<Assets<Image>>();
            assert!(after.get(old).is_none(), "{key:?}: the old image is kept");
            assert_eq!(after.len(), images, "{key:?}");
        }
    }

    #[test]
    fn the_view_refits_when_the_grid_changes_and_not_on_a_restart() {
        let mut app = headless(Start::default());
        let (centre, scale, width) = view(&mut app);
        assert_eq!((centre, scale), (Vec2::splat(100.0), 1.0));
        assert!((width - 210.0).abs() < 1e-3, "{width}");

        let world = app.world_mut();
        let (mut transform, mut projection) = world
            .query_filtered::<(&mut Transform, &mut Projection), With<Camera2d>>()
            .single_mut(world)
            .unwrap();
        transform.translation.x = 30.0;
        let Projection::Orthographic(ortho) = &mut *projection else {
            panic!("the camera is not orthographic");
        };
        ortho.scale = 0.5;

        tap(&mut app, KeyCode::KeyR);
        assert_eq!(view(&mut app), (Vec2::new(30.0, 100.0), 0.5, width));
        tap(&mut app, KeyCode::KeyC);
        let (centre, scale, width) = view(&mut app);
        assert_eq!((centre, scale), (Vec2::splat(128.0), 1.0));
        assert!((width - 268.8).abs() < 1e-3, "{width}");
    }
}
