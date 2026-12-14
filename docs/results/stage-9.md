# Stage 9 results: the 3D workbench (version 2.0)

![A bracket made from features, analysed](../images/stage-9-stress.png)
![Sketch with dimensions and relations](../images/stage-9-sketch.png)
![A force along a picked edge, turned 30 degrees into the face](../images/stage-9-load-at-an-angle.png)
![Charpy playing back, held at the striker's highest force](../images/stage-9-charpy.png)
![Report tab: the project's studies, ticked for the report](../images/stage-9-report.png)
![Home screen](../images/stage-9-home.png)
![A fillet being edited](../images/stage-9-modelling.png)
![Optimization with the live graph](../images/stage-9-live-graph.png)
![Hidden lines in the Amber theme](../images/stage-9-hidden-lines.png)

The pictures are in the Amber theme, the default from 2.0 (`--theme Amber` on the walk).

Measured on the development laptop (NVIDIA RTX 5050 Laptop GPU, 16 processor threads),
14 December 2026. Release build.

## What was asked, and what was done

| Asked | Now |
|---|---|
| A layout like professional CAD | Menu bar, Command bar with seven tabs, Feature tree that becomes Properties, view toolbar, view cube, triad, status bar, light Workbench theme |
| Model a real part in 3D | Sketches with dimensions, relations and an under / fully / over defined status; extrude, cut, revolve, sweep, loft, fillet, chamfer, shell, hole, patterns, mirror, planes; edit, suppress, reorder and delete in the tree |
| Loads anywhere, any direction | Fixtures and loads picked on faces, edges and points in the 3D view from any side; a force along a picked edge, tilted, or normal to a picked face |
| Results like a professional package | Blue-to-red fringe plot, smooth or banded, legend with the yield strength, probe |
| Watch the tests | Tests play back in the view with the rig drawn; statics tests are labelled as a load ramp |
| Graphs while running | Optimization objective and volume per step; test curves drawn as the run goes, with the played moment marked |
| Library and reports | Home screen with recent work; each project keeps its studies; a report holds only the ticked ones |
| Examples | Three parts made from features: Bracket with holes, Flanged shaft, Shelled box |

## Rebuild times

A model rebuild solves every sketch, evaluates the feature tree as a distance field and meshes
it by dual contouring at 160 cells along the longest side. Times from the `topo-cad` tests,
run one at a time (`cargo test --release -p topo-cad -- --test-threads=1 --nocapture`), three
runs each:

| Model | Triangles | Rebuild |
|---|---|---|
| 40 x 20 x 10 mm box (sketch and extrude) | 89 600 | 62-66 ms |
| Bar with a pattern of 50 holes | | 57-60 ms |
| Bracket with holes (L extrude, fillet, two holes) | 120 976 | 154-163 ms |
| Flanged shaft (revolve, counterbored hole, circular pattern of 6) | 149 620 | 158-171 ms |
| Shelled box (extrude, shell open at the top) | 177 376 | 177-182 ms |

The examples' volumes are within 0.2 % of the values worked out by hand from their dimensions
(the test allows 3 %): bracket 23.83 cm3, shaft 61.46 cm3, box 32.08 cm3.

## The walk

`toposimlite --shots <folder> --walk workbench` opens the home screen, starts a part, sketches a
60 x 40 mm rectangle, extrudes it 20 mm, fillets a side edge, fixes the left face, pushes on the
back face along its top edge turned 30 degrees into the face (800 N), analyses it, opens the
Bracket with holes example and presses Analyze at once, runs Charpy on the 3D cantilever in
aluminium 6061-T6 and holds the playback at the striker's highest force, optimizes with the live
graph showing, and ends on the Report tab.

The walk was run six times on 14 December. Runs 1 to 4 were made before the fixes below and
their numbers are not kept here. Runs 5 and 6 are the release build as committed; the
pictures are from run 5. In both, every step
saved its picture and none timed out.

Frame times from the walk's own log (time between frames, from half a second after each step
starts):

| Run | Idle frames, median / 99 % / worst | Solving frames, median / 99 % / worst |
|---|---|---|
| 5 | 6.06 / 8.58 / 35.4 ms (3 383 frames) | 5.97 / 8.19 / 527 ms (3 607 frames) |
| 6 | 6.06 / 7.06 / 35.3 ms (3 450 frames) | 5.97 / 8.15 / 509 ms (3 551 frames) |

| Step (runs 5 / 6) | Median | Worst |
|---|---|---|
| Home screen | 6.07 / 6.07 ms | 7.0 / 7.0 ms |
| Sketch, extrude, fillet, fixture, force at an angle | 6.04-6.07 ms | 7.0-12.0 ms |
| Analysis of the drawn part | 6.06 / 6.05 ms | 33.5 / 33.7 ms |
| Opening and analysing the bracket example | 6.07 / 6.06 ms | 527 / 509 ms |
| Charpy playback | 5.96 / 5.96 ms | 8.7 / 10.5 ms |
| Optimization with the live graph | 5.99 / 5.95 ms | 8.7 / 8.3 ms |
| Report tab | 6.00 / 6.01 ms | 25.6 / 26.7 ms |

- The one long frame is the click that opens the bracket and starts its analysis. Run 6
  timed it: making the example (its model rebuilt once) took 176 ms and starting Analyze took
  331 ms, both on the interface thread. Every other frame of both runs was under 36 ms.
- Charpy ran in 15.5 s in both runs; absorbed energy 26.2 J, 31.5 J on the coarser mesh
  (16.8 % change), unexplained energy 3.0 %, valid.
- Analysis of the bracket example (80 cells): one solve of 1.72 s (run 5) and 1.67 s (run 6);
  peak von Mises 40.4 MPa under 500 N, safety factor 6.19 against the A36 yield strength.
  These are stresses on cubes, marked PRELIMINARY in the app; Verify was not run in the walk.

### In the Amber theme

The pictures above come from a seventh run with `--theme Amber` and four solver threads
(`TOPO_THREADS=4`), made after the interface polish, while other programs kept the processor
fully busy. Idle frames: median 6.06 ms, 99 % 7.66 ms, worst 175 ms (3 266 frames, 4 over
16 ms). Solving frames: median 6.35 ms, 99 % 16.6 ms, worst 420 ms (5 479 frames). Every step
from the home screen to the Charpy set-up kept a median of 6.05-6.08 ms; the busy steps were
Charpy playback (median 6.20 ms, worst 18.3 ms, the test itself taking 30.3 s instead of
15.5 s), the live optimization graph (9.21 ms, worst 23.8 ms) and the Report tab (9.45 ms,
worst 18.0 ms). Amber draws no screen effects, so it does no more work per frame than
Workbench; the slower steps follow the shared processor, not the theme. Charpy's results were
the same as in runs 5 and 6.

## Found and fixed in this task

- The home screen and the Examples menu used to build all three model examples on every
  frame they were shown (about half a second a frame in the first walks). They now list names worked out once and build an example only when it is
  clicked. Test `listing_examples_builds_nothing`; the home screen's frames went from about half a
  second before the fix to a median of 6.07 ms, with a worst of 7.0 ms.
- Opening a project with a model rebuilds it, and that first rebuild used to count as a change
  to the design, so a result asked for before it finished was cleared ("The design changed, so
  the old results were cleared"). Now only the build of the model as it was opened is checked
  against the saved solid: when they match (to the 32-bit precision files keep) it only
  refreshes the view and the design and its revision stay; when they differ (an old or
  hand-edited file) the new solid is put in. An edit made before that build lands is built and
  applied as usual. Tests `opening_a_built_part_keeps_its_revision`,
  `a_reopened_file_is_view_only`, `an_edit_before_the_first_build_is_not_lost` and
  `a_saved_solid_that_does_not_match_its_model_is_replaced`; in the walk the result asked for
  at once was kept.
- A study's picture is taken from the 3D view without its tools for three frames; the walk now
  waits for it, so its pictures keep the legend and the view tools.

## Download size

`cargo build --profile dist -p toposimlite` makes `toposimlite.exe` of 48 683 520 bytes
(48.7 MB). The ordinary release build is 62 833 664 bytes.

## Not measured

- Rebuild times inside the app while editing (the walk does not log them separately).
- Integrated graphics and the software renderer were not tried for 2.0.
