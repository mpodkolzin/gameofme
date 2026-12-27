//! The 2D camera: frames the whole world at start, pans with a left-button drag, zooms with
//! the scroll wheel, and resets with `F`. When the world's size changes, it frames the new one.

use bevy::camera::{CameraUpdateSystems, ScalingMode};
use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy::window::PrimaryWindow;

/// The view at scale 1 is this much larger than the world, so the world's edge is visible.
pub const VIEW_MARGIN: f32 = 1.05;
/// Closest zoom: the projection scale never goes below this.
pub const MIN_ZOOM_SCALE: f32 = 0.05;
/// Furthest zoom: the projection scale never goes above this.
pub const MAX_ZOOM_SCALE: f32 = 4.0;

/// The size of the world in world units, whose lower left corner is at the origin.
///
/// The program inserts it before [`CameraPlugin`]'s start-up and may change it at any time.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub struct WorldSize(pub Vec2);

impl WorldSize {
    /// The smallest area the view shows at scale 1: the world and its margin.
    fn framed(self) -> Vec2 {
        self.0 * VIEW_MARGIN
    }
}

/// New projection scale after a scroll. Positive `scroll_y` zooms in (the scale shrinks).
///
/// A scroll that is not finite leaves the scale as it is.
pub fn zoom_scale(current: f32, scroll_y: f32, unit: MouseScrollUnit) -> f32 {
    if !scroll_y.is_finite() {
        return current;
    }
    let per_unit = match unit {
        MouseScrollUnit::Line => 0.1,
        MouseScrollUnit::Pixel => 0.002,
    };
    (current * (-scroll_y * per_unit).exp()).clamp(MIN_ZOOM_SCALE, MAX_ZOOM_SCALE)
}

/// Camera translation for a cursor movement in logical pixels: the world follows the cursor.
///
/// Screen y grows downwards and world y grows upwards, so only x is negated. The offset is
/// zero when it would not be finite, as with the `world_per_pixel` of a zero-width window.
pub fn pan_offset(cursor_delta: Vec2, world_per_pixel: f32) -> Vec2 {
    let offset = Vec2::new(-cursor_delta.x, cursor_delta.y) * world_per_pixel;
    if offset.is_finite() {
        offset
    } else {
        Vec2::ZERO
    }
}

/// World units per logical pixel for an `AutoMin` projection at `scale`.
///
/// `window` is the window's size in logical pixels and `min` the projection's minimum visible
/// size in world units. This repeats Bevy's `AutoMin` rule (`OrthographicProjection::update`
/// in `bevy_camera`), so it does not depend on the projection's stored area, which Bevy only
/// refreshes in `PostUpdate` and which is therefore stale in the frame of a zoom.
///
/// A window with no width or no height gives a value that is not finite; `pan_offset` turns
/// that into no movement.
pub fn world_per_pixel(window: Vec2, min: Vec2, scale: f32) -> f32 {
    if window.x * min.y > min.x * window.y {
        // The window is wider than the minimum area: the height is the limit.
        min.y / window.y * scale
    } else {
        min.x / window.x * scale
    }
}

/// Spawns the camera and handles pan, zoom, reset and a change of [`WorldSize`].
pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_camera)
            .add_systems(Update, pan_zoom_camera)
            // After every system in `Update` that may change the world's size, and before Bevy
            // works out what the camera sees, so that the frame of the change shows it all.
            .add_systems(
                PostUpdate,
                refit_to_new_world
                    .before(CameraUpdateSystems)
                    .before(TransformSystems::Propagate),
            );
    }
}

fn spawn_camera(mut commands: Commands, world: Res<WorldSize>) {
    let (framed, centre) = (world.framed(), world.0 / 2.0);
    commands.spawn((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::AutoMin {
                min_width: framed.x,
                min_height: framed.y,
            },
            ..OrthographicProjection::default_2d()
        }),
        Transform::from_xyz(centre.x, centre.y, 0.0),
    ));
}

/// Shows the whole world, as at the start.
fn reset_view(world: WorldSize, transform: &mut Transform, ortho: &mut OrthographicProjection) {
    ortho.scale = 1.0;
    transform.translation.x = world.0.x / 2.0;
    transform.translation.y = world.0.y / 2.0;
}

/// Resets the view when the camera frames another size than the world now has. Writing the same
/// size again changes nothing.
fn refit_to_new_world(
    camera: Single<(&mut Transform, &mut Projection), With<Camera2d>>,
    world: Res<WorldSize>,
) {
    let (mut transform, mut projection) = camera.into_inner();
    let framed = world.framed();
    // Read-only first, so an idle frame does not mark the camera as changed.
    let up_to_date = match &*projection {
        Projection::Orthographic(ortho) => matches!(
            ortho.scaling_mode,
            ScalingMode::AutoMin { min_width, min_height }
                if Vec2::new(min_width, min_height) == framed
        ),
        _ => true,
    };
    if up_to_date {
        return;
    }
    if let Projection::Orthographic(ortho) = &mut *projection {
        ortho.scaling_mode = ScalingMode::AutoMin {
            min_width: framed.x,
            min_height: framed.y,
        };
        reset_view(*world, &mut transform, ortho);
    }
}

fn pan_zoom_camera(
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&mut Transform, &mut Projection), With<Camera2d>>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    world: Res<WorldSize>,
    mut last_cursor: Local<Option<Vec2>>,
) {
    let (mut transform, mut projection) = camera.into_inner();

    // Read-only checks first, so an idle frame does not mark the camera as changed.
    let zooming = scroll.delta.y != 0.0;
    let resetting = keys.just_pressed(KeyCode::KeyF);
    let cursor = window.cursor_position();
    let dragging = buttons.pressed(MouseButton::Left);
    let drag = match (dragging, cursor, *last_cursor) {
        (true, Some(now), Some(before)) if now != before => Some(now - before),
        _ => None,
    };
    *last_cursor = if dragging { cursor } else { None };
    if !zooming && !resetting && drag.is_none() {
        return;
    }

    let Projection::Orthographic(ortho) = &mut *projection else {
        return;
    };
    if zooming {
        ortho.scale = zoom_scale(ortho.scale, scroll.delta.y, scroll.unit);
    }
    if let Some(cursor_delta) = drag {
        // The scale is the one after this frame's zoom, so a scroll and a drag in one frame
        // agree with what the next frame draws.
        let per_pixel = match ortho.scaling_mode {
            ScalingMode::AutoMin {
                min_width,
                min_height,
            } => world_per_pixel(window.size(), Vec2::new(min_width, min_height), ortho.scale),
            // Not used by this app's camera: the area Bevy computed for the last frame.
            _ => ortho.area.width() / window.width(),
        };
        let offset = pan_offset(cursor_delta, per_pixel);
        transform.translation.x += offset.x;
        transform.translation.y += offset.y;
    }
    if resetting {
        reset_view(*world, &mut transform, ortho);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_up_zooms_in_and_down_zooms_out() {
        for unit in [MouseScrollUnit::Line, MouseScrollUnit::Pixel] {
            assert!(zoom_scale(1.0, 1.0, unit) < 1.0);
            assert!(zoom_scale(1.0, -1.0, unit) > 1.0);
        }
    }

    #[test]
    fn zoom_uses_the_per_unit_sensitivity() {
        let line = zoom_scale(1.0, 1.0, MouseScrollUnit::Line);
        let pixel = zoom_scale(1.0, 1.0, MouseScrollUnit::Pixel);
        assert!((line - (-0.1_f32).exp()).abs() < 1e-6, "line {line}");
        assert!((pixel - (-0.002_f32).exp()).abs() < 1e-6, "pixel {pixel}");
        // Zoom is multiplicative, so it starts from the current scale.
        assert!((zoom_scale(2.0, 1.0, MouseScrollUnit::Line) - 2.0 * line).abs() < 1e-6);
    }

    #[test]
    fn zoom_stays_within_the_clamp() {
        for unit in [MouseScrollUnit::Line, MouseScrollUnit::Pixel] {
            assert_eq!(zoom_scale(1.0, 1.0e9, unit), MIN_ZOOM_SCALE);
            assert_eq!(zoom_scale(1.0, -1.0e9, unit), MAX_ZOOM_SCALE);
            assert_eq!(zoom_scale(1.0, f32::MAX, unit), MIN_ZOOM_SCALE);
            assert_eq!(zoom_scale(1.0, f32::MIN, unit), MAX_ZOOM_SCALE);
        }
    }

    #[test]
    fn non_finite_scroll_leaves_the_scale_alone() {
        for unit in [MouseScrollUnit::Line, MouseScrollUnit::Pixel] {
            for scroll in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                assert_eq!(zoom_scale(1.0, scroll, unit), 1.0);
                assert_eq!(zoom_scale(0.25, scroll, unit), 0.25);
            }
        }
    }

    #[test]
    fn pan_is_zero_when_it_would_not_be_finite() {
        let delta = Vec2::new(3.0, -2.0);
        // A zero-width window gives x / 0: infinity, or NaN for an area of zero width.
        for world_per_pixel in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            assert_eq!(pan_offset(delta, world_per_pixel), Vec2::ZERO);
            // Zero movement times infinity is NaN.
            assert_eq!(pan_offset(Vec2::ZERO, world_per_pixel), Vec2::ZERO);
        }
        assert_eq!(pan_offset(Vec2::new(f32::NAN, 1.0), 1.0), Vec2::ZERO);
        assert_eq!(pan_offset(Vec2::new(1.0, f32::INFINITY), 1.0), Vec2::ZERO);
    }

    #[test]
    fn zero_scroll_leaves_the_scale_alone() {
        for unit in [MouseScrollUnit::Line, MouseScrollUnit::Pixel] {
            for scale in [MIN_ZOOM_SCALE, 0.5, 1.0, 2.5, MAX_ZOOM_SCALE] {
                assert_eq!(zoom_scale(scale, 0.0, unit), scale);
            }
        }
    }

    #[test]
    fn dragging_right_moves_the_camera_left() {
        let offset = pan_offset(Vec2::new(10.0, 0.0), 1.0);
        assert_eq!(offset, Vec2::new(-10.0, 0.0));
    }

    #[test]
    fn dragging_down_moves_the_camera_up() {
        // Screen y grows downwards.
        let offset = pan_offset(Vec2::new(0.0, 10.0), 1.0);
        assert_eq!(offset, Vec2::new(0.0, 10.0));
    }

    #[test]
    fn pan_scales_with_world_units_per_pixel() {
        let offset = pan_offset(Vec2::new(4.0, -6.0), 2.5);
        assert_eq!(offset, Vec2::new(-10.0, -15.0));
        assert_eq!(pan_offset(Vec2::new(4.0, -6.0), 0.0), Vec2::ZERO);
    }

    const WINDOW: Vec2 = Vec2::new(1280.0, 720.0);
    const MIN: Vec2 = Vec2::new(1680.0, 945.0);

    #[test]
    fn world_per_pixel_for_the_default_window_and_world() {
        // Window and minimum have the same shape, so both rules give 1680 / 1280.
        assert_eq!(world_per_pixel(WINDOW, MIN, 1.0), 1.3125);
        assert_eq!(world_per_pixel(WINDOW, MIN, 0.5), 0.65625);
        assert_eq!(world_per_pixel(WINDOW, MIN, 4.0), 5.25);
    }

    #[test]
    fn world_per_pixel_in_a_tall_window_uses_the_width_rule() {
        // 840x1000: the width is the limit, 1680 / 840. The height rule would give 0.945.
        let tall = Vec2::new(840.0, 1000.0);
        assert_eq!(world_per_pixel(tall, MIN, 1.0), 2.0);
        assert_eq!(world_per_pixel(tall, MIN, 0.5), 1.0);
    }

    #[test]
    fn world_per_pixel_in_a_wide_window_uses_the_height_rule() {
        // 2000x472.5: the height is the limit, 945 / 472.5. The width rule would give 0.84.
        let wide = Vec2::new(2000.0, 472.5);
        assert_eq!(world_per_pixel(wide, MIN, 1.0), 2.0);
        assert_eq!(world_per_pixel(wide, MIN, 0.25), 0.5);
    }

    #[test]
    fn world_per_pixel_matches_the_area_bevy_computes() {
        use bevy::camera::CameraProjection;
        for (window, scale) in [
            (WINDOW, 1.0),
            (Vec2::new(840.0, 1000.0), 0.5),
            (Vec2::new(2000.0, 500.0), 2.0),
            (Vec2::new(333.0, 777.0), 0.3),
        ] {
            let mut ortho = OrthographicProjection {
                scaling_mode: ScalingMode::AutoMin {
                    min_width: MIN.x,
                    min_height: MIN.y,
                },
                scale,
                ..OrthographicProjection::default_2d()
            };
            ortho.update(window.x, window.y);
            let from_area = ortho.area.width() / window.x;
            let ours = world_per_pixel(window, MIN, scale);
            assert!(
                (ours - from_area).abs() <= from_area * 1e-5,
                "window {window}, scale {scale}: {ours} against {from_area}"
            );
        }
    }

    #[test]
    fn world_per_pixel_of_a_window_with_no_size_does_not_pan() {
        let delta = Vec2::new(3.0, -2.0);
        for window in [Vec2::ZERO, Vec2::new(0.0, 720.0), Vec2::new(1280.0, 0.0)] {
            let per_pixel = world_per_pixel(window, MIN, 1.0);
            assert!(!per_pixel.is_finite(), "window {window}: {per_pixel}");
            assert_eq!(pan_offset(delta, per_pixel), Vec2::ZERO);
            assert_eq!(pan_offset(Vec2::ZERO, per_pixel), Vec2::ZERO);
        }
    }

    #[test]
    fn exactly_one_camera_is_spawned_centred_on_the_world() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(WorldSize(Vec2::new(1600.0, 900.0)))
            .add_systems(Startup, spawn_camera);
        app.update();

        let world = app.world_mut();
        let (transform, projection) = world
            .query_filtered::<(&Transform, &Projection), With<Camera2d>>()
            .single(world)
            .expect("exactly one Camera2d");
        assert_eq!(transform.translation, Vec3::new(800.0, 450.0, 0.0));
        let Projection::Orthographic(ortho) = projection else {
            panic!("the camera is not orthographic");
        };
        assert_eq!(ortho.scale, 1.0);
        let ScalingMode::AutoMin {
            min_width,
            min_height,
        } = ortho.scaling_mode
        else {
            panic!("the camera does not use ScalingMode::AutoMin");
        };
        // The world plus a 5% margin, as literals so a wrong margin is caught.
        assert!((min_width - 1680.0).abs() < 1e-3, "min_width {min_width}");
        assert!((min_height - 945.0).abs() < 1e-3, "min_height {min_height}");
    }

    /// A headless app with the whole `CameraPlugin`, a 1280x720 primary window and the input
    /// resources the camera reads. One update has run, so the camera exists.
    fn headless() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseScroll>()
            .insert_resource(WorldSize(Vec2::new(1600.0, 900.0)))
            .add_plugins(CameraPlugin);
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.update();
        app
    }

    /// The camera's translation and projection scale.
    fn view(app: &mut App) -> (Vec3, f32) {
        let world = app.world_mut();
        let (transform, projection) = world
            .query_filtered::<(&Transform, &Projection), With<Camera2d>>()
            .single(world)
            .expect("exactly one Camera2d");
        let Projection::Orthographic(ortho) = projection else {
            panic!("the camera is not orthographic");
        };
        (transform.translation, ortho.scale)
    }

    fn set_view(app: &mut App, x: f32, y: f32, scale: f32) {
        let world = app.world_mut();
        let (mut transform, mut projection) = world
            .query_filtered::<(&mut Transform, &mut Projection), With<Camera2d>>()
            .single_mut(world)
            .expect("exactly one Camera2d");
        transform.translation.x = x;
        transform.translation.y = y;
        let Projection::Orthographic(ortho) = &mut *projection else {
            panic!("the camera is not orthographic");
        };
        ortho.scale = scale;
    }

    fn set_cursor(app: &mut App, position: Option<Vec2>) {
        let world = app.world_mut();
        world
            .query_filtered::<&mut Window, With<PrimaryWindow>>()
            .single_mut(world)
            .expect("exactly one primary window")
            .set_cursor_position(position);
    }

    /// Runs one frame in which the wheel moved by `scroll_y`, then clears the scroll.
    fn scroll_frame(app: &mut App, scroll_y: f32, unit: MouseScrollUnit) {
        let mut scroll = app.world_mut().resource_mut::<AccumulatedMouseScroll>();
        scroll.unit = unit;
        scroll.delta = Vec2::new(0.0, scroll_y);
        app.update();
        app.world_mut()
            .resource_mut::<AccumulatedMouseScroll>()
            .delta = Vec2::ZERO;
    }

    /// Runs one frame in which `key` was tapped, then clears the key.
    fn key_frame(app: &mut App, key: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.release(key);
        keys.clear();
    }

    fn hold_left_button(app: &mut App, held: bool) {
        let mut buttons = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        if held {
            buttons.press(MouseButton::Left);
        } else {
            buttons.release(MouseButton::Left);
        }
    }

    const CENTRE: Vec3 = Vec3::new(800.0, 450.0, 0.0);

    #[test]
    fn an_idle_frame_leaves_the_view_alone() {
        let mut app = headless();
        set_cursor(&mut app, Some(Vec2::new(100.0, 100.0)));
        app.update();
        set_cursor(&mut app, Some(Vec2::new(300.0, 200.0)));
        app.update();
        assert_eq!(view(&mut app), (CENTRE, 1.0));
    }

    #[test]
    fn scrolling_changes_the_camera_scale() {
        let mut app = headless();
        scroll_frame(&mut app, 1.0, MouseScrollUnit::Line);
        let (translation, scale) = view(&mut app);
        assert!((scale - (-0.1_f32).exp()).abs() < 1e-6, "scale {scale}");
        assert_eq!(translation, CENTRE, "zoom is about the centre of the view");

        // No scroll, no further zoom.
        app.update();
        assert_eq!(view(&mut app).1, scale);

        scroll_frame(&mut app, -2.0, MouseScrollUnit::Line);
        let zoomed_out = view(&mut app).1;
        assert!(
            (zoomed_out - 0.1_f32.exp()).abs() < 1e-6,
            "scale {zoomed_out}"
        );
    }

    #[test]
    fn a_non_finite_scroll_does_not_poison_the_camera() {
        let mut app = headless();
        for scroll in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            scroll_frame(&mut app, scroll, MouseScrollUnit::Pixel);
            assert_eq!(view(&mut app), (CENTRE, 1.0));
        }
    }

    #[test]
    fn dragging_moves_the_world_with_the_cursor() {
        let mut app = headless();
        // 1680 world units across 1280 pixels: 1.3125 world units per pixel.
        set_cursor(&mut app, Some(Vec2::new(100.0, 100.0)));
        hold_left_button(&mut app, true);
        app.update();
        assert_eq!(view(&mut app).0, CENTRE, "the press itself does not pan");

        // 16 pixels right and 8 pixels down the screen: the camera goes left and up.
        set_cursor(&mut app, Some(Vec2::new(116.0, 108.0)));
        app.update();
        assert_eq!(view(&mut app), (Vec3::new(779.0, 460.5, 0.0), 1.0));

        // Button held, cursor still: no drift.
        for _ in 0..5 {
            app.update();
        }
        assert_eq!(view(&mut app), (Vec3::new(779.0, 460.5, 0.0), 1.0));

        // Released: cursor movement no longer pans.
        hold_left_button(&mut app, false);
        set_cursor(&mut app, Some(Vec2::new(400.0, 300.0)));
        app.update();
        assert_eq!(view(&mut app).0, Vec3::new(779.0, 460.5, 0.0));

        // Pressed again somewhere else: no jump from the old cursor position.
        hold_left_button(&mut app, true);
        set_cursor(&mut app, Some(Vec2::new(600.0, 500.0)));
        app.update();
        assert_eq!(view(&mut app).0, Vec3::new(779.0, 460.5, 0.0));
        set_cursor(&mut app, Some(Vec2::new(584.0, 500.0)));
        app.update();
        assert_eq!(view(&mut app).0, Vec3::new(800.0, 460.5, 0.0));
    }

    #[test]
    fn dragging_covers_less_world_when_zoomed_in() {
        let mut app = headless();
        set_view(&mut app, 800.0, 450.0, 0.5);
        // 840 world units across 1280 pixels: 0.65625 world units per pixel.
        set_cursor(&mut app, Some(Vec2::new(100.0, 100.0)));
        hold_left_button(&mut app, true);
        app.update();
        set_cursor(&mut app, Some(Vec2::new(116.0, 108.0)));
        app.update();
        assert_eq!(view(&mut app), (Vec3::new(789.5, 455.25, 0.0), 0.5));
    }

    #[test]
    fn a_scroll_and_a_drag_in_one_frame_pan_by_the_new_scale() {
        let mut app = headless();
        set_cursor(&mut app, Some(Vec2::new(100.0, 100.0)));
        hold_left_button(&mut app, true);
        app.update();

        // One frame: one line of scroll (scale 1 to exp(-0.1)) and a drag of 16 pixels right
        // and 8 pixels down.
        set_cursor(&mut app, Some(Vec2::new(116.0, 108.0)));
        scroll_frame(&mut app, 1.0, MouseScrollUnit::Line);
        let (translation, scale) = view(&mut app);
        assert!((scale - 0.904_837_4).abs() < 1e-6, "scale {scale}");
        // 1.3125 world units per pixel at scale 1, times the new scale: 21 * 0.9048374 left
        // and 10.5 * 0.9048374 up. At the old scale it would be 779 and 460.5.
        assert!(
            (translation.x - 780.998_4).abs() < 1e-3,
            "x {}",
            translation.x
        );
        assert!(
            (translation.y - 459.500_8).abs() < 1e-3,
            "y {}",
            translation.y
        );
        assert_eq!(translation.z, 0.0);
    }

    #[test]
    fn dragging_in_a_tall_window_uses_the_width_rule() {
        let mut app = headless();
        {
            let world = app.world_mut();
            world
                .query_filtered::<&mut Window, With<PrimaryWindow>>()
                .single_mut(world)
                .expect("exactly one primary window")
                .resolution
                .set(840.0, 1000.0);
        }
        // 1680 world units across 840 pixels: 2 world units per pixel.
        set_cursor(&mut app, Some(Vec2::new(100.0, 100.0)));
        hold_left_button(&mut app, true);
        app.update();
        set_cursor(&mut app, Some(Vec2::new(116.0, 108.0)));
        app.update();
        assert_eq!(view(&mut app), (Vec3::new(768.0, 466.0, 0.0), 1.0));
    }

    #[test]
    fn dragging_stops_while_the_cursor_is_outside_the_window() {
        let mut app = headless();
        set_cursor(&mut app, Some(Vec2::new(100.0, 100.0)));
        hold_left_button(&mut app, true);
        app.update();
        set_cursor(&mut app, None);
        app.update();
        // Back inside far away: the gap is not treated as a drag.
        set_cursor(&mut app, Some(Vec2::new(900.0, 600.0)));
        app.update();
        assert_eq!(view(&mut app), (CENTRE, 1.0));
    }

    #[test]
    fn f_resets_the_view() {
        let mut app = headless();
        set_view(&mut app, 123.0, -45.0, 2.5);
        // Another key does nothing to the view.
        key_frame(&mut app, KeyCode::KeyG);
        assert_eq!(view(&mut app), (Vec3::new(123.0, -45.0, 0.0), 2.5));

        key_frame(&mut app, KeyCode::KeyF);
        assert_eq!(view(&mut app), (CENTRE, 1.0));
    }

    /// The smallest area the camera shows at scale 1.
    fn framed(app: &mut App) -> Vec2 {
        let world = app.world_mut();
        let projection = world
            .query_filtered::<&Projection, With<Camera2d>>()
            .single(world)
            .expect("exactly one Camera2d");
        framed_by(projection)
    }

    fn framed_by(projection: &Projection) -> Vec2 {
        let Projection::Orthographic(OrthographicProjection {
            scaling_mode:
                ScalingMode::AutoMin {
                    min_width,
                    min_height,
                },
            ..
        }) = projection
        else {
            panic!("the camera does not use ScalingMode::AutoMin");
        };
        Vec2::new(*min_width, *min_height)
    }

    #[test]
    fn a_new_world_size_refits_the_view_in_the_same_frame() {
        let mut app = headless();
        set_view(&mut app, 123.0, -45.0, 2.5);
        app.add_systems(
            Update,
            |keys: Res<ButtonInput<KeyCode>>, mut size: ResMut<WorldSize>| {
                if keys.just_pressed(KeyCode::KeyC) {
                    size.0 = Vec2::new(200.0, 256.0);
                }
            },
        );
        app.update();
        assert_eq!(view(&mut app), (Vec3::new(123.0, -45.0, 0.0), 2.5));

        key_frame(&mut app, KeyCode::KeyC);
        assert_eq!(view(&mut app), (Vec3::new(100.0, 128.0, 0.0), 1.0));
        let area = framed(&mut app);
        assert!(area.abs_diff_eq(Vec2::new(210.0, 268.8), 1e-3), "{area}");

        // The refit happens once: the view can be moved again, and `F` frames the new world.
        set_view(&mut app, 7.0, 8.0, 0.5);
        app.update();
        assert_eq!(view(&mut app), (Vec3::new(7.0, 8.0, 0.0), 0.5));
        key_frame(&mut app, KeyCode::KeyF);
        assert_eq!(view(&mut app), (Vec3::new(100.0, 128.0, 0.0), 1.0));
    }

    #[test]
    fn bevys_camera_and_transform_systems_see_the_refitted_view() {
        /// The camera's position and framed area as each set saw them in the latest frame.
        #[derive(Resource, Default)]
        struct Seen {
            camera_update: Option<(Vec3, Vec2)>,
            propagate: Option<(Vec3, Vec2)>,
        }
        type Camera<'w, 's> =
            Single<'w, 's, (&'static Transform, &'static Projection), With<Camera2d>>;
        fn seen_by(camera: &Camera) -> Option<(Vec3, Vec2)> {
            Some((camera.0.translation, framed_by(camera.1)))
        }

        let mut app = headless();
        set_view(&mut app, 123.0, -45.0, 2.5);
        // The probes stand where Bevy's own systems run in the full app.
        app.init_resource::<Seen>().add_systems(
            PostUpdate,
            (
                (|camera: Camera, mut seen: ResMut<Seen>| seen.camera_update = seen_by(&camera))
                    .in_set(CameraUpdateSystems),
                (|camera: Camera, mut seen: ResMut<Seen>| seen.propagate = seen_by(&camera))
                    .in_set(TransformSystems::Propagate),
            ),
        );
        app.update();
        let old = Some((Vec3::new(123.0, -45.0, 0.0), framed(&mut app)));
        assert_eq!(app.world().resource::<Seen>().camera_update, old);
        assert_eq!(app.world().resource::<Seen>().propagate, old);

        app.insert_resource(WorldSize(Vec2::new(200.0, 256.0)));
        app.update();
        let seen = app.world().resource::<Seen>();
        for (set, view) in [
            ("CameraUpdateSystems", seen.camera_update),
            ("TransformSystems::Propagate", seen.propagate),
        ] {
            let (translation, area) = view.expect("the probe ran");
            assert_eq!(translation, Vec3::new(100.0, 128.0, 0.0), "{set}");
            assert!(
                area.abs_diff_eq(Vec2::new(210.0, 268.8), 1e-3),
                "{set}: {area}"
            );
        }
    }

    #[test]
    fn a_new_world_size_wins_over_input_in_the_same_frame() {
        fn resize(mut size: ResMut<WorldSize>, keys: Res<ButtonInput<KeyCode>>) {
            if keys.just_pressed(KeyCode::KeyC) {
                size.0 = Vec2::new(200.0, 256.0);
            }
        }
        // Whether the size changes before or after the camera handles the input.
        for resize_first in [true, false] {
            for (drag, scroll, reset) in [
                (true, false, false),
                (false, true, false),
                (false, false, true),
                (true, true, true),
            ] {
                let case =
                    format!("resize first {resize_first}, drag {drag}, scroll {scroll}, F {reset}");
                // The view after a frame with the input, with or without a new size.
                let run = |new_size: bool| {
                    let mut app = headless();
                    if resize_first {
                        app.add_systems(Update, resize.before(pan_zoom_camera));
                    } else {
                        app.add_systems(Update, resize.after(pan_zoom_camera));
                    }
                    set_view(&mut app, 123.0, -45.0, 2.5);
                    set_cursor(&mut app, Some(Vec2::new(100.0, 100.0)));
                    hold_left_button(&mut app, drag);
                    app.update();
                    assert_eq!(view(&mut app), (Vec3::new(123.0, -45.0, 0.0), 2.5));

                    set_cursor(&mut app, Some(Vec2::new(116.0, 108.0)));
                    let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                    if new_size {
                        keys.press(KeyCode::KeyC);
                    }
                    if reset {
                        keys.press(KeyCode::KeyF);
                    }
                    let scroll_y = if scroll { 1.0 } else { 0.0 };
                    scroll_frame(&mut app, scroll_y, MouseScrollUnit::Line);
                    (view(&mut app), framed(&mut app))
                };

                let (moved, _) = run(false);
                assert_ne!(
                    moved,
                    (Vec3::new(123.0, -45.0, 0.0), 2.5),
                    "the input does something by itself: {case}"
                );
                let (refitted, area) = run(true);
                assert_eq!(refitted, (Vec3::new(100.0, 128.0, 0.0), 1.0), "{case}");
                assert!(
                    area.abs_diff_eq(Vec2::new(210.0, 268.8), 1e-3),
                    "{case}: {area}"
                );
            }
        }
    }

    #[test]
    fn writing_the_same_world_size_again_keeps_the_view() {
        let mut app = headless();
        set_view(&mut app, 123.0, -45.0, 2.5);
        app.insert_resource(WorldSize(Vec2::new(1600.0, 900.0)));
        app.update();
        assert_eq!(view(&mut app), (Vec3::new(123.0, -45.0, 0.0), 2.5));
    }

    #[test]
    fn an_idle_frame_does_not_mark_the_camera_as_changed() {
        #[derive(Resource, Default)]
        struct Changes(usize);
        type CameraMoved = Or<(Changed<Transform>, Changed<Projection>)>;
        let mut app = headless();
        app.init_resource::<Changes>().add_systems(
            Last,
            |cameras: Query<(), CameraMoved>, mut changes: ResMut<Changes>| {
                changes.0 += cameras.iter().count()
            },
        );
        // The first run of a new system sees the camera itself as new.
        app.update();
        app.world_mut().resource_mut::<Changes>().0 = 0;
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(app.world().resource::<Changes>().0, 0);
        key_frame(&mut app, KeyCode::KeyF);
        assert_eq!(app.world().resource::<Changes>().0, 1);
    }
}
