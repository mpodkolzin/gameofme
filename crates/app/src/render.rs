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
use bevy::sprite_render::AlphaMode2d;
use gameofme_sim::Particles;

use crate::simulation::{SimState, SimWrites};

/// Radius of a particle's solid disc, in world units. The halo reaches further; see [`RINGS`].
pub const PARTICLE_RADIUS: f32 = 4.0;
/// Sides of the polygons drawn for a particle. Sixteen still read as round when zoomed in.
pub const PARTICLE_SIDES: usize = 16;

/// One ring of vertices around a particle's centre. Colours blend smoothly between rings.
struct Ring {
    /// Distance from the centre, in particle radii.
    radius: f32,
    /// How far the species colour is mixed towards white, 0 to 1.
    white: f32,
    /// Opacity, 0 to 1.
    alpha: f32,
}

/// White mixed in at the centre of a particle, so it looks lit from within.
const CENTRE_WHITE: f32 = 0.75;

/// The look of a particle, from the inside out: a solid disc that is bright in the middle
/// (rings 0 and 1), then a halo that fades to nothing (rings 2 to 5). The disc ends and the
/// halo starts at the same radius, which keeps the disc's edge crisp.
const RINGS: [Ring; 6] = [
    Ring {
        radius: 0.5,
        white: 0.2,
        alpha: 1.0,
    },
    Ring {
        radius: 1.0,
        white: 0.0,
        alpha: 1.0,
    },
    Ring {
        radius: 1.0,
        white: 0.0,
        alpha: 0.3,
    },
    Ring {
        radius: 1.4,
        white: 0.0,
        alpha: 0.07,
    },
    Ring {
        radius: 1.8,
        white: 0.0,
        alpha: 0.015,
    },
    Ring {
        radius: 2.4,
        white: 0.0,
        alpha: 0.0,
    },
];

/// Vertices per particle: the centre, then each ring in turn.
const PARTICLE_VERTICES: usize = 1 + RINGS.len() * PARTICLE_SIDES;
/// Indices per particle for the halo: three bands of quads.
const HALO_INDICES: usize = 3 * 6 * PARTICLE_SIDES;
/// Indices per particle for the disc: a fan around the centre and one band of quads.
const DISC_INDICES: usize = (3 + 6) * PARTICLE_SIDES;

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
    /// [`PARTICLE_VERTICES`] vertices per particle, z = 0.
    pub positions: Vec<[f32; 3]>,
    /// One colour per vertex.
    pub colours: Vec<[f32; 4]>,
    /// Every particle's halo, then every particle's disc.
    pub indices: Vec<u32>,
}

/// `rgba` mixed towards white by `white`, with its opacity replaced by `alpha`.
fn shade([r, g, b, _]: [f32; 4], white: f32, alpha: f32) -> [f32; 4] {
    let mix = |c: f32| c + (1.0 - c) * white;
    [mix(r), mix(g), mix(b), alpha]
}

/// Indices of the quads between ring `inner` and the ring after it, for a particle whose
/// first vertex is 0.
fn band(inner: usize) -> impl Iterator<Item = u32> {
    let vertex = |ring: usize, k: usize| (1 + ring * PARTICLE_SIDES + k % PARTICLE_SIDES) as u32;
    (0..PARTICLE_SIDES).flat_map(move |k| {
        let (a, b) = (vertex(inner, k), vertex(inner, k + 1));
        let (c, d) = (vertex(inner + 1, k), vertex(inner + 1, k + 1));
        [a, c, d, a, d, b]
    })
}

/// Turns particle state into a shaded disc with a halo per particle, as [`RINGS`] describes.
///
/// Triangles are drawn in index order, so listing all the halos before all the discs keeps a
/// halo from ever veiling a neighbour's disc.
pub fn particle_geometry(particles: &Particles, colours: usize, radius: f32) -> ParticleGeometry {
    let count = particles.len();
    let mut geometry = ParticleGeometry {
        positions: Vec::with_capacity(count * PARTICLE_VERTICES),
        colours: Vec::with_capacity(count * PARTICLE_VERTICES),
        indices: Vec::with_capacity(count * (HALO_INDICES + DISC_INDICES)),
    };
    let circle: [(f32, f32); PARTICLE_SIDES] = std::array::from_fn(|k| {
        let (sin, cos) = (TAU * k as f32 / PARTICLE_SIDES as f32).sin_cos();
        (radius * cos, radius * sin)
    });

    let species = particles.positions().iter().zip(particles.colours());
    for (position, &colour) in species {
        let rgba = species_colour(colour, colours);
        geometry.positions.push([position.x, position.y, 0.0]);
        geometry.colours.push(shade(rgba, CENTRE_WHITE, 1.0));
        for ring in &RINGS {
            let shaded = shade(rgba, ring.white, ring.alpha);
            for &(dx, dy) in &circle {
                geometry.positions.push([
                    position.x + ring.radius * dx,
                    position.y + ring.radius * dy,
                    0.0,
                ]);
                geometry.colours.push(shaded);
            }
        }
    }

    let sides = PARTICLE_SIDES as u32;
    let halo: Vec<u32> = (2..5).flat_map(band).collect();
    let disc: Vec<u32> = (0..sides)
        .flat_map(|k| [0, 1 + k, 1 + (k + 1) % sides])
        .chain(band(0))
        .collect();
    for part in [halo, disc] {
        for particle in 0..count {
            let base = (particle * PARTICLE_VERTICES) as u32;
            geometry.indices.extend(part.iter().map(|&i| base + i));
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
            // After the writes, so the frame that handles `R` already draws the new simulation.
            .add_systems(Update, update_particle_mesh.after(SimWrites));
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

    // White leaves the vertex colours unchanged; blending lets the halos fade out.
    // `NoFrustumCulling` saves recomputing the bounding box of a mesh that changes each frame.
    commands.spawn((
        ParticleMesh,
        Mesh2d(meshes.add(Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        ))),
        MeshMaterial2d(materials.add(ColorMaterial {
            color: Color::WHITE,
            alpha_mode: AlphaMode2d::Blend,
            ..default()
        })),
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
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, geometry.positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, geometry.colours);
    mesh.insert_indices(Indices::U32(geometry.indices));
}

#[cfg(test)]
mod tests {
    use bevy::mesh::VertexAttributeValues;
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
        let g = particle_geometry(&sample(37), 6, 4.0);
        assert_eq!(g.positions.len(), 37 * PARTICLE_VERTICES);
        assert_eq!(g.colours.len(), 37 * PARTICLE_VERTICES);
        assert_eq!(g.indices.len(), 37 * (HALO_INDICES + DISC_INDICES));
    }

    #[test]
    fn every_triangle_belongs_to_one_particle_and_is_counter_clockwise() {
        let g = particle_geometry(&sample(37), 6, 4.0);
        for triangle in g.indices.chunks(3) {
            let particle = triangle[0] as usize / PARTICLE_VERTICES;
            assert!(particle < 37);
            for &i in triangle {
                assert_eq!(i as usize / PARTICLE_VERTICES, particle);
            }
            let [a, b, c] = [0, 1, 2].map(|i| g.positions[triangle[i] as usize]);
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            assert!(area > 0.0, "area {area}");
        }
    }

    #[test]
    fn all_halos_are_drawn_before_any_disc() {
        let g = particle_geometry(&sample(37), 6, 4.0);
        let (halos, discs) = g.indices.split_at(37 * HALO_INDICES);
        assert!(halos.iter().all(|&i| g.colours[i as usize][3] < 1.0));
        assert!(discs.iter().all(|&i| g.colours[i as usize][3] == 1.0));
    }

    #[test]
    fn geometry_vertices_sit_on_rings_around_the_particle() {
        let particles = sample(37);
        let radius = 4.0;
        let g = particle_geometry(&particles, 6, radius);
        for (p, vertices) in particles
            .positions()
            .iter()
            .zip(g.positions.chunks(PARTICLE_VERTICES))
        {
            assert_eq!(vertices[0], [p.x, p.y, 0.0]);
            for (ring, circle) in RINGS.iter().zip(vertices[1..].chunks(PARTICLE_SIDES)) {
                for vertex in circle {
                    let distance = (vertex[0] - p.x).hypot(vertex[1] - p.y);
                    assert!((distance - ring.radius * radius).abs() < 1e-3);
                }
            }
        }
    }

    #[test]
    fn disc_edge_has_the_species_colour_and_the_halo_fades_out() {
        let particles = sample(37);
        let g = particle_geometry(&particles, 6, 4.0);
        for (&colour, vertices) in particles
            .colours()
            .iter()
            .zip(g.colours.chunks(PARTICLE_VERTICES))
        {
            // Ring 1 is the edge of the disc: the colour the panel shows for the species.
            let edge = &vertices[1 + PARTICLE_SIDES..1 + 2 * PARTICLE_SIDES];
            assert!(edge.iter().all(|&c| c == species_colour(colour, 6)));
            let rim = &vertices[PARTICLE_VERTICES - PARTICLE_SIDES..];
            assert!(rim.iter().all(|c| c[3] == 0.0));
        }
    }

    #[test]
    fn geometry_of_no_particles_is_empty() {
        let g = particle_geometry(&Particles::default(), 6, 4.0);
        assert_eq!(g, ParticleGeometry::default());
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
        assert_eq!(mesh.count_vertices(), 50 * PARTICLE_VERTICES);
        assert_eq!(
            mesh.indices().map(|indices| indices.len()),
            Some(50 * (HALO_INDICES + DISC_INDICES))
        );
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
        let expected = particle_geometry(state.sim.particles(), 6, PARTICLE_RADIUS);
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
    fn particle_material_is_white_and_blended() {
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
        // White leaves the vertex colours unchanged; the halos need blending.
        assert_eq!(material.color, Color::WHITE);
        assert_eq!(material.alpha_mode, AlphaMode2d::Blend);
        assert!(material.texture.is_none());
    }
}
