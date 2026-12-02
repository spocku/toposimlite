# Stage 4: static virtual tests, fatigue and fracture prediction

**Goal:** run tension, compression, suspended, rotation and buckling tests on the drawn or optimized part, and predict fatigue life and crack paths, with every number traceable to a method and its limits.

**Spec:** `docs/superpowers/specs/2026-12-01-toposimlite-design.md` (Results, Virtual tests, Build order item 4).

## Rulings

- **One engine for slow loads:** the stage 3 curved 10-node tetrahedral mesh, 64-bit, on the processor. Nonlinear tests use small-strain J2 plasticity with a return map and a consistent tangent, load stepping and Newton iterations.
- **Tests register once** (`topo_tests::registry`). Each test states its settings, what material data it needs, and returns rows, curves, a coloured mesh, warnings and assumptions. The app builds the form and the results page from that, so a new test needs no interface code.
- **Missing data switches a test off** with the reason; nothing is invented.
- **Tension:** grips at both ends of the longest axis, displacement ramp; engineering stress-strain from the smallest section and grip distance (shown), yield by 0.2 % offset, highest stress, the material curve against the most strained point, the smallest section, and a predicted break from the material's elongation.
- **Compression:** rigid platens with friction; curve, stiffness, yield, peak; stops with a message when separate struts touch (no self-contact yet).
- **Suspended:** hang from chosen points under self-weight plus hung masses; reactions must equal the weight.
- **Rotation:** spin about an axis at a chosen rpm; stress, growth in radius, yield rpm, burst estimate by the mean hoop stress.
- **Buckling:** linear eigenvalue with geometric stiffness; first load factor and shape.
- **Fatigue:** Basquin stress-life, Goodman mean-stress correction, surface factor, chosen load ratio; critical points, life and safety factor; outside its range when the part yields.
- **Fracture prediction (A):** start at ranked tension hotspots, step normal to the largest principal tension; critical crack length from toughness; Paris-law growth life. Fracture simulation (B) is stage 5.
- Fatigue and fracture numbers come only from the curved final-shape mesh, never the cubes.

## Tasks

- [x] 1 `solver`: plasticity (return map, consistent tangent), buckling, rigid platens
- [x] 2 `tests`: registry, rig, the seven tests, each checked against theory (plastic bar, thick spinning disk, hanging bar weight, Euler column, Goodman, Paris integral)
- [ ] 3 `app`: Tests tab (list, form, run, progress, stop, rows, curves, coloured part, crack paths); each result gets its own picture
- [ ] 4 Deliberate-bug check, full test run, walk-through of every test on screen 1
- [ ] 5 Results, documents, merge, tag
