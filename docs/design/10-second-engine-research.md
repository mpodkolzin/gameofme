# Milestone 10: research for a second engine (soft bodies)

Research of 2026-12-27 by four researcher agents, summarised by the main session. This is not a
design: the model is the user's choice, and the architect designs after it. "Measured" means a
researcher's throwaway program on one thread of an M1 Pro, not project code. "Inferred" means nobody
showed it.

**Goal:** amoeba-like bodies whose shape is part of the physics.

## Comparison

| Model | Holds together | Crawls | Changes shape | Merges / divides | Asymmetric pair rules | Cost per step |
|---|---|---|---|---|---|---|
| Cellular Potts with Act | yes; can tear without a connectivity test | yes, published, from a local rule | yes, published | no merging / division programmed | no: adhesion is symmetric; chasing needs an extra term | 1.6 ms, 400x400 sites, 100-200 cells (measured) |
| Ring cells (springs, area) | yes, by construction | only with a programmed active term | yes | both programmed | possible | 0.3-5 ms per substep, 1,000-3,000 points (estimate) |
| Phase field, one field per cell | yes | velocity or polarity built in | yes | no merging / division programmed | possible | 0.4 ms for 100 cells in a toy; a real one 2-4 times that (estimate) |
| Particle Lenia | yes, emergent rings | hardly: 0-2 units per 1,000 steps in 2D (measured) | little; some freeze | fuses on contact / division not shown | possible, unpublished | 0.6-2.4 ms at 1,000 particles (measured) |
| Particle life with bonds | chains and small rings | plausible | plausible | plausible | yes, keeps our matrix | about 1.1 ms at 1,000, plus the bonds |
| Reaction-diffusion | spots without a membrane or identity | very slowly | little | spots split, emergent | no types | 0.14 ms, 256x256 (measured) |

## Cellular Potts with the Act extension

- Every site of a grid holds a cell id. The energy is an adhesion cost J(type, type) for unlike
  neighbours, plus penalties for an area and a perimeter away from their targets. A step tries as
  many random copies of an id to a neighbouring site as there are sites; a copy that costs energy
  is accepted with probability exp(-dH/T).
- Act: a site a cell has just taken is active, and this fades over `Max` steps. Copies out of active
  regions are favoured, so a cell keeps pushing where it pushed last. Crawling comes from this;
  no direction is programmed.
- Published values: T 20, area strength 50, perimeter strength 2, J(cell, medium) 20, J(cell, cell)
  100, area 500, perimeter 340. Act strength 200 with Max 20 is amoeboid, Max 80 is
  keratocyte-like, strength 10 gives still, round cells. The paper is not consistent about the
  strength (2,000 in one place). Artistoo's example uses other values.
- Risks: crawling may need a narrow parameter range; cells tear without a connectivity test; the
  square lattice favours some directions. The measured program did not check that cells crawl.
- Sources: https://pmc.ncbi.nlm.nih.gov/articles/PMC4619082/ (Act),
  https://arxiv.org/abs/1609.03832 (sorting), https://github.com/ingewortel/artistoo (MIT).

## Ring cells

- A ring of points with edge springs, bending, an area penalty and contact repulsion. Division,
  fusion and motion are programmed. Active rings whose points push along their own headings are
  published and move persistently, without an area term. Amoeba-like protrusions from a ring were
  not found in any source.
- Risk: a jiggling balloon whose life is visibly scripted. Stiff springs need 2 to 8 substeps.
- Sources: https://arxiv.org/abs/1801.06150, https://arxiv.org/html/2102.03439.

## Particle Lenia

- Each particle descends its own energy, made from a smooth ring-shaped kernel over its neighbours
  and a short repulsion. Membranes form by themselves.
- Measured: rings and stars that spin slowly, drift little, sometimes freeze, and fuse on contact.
  A uniform start breaks into hundreds of small, nearly still pieces.
- Source: https://google-research.github.io/self-organising-systems/particle-lenia/ (notebook
  Apache-2.0). The demo's presets have no stated licence: do not copy them.
- Flow Lenia, a grid field, has better published evidence of lively bodies, but is estimated at tens
  of ms per step on one thread.

## Particle life with bonds

- No published model with membranes that form by themselves was found. A toy (1,000 particles, two
  bonds each) gave mostly rings of 3 to 5; large round rings were rare even with small ones
  forbidden. Noise, angle rules, mixed limits and several species were not tried.
- ALIEN builds its bodies from genomes. Its licence on `develop` is now BSD 3-Clause, not GPL v3 as
  `brainstorm/evolving-cells-design.md` says.

## Phase field and reaction-diffusion

- Phase field: good bodies, but many stiffness values; a toy diverged at dt 0.1 and was stable at
  0.02. Source: https://www.nature.com/articles/srep11745.
- Reaction-diffusion: unlikely to look like a creature.

## For any model

- **Where it goes:** first a standalone prototype crate with its own `[workspace]` table, which may
  use `gameofme-sim` by path. It touches no existing file, so it cannot change the evolution
  fingerprint. Then a thin window of its own. A layer shared with the present app comes last, after
  the milestone 9 runs; the shared part is small (step, step count, world size, restart, picture,
  metrics).
- **Until the milestone 9 runs are done,** leave `crates/sim`, `crates/rules`, `crates/runner`,
  the locked versions and `rules/chasers`, `herds`, `drifters` and `boil` alone.
- **Reusable from the core:** `NeighbourSearch`, `SpatialGrid`, `World`, `Rng`, and a small `Vec2`.
  `rng::chance` is private, and the cluster metrics are tied to `Simulation`.
- **Rule files** of another model must stay out of `rules/`: tests require every file there to be a
  listed particle-life rule set.
- **Determinism:** `exp` and `powf` are not specified to the bit in Rust, so native and web runs may
  differ. A table or our own function avoids it.
- **Measuring life:** whole (largest piece over the cell's area), moving (speed and persistence of
  the centre), deforming (change of elongation and of 4 pi area / perimeter squared). Always run a
  control with the activity at zero, which must score near zero on moving.
