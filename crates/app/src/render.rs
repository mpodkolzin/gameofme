//! Draws the particles: one mesh, rebuilt every frame from the core's position and colour
//! slices, plus a backdrop that shows where the toroidal world is.
//!
//! Core coordinates are used as Bevy world coordinates unchanged. Nothing here moves a
//! particle or wraps a coordinate.

use std::f32::consts::TAU;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use gameofme_sim::Particles;

use crate::simulation::{SimState, restart_on_key};

/// Radius of a drawn particle, in world units.
pub const PARTICLE_RADIUS: f32 = 4.0;
/// Sides of the polygon drawn for a particle. An octagon reads as a disc at this size.
pub const PARTICLE_SIDES: usize = 8;

/// Linear RGBA for a species: hue = 360 * colour / colours, saturation 0.9, lightness 0.6.
///
/// `colours == 0` is treated as 1 so the hue stays finite.
pub fn species_colour(colour: u8, colours: usize) -> [f32; 4] {
    let hue = 360.0 * f32::from(colour) / colours.max(1) as f32;
    Color::hsl(hue, 0.9, 0.6).to_linear().to_f32_array()
}

/// Vertex buffers for every particle, ready to hand to a triangle-list mesh.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ParticleGeometry {
    /// `sides` vertices per particle, z = 0.
    pub positions: Vec<[f32; 3]>,
    /// One colour per vertex.
    pub colours: Vec<[f32; 4]>,
    /// `(sides - 2) * 3` indices per particle.
    pub indices: Vec<u32>,
}

/// Turns particle state into a polygon per particle.
///
/// Vertex `k` of a particle at `p` sits at `p + radius * (cos, sin)(TAU * k / sides)`; the
/// polygon is a triangle fan around vertex 0. With fewer than 3 sides there are vertices but
/// no triangles.
pub fn particle_geometry(
    particles: &Particles,
    colours: usize,
    radius: f32,
    sides: usize,
) -> ParticleGeometry {
    let count = particles.len();
    let triangles = sides.saturating_sub(2);
    let mut geometry = ParticleGeometry {
        positions: Vec::with_capacity(count * sides),
        colours: Vec::with_capacity(count * sides),
        indices: Vec::with_capacity(count * triangles * 3),
    };
    let offsets: Vec<(f32, f32)> = (0..sides)
        .map(|k| {
            let angle = TAU * k as f32 / sides as f32;
            (radius * angle.cos(), radius * angle.sin())
        })
        .collect();

    let species = particles.positions().iter().zip(particles.colours());
    for (i, (position, &colour)) in species.enumerate() {
        let rgba = species_colour(colour, colours);
        for &(dx, dy) in &offsets {
            geometry
                .positions
                .push([position.x + dx, position.y + dy, 0.0]);
            geometry.colours.push(rgba);
        }
        let base = (i * sides) as u32;
        for k in 1..=triangles as u32 {
            geometry.indices.extend([base, base + k, base + k + 1]);
        }
    }
    geometry
}

/// Marks the entity whose mesh holds all the particles.
#[derive(Component)]
pub struct ParticleMesh;

/// Spawns the backdrop and the particle mesh, and refreshes the mesh every frame.
pub struct RenderPlugin;

impl Plugin for RenderPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_scene)
            // After the restart, so the frame that handles `R` already draws the new simulation.
            .add_systems(Update, update_particle_mesh.after(restart_on_key));
    }
}

fn spawn_scene(
    mut commands: Commands,
    state: Res<SimState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    let world = state.sim.world();
    let (w, h) = (world.width(), world.height());

    // Backdrop: the extent of the world, behind the particles.
    commands.spawn((
        Sprite::from_color(Color::BLACK, Vec2::new(w, h)),
        Transform::from_xyz(w / 2.0, h / 2.0, -1.0),
    ));

    // `from_color` gives an opaque material; white leaves the vertex colours unchanged.
    // `NoFrustumCulling` saves recomputing the bounding box of a mesh that changes each frame.
    commands.spawn((
        ParticleMesh,
        Mesh2d(meshes.add(Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        ))),
        MeshMaterial2d(materials.add(ColorMaterial::from_color(Color::WHITE))),
        NoFrustumCulling,
    ));
}

fn update_particle_mesh(
    state: Res<SimState>,
    handle: Single<&Mesh2d, With<ParticleMesh>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Some(mut mesh) = meshes.get_mut(&handle.0) else {
        return;
    };
    let geometry = particle_geometry(
        state.sim.particles(),
        state.sim.rules().colours(),
        PARTICLE_RADIUS,
        PARTICLE_SIDES,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, geometry.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, geometry.colours);
    mesh.insert_indices(Indices::U32(geometry.indices));
}

#[cfg(test)]
mod tests {
    use bevy::mesh::VertexAttributeValues;
    use bevy::sprite_render::AlphaMode2d;
    use bevy::time::TimeUpdateStrategy;

    use super::*;
    use crate::simulation::{SimConfig, SimPlugin, build_simulation};

    fn config(particles: usize) -> SimConfig {
        SimConfig {
            particles,
            ..SimConfig::default()
        }
    }

    fn sample(particles: usize) -> Particles {
        build_simulation(&config(particles), 5)
            .unwrap()
            .particles()
            .clone()
    }

    #[test]
    fn six_species_get_six_distinct_colours() {
        let palette: Vec<[f32; 4]> = (0..6).map(|c| species_colour(c, 6)).collect();
        for (i, a) in palette.iter().enumerate() {
            for b in &palette[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn species_colours_are_opaque_and_in_range() {
        for colours in [1, 6, 256] {
            for colour in 0..=u8::MAX {
                let rgba = species_colour(colour, colours);
                assert_eq!(rgba[3], 1.0);
                for component in rgba {
                    assert!(component.is_finite());
                    assert!((0.0..=1.0).contains(&component), "{rgba:?}");
                }
            }
        }
    }

    #[test]
    fn species_colour_of_zero_colours_does_not_panic() {
        let rgba = species_colour(0, 0);
        assert_eq!(rgba, species_colour(0, 1));
        assert!(rgba.iter().all(|c| c.is_finite()));
    }

    #[test]
    fn first_species_is_red() {
        // Hue 0 at saturation 0.9, lightness 0.6: red dominant, green equal to blue.
        let [r, g, b, _] = species_colour(0, 6);
        assert!(r > 0.9, "r = {r}");
        assert!(g < 0.1 && (g - b).abs() < 1e-6, "g = {g}, b = {b}");
    }

    #[test]
    fn geometry_has_the_expected_lengths() {
        let particles = sample(37);
        for sides in [3, 8, 12] {
            let g = particle_geometry(&particles, 6, 4.0, sides);
            assert_eq!(g.positions.len(), 37 * sides);
            assert_eq!(g.colours.len(), 37 * sides);
            assert_eq!(g.indices.len(), 37 * (sides - 2) * 3);
        }
    }

    #[test]
    fn geometry_indices_stay_inside_the_vertex_buffer() {
        let g = particle_geometry(&sample(37), 6, 4.0, 8);
        let vertices = g.positions.len() as u32;
        assert!(g.indices.iter().all(|&index| index < vertices));
    }

    #[test]
    fn geometry_triangles_fan_around_each_particles_first_vertex() {
        let g = particle_geometry(&sample(3), 6, 4.0, 8);
        assert_eq!(&g.indices[..6], &[0, 1, 2, 0, 2, 3]);
        assert_eq!(&g.indices[15..21], &[0, 6, 7, 8, 9, 10]);
        for (particle, chunk) in g.indices.chunks(18).enumerate() {
            let base = particle as u32 * 8;
            assert!(chunk.iter().all(|&i| (base..base + 8).contains(&i)));
        }
    }

    #[test]
    fn geometry_vertices_sit_on_a_circle_around_the_particle() {
        let particles = sample(37);
        let radius = 4.0;
        let g = particle_geometry(&particles, 6, radius, 8);
        for (i, p) in particles.positions().iter().enumerate() {
            for vertex in &g.positions[i * 8..(i + 1) * 8] {
                let distance = (vertex[0] - p.x).hypot(vertex[1] - p.y);
                assert!((distance - radius).abs() < 1e-3, "distance {distance}");
                assert_eq!(vertex[2], 0.0);
            }
            // Vertex 0 is at angle 0.
            assert_eq!(g.positions[i * 8], [p.x + radius, p.y, 0.0]);
        }
    }

    #[test]
    fn geometry_vertex_colours_match_the_species() {
        let particles = sample(37);
        let g = particle_geometry(&particles, 6, 4.0, 8);
        for (i, &colour) in particles.colours().iter().enumerate() {
            for rgba in &g.colours[i * 8..(i + 1) * 8] {
                assert_eq!(*rgba, species_colour(colour, 6));
            }
        }
    }

    #[test]
    fn geometry_of_no_particles_is_empty() {
        let g = particle_geometry(&Particles::default(), 6, 4.0, 8);
        assert_eq!(g, ParticleGeometry::default());
    }

    #[test]
    fn geometry_with_too_few_sides_has_no_triangles() {
        let particles = sample(5);
        for sides in 0..3 {
            let g = particle_geometry(&particles, 6, 4.0, sides);
            assert_eq!(g.positions.len(), 5 * sides);
            assert_eq!(g.colours.len(), 5 * sides);
            assert!(g.indices.is_empty());
        }
    }

    fn headless(particles: usize) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(Assets::<Mesh>::default())
            .insert_resource(Assets::<ColorMaterial>::default())
            .add_plugins((
                SimPlugin {
                    config: config(particles),
                    seed: 7,
                    rules: None,
                },
                RenderPlugin,
            ));
        app
    }

    fn particle_mesh(app: &mut App) -> Mesh {
        let world = app.world_mut();
        let handle = world
            .query_filtered::<&Mesh2d, With<ParticleMesh>>()
            .single(world)
            .expect("exactly one particle mesh entity")
            .0
            .clone();
        world
            .resource::<Assets<Mesh>>()
            .get(&handle)
            .expect("the particle mesh asset exists")
            .clone()
    }

    #[test]
    fn particle_mesh_is_filled_from_the_simulation() {
        let mut app = headless(50);
        app.update();
        app.update();
        let mesh = particle_mesh(&mut app);
        assert_eq!(mesh.count_vertices(), 50 * 8);
        assert_eq!(mesh.indices().map(|indices| indices.len()), Some(50 * 18));
    }

    #[test]
    fn particle_mesh_follows_the_simulation() {
        let mut app = headless(50);
        app.insert_resource(TimeUpdateStrategy::FixedTimesteps(1));
        for _ in 0..5 {
            app.update();
        }
        let mesh = particle_mesh(&mut app);
        let state = app.world().resource::<SimState>();
        assert_eq!(state.sim.step_count(), 4);
        let expected = particle_geometry(state.sim.particles(), 6, PARTICLE_RADIUS, PARTICLE_SIDES);
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions are missing or not Float32x3");
        };
        let Some(VertexAttributeValues::Float32x4(colours)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("colours are missing or not Float32x4");
        };
        assert_eq!(positions, &expected.positions);
        assert_eq!(colours, &expected.colours);
    }

    #[test]
    fn scene_has_a_backdrop_the_size_of_the_world() {
        let mut app = headless(50);
        app.update();
        let world = app.world_mut();
        let (sprite, transform) = world
            .query::<(&Sprite, &Transform)>()
            .single(world)
            .expect("exactly one backdrop sprite");
        assert_eq!(sprite.custom_size, Some(Vec2::new(1600.0, 900.0)));
        assert_eq!(sprite.color, Color::BLACK);
        assert_eq!(transform.translation, Vec3::new(800.0, 450.0, -1.0));
    }

    #[test]
    fn particle_material_is_opaque_white() {
        let mut app = headless(50);
        app.update();
        let world = app.world_mut();
        let handle = world
            .query_filtered::<&MeshMaterial2d<ColorMaterial>, With<ParticleMesh>>()
            .single(world)
            .expect("the particle mesh entity has a colour material")
            .0
            .clone();
        let materials = world.resource::<Assets<ColorMaterial>>();
        let material = materials.get(&handle).expect("the material asset exists");
        // White leaves the vertex colours unchanged; opaque needs no blending.
        assert_eq!(material.color, Color::WHITE);
        assert_eq!(material.alpha_mode, AlphaMode2d::Opaque);
        assert!(material.texture.is_none());
    }
}
