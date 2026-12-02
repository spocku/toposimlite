# Stage 5 results: impact and breaking

Measured 2 December 2026 on an i5-13450HX with an RTX 5050 Laptop GPU, plugged in, Windows 11, other apps open, window 1750 x 1025 pixels on the laptop's 165 Hz screen.

![Charpy on aluminium 6061-T6](../images/stage-5-charpy.png)
![Test to Failure](../images/stage-5-failure.png)
![Free fall](../images/stage-5-free-fall.png)

## What works

An explicit impact engine and four tests in the Tests tab:

| Test | Gives | Time in the walk-through |
|---|---|---|
| Free fall | Impact speed, contact force and time, deceleration, peak stress, plastic strain, damage, rebound | 6 s (1 m drop of the 200 x 100 x 50 mm example) |
| Charpy | Absorbed energy, the same on a coarser mesh, striker force against time and movement, whether it broke | 288 s (Normal mesh, with the coarser check) |
| Izod | The same on the ISO 180 specimen clamped in a vice | 599 s |
| Test to Failure | Load and movement to the break, energy to break, where it broke, a check that the pull was slow enough | 27 s |

Each run reports the material's own energies (stored, plastic, breaking, movement), the work the contacts did, the share of energy it cannot account for, the mass added to tiny elements and the elements removed. A run that went unstable, or misses the balance by more than 10 %, is marked NOT VALID.

## The engine

Central differences on four-node tetrahedra from the stage 3 mesh, 64-bit, on the processor:

- each element follows its own rotation, so spinning or swinging parts carry no false stress;
- pressure is averaged over the corners of each element, so plastic flow does not lock the elements;
- Johnson-Cook strain-rate strengthening when the material has rate data;
- breaking by element removal once the fracture energy `(1 - nu^2) K_IC^2 / E` is used up over the element size, so the energy to break does not depend on the mesh;
- the step size follows the deforming elements; badly crushed elements are removed; a run where any point moves faster than a tenth of the wave speed is stopped;
- rigid floor, anvils and strikers with friction.

## Walk-through numbers (aluminium 6061-T6)

| | Result |
|---|---|
| Free fall, 1 m | 4.43 m/s at impact (sqrt(2 g h)), contact 42 microseconds, peak 666 kN, rebound 84 % of the impact speed, no yielding, 0.2 % unexplained |
| Charpy | 26.6 J absorbed, 33.0 J on the coarser mesh (19 % apart), broke at the notch, peak 9.6 kN, 2.8 % unexplained |
| Izod | 5.4 J of the 5.5 J pendulum: the app warns to use a bigger one (ISO 180 is a plastics test; metals take far more) |
| Test to Failure | broke in the middle at 1.89 MN, 30 kJ to break, movement energy 0.7 % of stored energy (slow enough), 0.02 % unexplained |
| Interface while impacts run | 0 of 151,447 frames over 16 ms |

No independently sourced Charpy value for 6061-T6 could be found and read, so the absolute energies are not validated. They are labelled estimates for comparing parts tested the same way.

## Speed

7.5 ms per step on a 70,800-element Charpy-sized block: 9.4 million element steps per second. Threads beyond four barely help (one thread 15.4 ms, eight 7.6 ms): memory bandwidth is the limit. Changes that helped: rotation refined from the last step, buffers kept between steps, all element results written in parallel (11.7 to 7.5 ms). A graphics-card version is the real fix and is not done.

## Correctness checks

182 automatic tests. Stage 5's own: polar rotation and its refinement; a spinning part keeps its shape and carries no stress; a bar hitting a wall rebounds after 2 L / c with its momentum reversed; a slowly pulled bar follows the flow curve within 6 %; a notched bar breaks in its neck with the energy balance kept; four times the fracture energy takes clearly more work to break; free fall rebounds elastically at exactly sqrt(2 g h); in Charpy the contact work on the bar matches the striker's loss within 10 %; Izod and Test to Failure run and stay valid.

**Deliberate-bug check:** 11 bugs put in one at a time. The first round missed 5, and finding why exposed four weak tests:

- without rotation tracking the spinning part simply drifted apart without stress, so the old stress check passed; the test now checks the part keeps its shape;
- tests did not check a run finished or that nothing was removed; they do now;
- "never breaks" passed because crushed elements counted as broken; only elements broken through count now;
- ignoring the fracture energy passed; the toughness test now catches it.

After the fixes 9 of 11 are caught. Not caught: turning off the shared pressure (locking only shows as extra stiffness in slow plastic bending, which takes minutes to test) and weaker mass scaling (harmless: the step size adapts, the run is just slower).

## Problems found and fixed during the stage

- Averaging the deformation itself (F-bar) gave forces that are not the derivative of any energy: a pulled bar blew up. Replaced by averaging the pressure.
- Elements that softened before removal gathered all the strain and blew up the run. Replaced by full strength until the fracture energy is used.
- The first energy check compared kinetic energy with the work of the forces, which always balances; it now uses the material's own energies, which do not balance when a run blows up.
- The checker that puts bugs in counted a linker error as a missed bug; it now reports build failures separately.

## Known limits

- **Slow:** Charpy about 5 minutes, Izod about 10, on the processor.
- **Unexplained energy:** a correct run with 30 to 50 % strain in a neck misses by about 5 %, because the law is small-strain in each element's turned frame. The spec's 5 % limit became a warning at 5 % and NOT VALID at 10 %.
- **Notch root not resolved:** elements are 1 to 1.25 mm against a 0.25 mm root; the coarser-mesh check shows 16 to 19 % change.
- **Strikers are round bars:** the striker's 30 degree faces are not modelled, only its tip radius.
- **Charpy and Izod on the drawn part** ("custom part" impacts) are not done; only the standard specimens.
- **Materials:** only aluminium 6061-T6 and titanium Ti-6Al-4V have both elongation and toughness; structural steel cannot be broken; no plastic in the library has the data for Izod.
- **No self-contact:** pieces pass through each other.
- The Izod notch angle (45 degrees) comes from a figure that could not be read.
- No fresh reviewer: the author reviewed this stage.

## Sources for the test pieces

- ISO 148:1983, Steel - Charpy impact test (V-notch), tables 1 and 3, as published in a copy hosted by SSAB.
- ISO 180:1993, Plastics - Determination of Izod impact strength, sections 5 and 6 and table 2, from the free preview hosted by iTeh Standards.
