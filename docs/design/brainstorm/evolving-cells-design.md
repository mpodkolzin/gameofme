# Evolving single-cell particles in Bevy: design brief

Design notes for extending an existing Bevy particle automaton into an
artificial-life simulation: single-cell agents with a neural-network brain, an
energy budget, heritable genomes, and mutation. Multicellular bonding is out of
scope for now but the design should not block it.

Fit this to the existing code in the repo rather than starting over. Check
`Cargo.toml` for the Bevy version before using any render or compute API, since
those change between releases (0.20 was current as of December 2026).

## Goal

The smallest simulation that shows real evolution: cells that sense food, move,
eat, pay energy costs, split when rich, and die when broke. Fitness is never
computed. A cell that gathers enough energy copies itself with mutation, and
that is the only selection.

## Core loop

Every system in this family is: spatial index → local sensing → per-cell rule →
integrate. Here the per-cell rule is a small neural network whose weights are
inherited.

## Data layout

Store simulation state as structure-of-arrays in a `Resource`, not one entity
per cell. Keep hot data (position, velocity, energy) in tight arrays; the genome
is read only by its owner and can live separately.

```rust
const N_IN: usize = 10;
const N_HID: usize = 8;
const N_OUT: usize = 3;
const N_W: usize = (N_IN + 1) * N_HID + (N_HID + 1) * N_OUT; // 115

struct Genome {
    weights: [f32; N_W],   // brain
    hue: f32,              // neutral lineage marker
    sense_radius: f32,
    max_speed: f32,
    split_energy: f32,
    mut_rate: f32,         // evolvable
    mut_sigma: f32,        // evolvable
}

struct Cells {
    pos: Vec<Vec2>,
    vel: Vec<Vec2>,
    heading: Vec<f32>,
    energy: Vec<f32>,
    age: Vec<u32>,
    genome: Vec<Genome>,
}

struct Food {
    pos: Vec<Vec2>,
    energy: Vec<f32>,
}
```

The network topology is fixed so the genome is fixed-size. That keeps mutation
trivial and lets the data move to a GPU buffer later.

The genome has two kinds of genes:

- **Brain genes (115):** connection weights. No single weight maps to a
  nameable behavior; behavior comes from the whole set.
- **Trait genes (5 to start):** each is one number that directly sets a
  physical property.

## Brain

- **Inputs (10):** food density in three sectors (left, front, right); cell
  density in the same three sectors; hue similarity of the nearest cell; own
  energy (normalized); own speed; constant bias.
- **Hidden:** 8 units, tanh.
- **Outputs (3):** thrust, turn, attack. Leave attack unwired in the first
  version.

Sector densities are preferred over "direction to nearest food" because they
are smooth and come out of the same neighbor pass.

Later additions: one or two recurrent memory values (written each tick, read
the next), and more inputs/outputs as new senses and actions are added.

## Energy budget

Energy is a closed ledger with one inflow.

- **Inflow:** food pellets spawn at a fixed rate. This sets carrying capacity.
- **Gain:** touching a pellet transfers its energy to the cell.
- **Cost per tick:** basal metabolism + k1 · thrust² + k2 · sense_radius².
- **Death:** at zero energy or maximum age. The corpse becomes a pellet holding
  the remaining energy.
- **Reproduction:** when energy exceeds `split_energy`, the cell splits. The
  child takes half the energy and a mutated copy of the genome.

Every tick, sum the energy in cells and pellets and assert that it changes only
by inflow minus metabolic loss. Evolution exploits any accounting leak, so this
check should exist from the first version.

Every trait must have a cost. A free trait gets pushed to its maximum and stops
being a trait.

## Mutation

- Each weight mutates with probability `mut_rate` by Gaussian noise of width
  `mut_sigma`.
- Trait genes mutate the same way, including `mut_rate` and `mut_sigma`
  themselves, clamped to sane ranges.
- Hue takes a small random step at every birth so lineages are visible.
- Rule of thumb: the per-gene rate should stay below about 1 / (number of genes
  that matter). With ~120 genes, start near 0.01.

## Tick order

Run in `FixedUpdate`, decoupled from rendering. Read the previous tick's state,
write the next (double buffer).

1. Rebuild the spatial grid for cells and pellets (uniform grid, cell size =
   maximum sense radius, counting sort so each grid cell is contiguous).
2. Sense: fill each cell's input vector from its neighbors.
3. Think: forward pass per cell. Parallelize with rayon or `par_iter`.
4. Act: apply thrust and turn, integrate, wrap at world edges.
5. Eat, pay metabolism, queue deaths.
6. Queue births.
7. Apply queued deaths and births, then spawn food.

Deferring births and deaths keeps indices stable during the parallel steps.
Use a seeded RNG stream per cell so runs replay exactly.

## Bootstrap

Random brains mostly starve, so the first run usually dies out. Handle it with:

- Dense food and low metabolism at the start; tighten after something survives.
- A population floor: below it, inject mutated copies of random survivors, or
  fresh random genomes if none remain.
- Automatic splitting at the energy threshold, not a brain output.

## Starting parameters

All are starting points to tune.

| Parameter | Value |
|---|---|
| World | 1024 × 1024, toroidal |
| Initial cells | 2,000 |
| Initial pellets | 4,000 |
| Split threshold | 2 × starting energy |
| Mutation rate | 0.01 |
| Mutation sigma | 0.1 |

## Tooling to build alongside

- Headless fast-forward mode (many ticks per frame, no rendering).
- Seeded determinism and the ability to replay a run.
- Metrics logged per N ticks: population, mean energy, mean age, mean
  generation depth, hue distribution, mean of each trait gene.
- Rendering: instanced circles colored by hue.

## Roadmap

1. Cells, pellets, spatial grid, energy ledger with the conservation assert.
2. Brain, sensing, movement. Verify random brains move and starve.
3. Splitting, mutation, population floor. First evolution: food seeking.
4. Trait genes one at a time (see catalog), each with a cost.
5. Attack output and the diet gene: predators and prey.
6. Recurrent memory, pheromone grid, extra inputs and outputs.
7. Environment layers and their coupled traits, in the order given in the
   Environment section.
8. Later: bonds between cells, cell types, developmental genomes.

Add traits one at a time so the effect of each is visible.

## Trait catalog

About 30 trait genes is a practical ceiling for one cell. Pick from these as the
simulation matures.

**Body**
- Size: energy capacity and collision radius; raises metabolism, lowers speed
- Max speed: movement cost grows with speed²
- Turn rate
- Drag or mass
- Armor: less attack damage; constant upkeep, slower

**Sensing**
- Sense radius: upkeep grows with radius²
- Field of view: narrow and long versus wide and short
- Sensitivity to food, to other cells, to chemical signals

**Metabolism**
- Diet: 0 = pellets, 1 = other cells; efficiency on one drops as the other rises
- Digestion efficiency
- Basal metabolic rate
- Dormancy: near-zero cost when food is scarce
- Photosynthesis rate, if light is added as a second energy source

**Combat**
- Attack strength
- Attack range
- Toxin: damages whoever eats this cell
- Toxin resistance

**Life history**
- Split threshold
- Offspring share of energy
- Offspring count per split
- Maturity age
- Maximum lifespan

**Signaling**
- Pheromone emission rate (deposited into a grid others can smell)
- Pheromone channel
- Hue, once it is visible to other cells' sensors

**Evolution**
- Mutation rate
- Mutation size
- Gene transfer: chance to copy a few genes from a neighbor on contact

Diet and size are the highest-value additions after the first five. Traits
tied to terrain, light, and temperature are listed separately under
Environment-coupled traits.

## Environment

Add after the basic food-seeking population is stable. The environment is a
low-resolution grid of fields under the particles, one layer per property. Each
cell does one lookup per layer per tick. Different regions then favor different
trait combinations, which is what splits a population into species.

```rust
struct World {
    terrain: Grid<Terrain>,   // Ground, Water, Rock (static)
    temperature: Grid<f32>,   // changes slowly
    light: Grid<f32>,         // recomputed from time of day
    nutrients: Grid<f32>,     // regrows, gets eaten
    pheromone: Grid<f32>,     // deposited by cells, diffuses and decays
}
```

A 256 × 256 grid over a 1024 × 1024 world is enough.

### Layers

- **Ground and water:** each terrain type sets drag and movement cost. Water
  can carry a current.
- **Solid objects:** rock cells block movement (push the cell out along the
  surface normal, zero that velocity component). Optionally block vision and
  light. Walls create corridors and isolated basins, and isolated populations
  diverge.
- **Temperature:** a scalar field, such as a warm equator and cold poles, or a
  few heat sources. Metabolic cost rises as local temperature moves away from
  the cell's preferred temperature. Optionally scale all activity by
  temperature so cold cells are slow but cheap.
- **Light and day/night:** light is a second energy inflow, harvested through
  a photosynthesis gene. Multiply the light field by a global sine wave for the
  daily cycle. Rocks can cast shadows if light is computed per column.
- **Seasons:** a second, much slower cycle on light and temperature.

### Perception

- Add brain inputs for the local value of each field and, where useful, its
  gradient (which direction is warmer or brighter).
- Make effective sense radius depend on local light:
  `radius * f(light, low_light_gene)`. Without this, darkness costs nothing.
- Do not give cells a time-of-day input at first. See whether cells with
  recurrent memory learn the rhythm.

### Rules

- Each environmental feature must impose a penalty that a trait can relieve.
  A trait with no matching penalty does nothing.
- Dynamic fields (temperature, nutrients, pheromone) need a diffusion step, a
  small blur every tick or every few ticks, plus sources and decay.
- Light is a new energy inflow. Add it to the conservation check.
- Fields are 2D arrays and map directly to textures, for background rendering
  and for a later GPU port.

### What each feature selects for

| Feature | New pressure | What tends to evolve |
|---|---|---|
| Terrain types | Movement specialization | Land and water lineages |
| Solid walls | Isolation | Divergent local species |
| Temperature gradient | Location-dependent costs | Bands of adapted populations |
| Light | Second energy source | Plants versus grazers |
| Day/night | Variation over time | Storage, dormancy, nocturnal hunters |
| Seasons | Long-term variation | Migration, boom-and-bust strategies |

### Order to add

1. Rock walls (no new genes).
2. Light and the photosynthesis gene, then day/night.
3. Ground and water with the aquatic gene.
4. Temperature with preference and tolerance genes.
5. Seasons.

Add one at a time. Each makes survival harder at first, and several at once
will cause extinction.

## Environment-coupled traits

Make each a continuous gene from 0 to 1, not a boolean, so evolution can reach
it in small steps and intermediate forms exist. For a hard ability, threshold
the gene (for example, a cell drowns below 0.3 aquatic).

| Trait | Effect | Trade-off |
|---|---|---|
| Aquatic | Movement efficiency in water | Efficiency on land falls as it rises |
| Low-light vision | Sense radius holds up in darkness | Shorter range or glare in bright light, plus upkeep |
| Heat preference | Temperature of lowest metabolic cost | Costs rise away from it |
| Temperature tolerance | Widens the comfortable band | Lower peak efficiency |
| Insulation | Slows the effect of outside temperature | Slower, overheats in warm zones |
| Photosynthesis | Energy from light | Slower, weaker in a fight |
| Shade tolerance | Photosynthesis works in dim light | Lower output in full light |
| Camouflage | Harder to sense against matching terrain | Works on one terrain only |
| Burrowing | Can pass through or hide in soft ground | Slow and blind while buried |
| Current resistance | Holds position in flowing water | Extra drag everywhere |
| Smell versus sight | Weights chemical sensing over vision | Works in the dark and around walls, but imprecise |
| Fat storage | Larger reserve for nights and winters | Heavier, slower |
| Activity rhythm | Lower metabolism during one phase of the day | Vulnerable while resting |

Three or four environmental axes, each with a matching trait, are enough for
several distinct species to coexist in one run.

## Performance notes

- Neighbor search dominates. The uniform grid with contiguous cells is the
  main optimization.
- CPU with the grid and parallel iteration handles tens of thousands of cells.
- Beyond roughly 100k, move the inner loop to WGSL compute passes. Bevy renders
  through wgpu (Vulkan, DX12, Metal, WebGPU), so there is no CUDA path. Bevy's
  Game of Life compute-shader example and the `bevy_hanabi` crate show how
  compute passes plug into the render graph.
- Settle the design on the CPU first. Births, deaths, and later bonds are
  awkward on the GPU.

## References

- Particle Life / Jeffrey Ventrella's *Clusters*: asymmetric force matrices
  between particle types.
- Particle Lenia and Flow Lenia: field-based rules producing soft creatures.
- ALIEN (github.com/chrxh/alien, GPL v3): bonded particle networks, a neural
  network per cell, developmental genomes, evolvable mutation rates. Study the
  design; the CUDA code does not port to Bevy and the license restricts reuse.
- Karl Sims' evolved virtual creatures and Biomaker CA: developmental genomes.
