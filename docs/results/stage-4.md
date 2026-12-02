# Stage 4 results: virtual tests, fatigue and fracture prediction

Measured 2 December 2026 on an i5-13450HX with an RTX 5050 Laptop GPU, plugged in, Windows 11, other apps open, window 1750 x 1025 pixels on the laptop's 165 Hz screen.

![Tension test of a steel block](../images/stage-4-tension.png)
![Fracture prediction with crack paths](../images/stage-4-fracture.png)
![Fatigue on an optimized aluminium part](../images/stage-4-fatigue-optimized.png)

## What works

A **Tests** tab with seven tests, run on the part as drawn or the shape the last optimization left. Each shows result rows with notes, plots, the part coloured by a chosen quantity, warnings and its assumptions. A test missing the material data it needs is greyed out and says what is missing.

| Test | Gives | Time on the 200 x 100 x 50 mm example |
|---|---|---|
| Tension | Load and movement, stiffness, yield at 0.2 % offset, highest load, material curve against the most strained point, smallest section, predicted break | 37 s |
| Compression | The same between rigid platens with friction, plus the buckling load | 740 s |
| Suspended | Reactions, sag, stress and safety factor under its own weight and hung masses | 6 s |
| Rotation | Stress, growth in radius, yield speed, burst speed estimate | 8 s |
| Buckling | Load factor and shape; says when it yields first | 35 s |
| Fatigue | Life and safety factor at the worst points (Basquin, Goodman, surface factor), stress-life plot | 6 s as drawn, 18 s optimized |
| Fracture prediction | Ranked crack starts, crack paths drawn on the part, longest safe crack, growth life when Paris data exist | 6 s |

## Checks by hand on the walk-through

- **Suspended:** reactions minus weight = 5e-10 N on 77 N.
- **Rotation:** a 200 mm steel bar at 10,000 rpm about its middle carries a mean stress of rho w^2 L^2 / 8 = 43.0 MPa at the centre; the app gives 43.04 MPa. Yield and burst speeds scale as the square root of the stress ratio, as they must.

## Fixed in this stage

- **Verify made the interface stutter** (stage 3: up to 35 ms of interface work, 26 slow frames). Background work now uses half the logical processors. Measured on the same L-bracket Verify: 14 workers gave 13 frames over 16 ms; 8 gave none, for about 4 % more time. After the change: 0 of 1,178 frames (L-bracket) and 0 of 6,536 frames (bone-like part) over 16 ms during Verify; interface work at most 12 ms. While tests run: 10 of 140,531 frames over 16 ms.
- **Nonlinear tests faster:** the multigrid is kept between Newton iterations and rebuilt only when it falls behind, and each Newton step is solved to a tenth of its own size instead of a tenth of the residual. The compression check went from 121 s to 69 s with the same answers. In the app, compression of the example went from 871 s to 740 s and tension from about 160 s to 37 s (the first figure was measured while another job shared the processor).
- **A second test showed the first test's part:** each run now has its own picture.
- **Tension now says plainly** when its load passes what the smallest section carries at the ultimate strength (the model cannot neck) and when the flow curve yields far above the listed yield strength (for A36: about 413 MPa against the specified minimum of 250 MPa, because the Johnson-Cook fit came from tested steel).
- **Plots:** titles and axis labels no longer overlap; large tick values such as 1.5e6 and 2e6 no longer print alike.

## Correctness checks

171 automatic tests. Stage 4's own include: the plastic bar against the flow curve, the consistent tangent against finite differences, a waisted bar breaking at the waist, a block in compression with and without friction, a slender column at the Euler load, a hanging bar against theory, hung masses in the reactions, a spinning ring against the thick-disk formula, unbalanced spin refused, Goodman life by hand, the Paris integral by hand, a cantilever cracking at the top of the wall, and missing data switching tests off.

**Deliberate-bug check:** 7 bugs put into the stage 4 code one at a time (plastic tangent, return mapping, geometric stiffness sign, Goodman mean stress, Paris exponent, spin force, reaction check). The tests caught all 7.

## Presets

The blue preset is now **Azure**, using the colours of the user's Azure look (navy surfaces, blue accent, pale text) with rounded cards and a soft glow, without the water animation. VCR OSD Mono stays as the font. A new check keeps tension and compression colours clearly apart in every preset; Azure's first colours failed it, so tension is drawn in its gold.

## Known limits

- **Compression is slow:** about 12 minutes on the example. Almost all of it is the linear solves inside each Newton step; the preconditioner handles yielding material and platen contact poorly.
- **Fatigue and fracture need data:** only Aluminium 6061-T6 has fatigue (Basquin) and toughness data in the library; structural steel has neither; no material has both toughness and Paris data, so crack growth life shows "no crack-growth data" for the aluminium.
- **Crack ranking near loads:** on the example the first-ranked cracks sit near the line load, where stress depends on the mesh; the app warns, but the wall's top edge (where bending stress peaks) is ranked below them.
- **No necking** in tension; the curve past the ultimate load is too high (now warned).
- **Screens:** two walk-throughs were closed by the screen guard while the displays were being rearranged; reruns on a steady layout passed.
- The Azure screenshot was not retaken after the gold tension colour.
- No fresh reviewer: the author reviewed this stage.
