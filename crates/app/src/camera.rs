//! The 2D camera: frames the whole world at start, pans with a left-button drag, zooms with
//! the scroll wheel, and resets with `F`.

use bevy::camera::ScalingMode;
use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::simulation::SimState;

/// The view at scale 1 is this much larger than the world, so the world's edge is visible.
pub const VIEW_MARGIN: f32 = 1.05;
/// Closest zoom: the projection scale never goes below this.
pub const MIN_ZOOM_SCALE: f32 = 0.05;
/// Furthest zoom: the projection scale never goes above this.
pub const MAX_ZOOM_SCALE: f32 = 4.0;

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

/// Spawns the camera and handles pan, zoom and reset.
pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_camera)
            .add_systems(Update, pan_zoom_camera);
    }
}

fn spawn_camera(mut commands: Commands, state: Res<SimState>) {
    let world = state.sim.world();
    let (w, h) = (world.width(), world.height());
    commands.spawn((
        Camera2d,
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::AutoMin {
                min_width: w * VIEW_MARGIN,
                min_height: h * VIEW_MARGIN,
            },
            ..OrthographicProjection::default_2d()
        }),
        Transform::from_xyz(w / 2.0, h / 2.0, 0.0),
    ));
}

fn pan_zoom_camera(
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&mut Transform, &mut Projection), With<Camera2d>>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    state: Res<SimState>,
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
        let offset = pan_offset(cursor_delta, ortho.area.width() / window.width());
        transform.translation.x += offset.x;
        transform.translation.y += offset.y;
    }
    if resetting {
        ortho.scale = 1.0;
        transform.translation.x = state.sim.world().width() / 2.0;
        transform.translation.y = state.sim.world().height() / 2.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simulation::{SimConfig, SimPlugin};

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

    #[test]
    fn exactly_one_camera_is_spawned_centred_on_the_world() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .add_plugins(SimPlugin {
                config: SimConfig {
                    particles: 10,
                    ..SimConfig::default()
                },
                seed: 1,
                rules: None,
            })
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
            .add_plugins((
                SimPlugin {
                    config: SimConfig {
                        particles: 10,
                        ..SimConfig::default()
                    },
                    seed: 1,
                    rules: None,
                },
                CameraPlugin,
            ));
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.update();
        refresh_projection(&mut app);
        app
    }

    /// Recomputes the projection's area for the window, as Bevy's camera system does each
    /// frame in the real app: 1680x945 world units at scale 1.
    fn refresh_projection(app: &mut App) {
        use bevy::camera::CameraProjection;
        let world = app.world_mut();
        let mut projection = world
            .query_filtered::<&mut Projection, With<Camera2d>>()
            .single_mut(world)
            .expect("exactly one Camera2d");
        let Projection::Orthographic(ortho) = &mut *projection else {
            panic!("the camera is not orthographic");
        };
        ortho.update(1280.0, 720.0);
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
        refresh_projection(&mut app);
        // 840 world units across 1280 pixels: 0.65625 world units per pixel.
        set_cursor(&mut app, Some(Vec2::new(100.0, 100.0)));
        hold_left_button(&mut app, true);
        app.update();
        set_cursor(&mut app, Some(Vec2::new(116.0, 108.0)));
        app.update();
        assert_eq!(view(&mut app), (Vec3::new(789.5, 455.25, 0.0), 0.5));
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
}
