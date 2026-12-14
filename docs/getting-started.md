# Getting started

TopoSimLite 2.0 is a workbench: you model a part from sketches and features, hold and load it, see where the stress goes, run virtual tests that play back in the view, and keep a history of what you ran for a report. A short tour opens the first time; replay it from **Help > Show me around** or with F11.

## The screen

- **Home** opens first: **New part**, **Open...**, **Restore last session**, the **Examples** and your **Recent work** (a picture of each project, the date and the tests run on it). Each card's buttons open it, export its report or take it off the list.
- The **menu bar** holds File, Edit, View, Insert, Tools and Help; every command shows its keyboard shortcut.
- The **Command bar** under it has tabs: **Features**, **Sketch**, **Simulation**, **Optimize**, **Tests**, **Drawing** and **Report**, each a row of labelled buttons. Hover a button to see what it does.
- On the left, the **Feature tree** lists the sketches and features of the part, then its fixtures, loads and studies. While you edit something it turns into **Properties**, with **OK** and **Cancel** at the top.
- In the middle is the **3D view**, with the view tools above it, the view cube in the corner and the axis triad. Drag with the left button to turn, with the right or middle button to move, and use the wheel to zoom.
- The **status bar** at the bottom says what the app is doing and holds the units and the version. A message too long for it ends in "..."; hold the pointer over it for the whole text (graph titles and long choices in drop-downs work the same way).
- The app starts in the dark **Amber** theme. **View > Theme** switches to the light **Workbench** theme or CRT, CRT Console, Azure and White Paper; the choice is remembered.

![Home screen](images/stage-9-home.png)

## Your first part in five minutes

1. On **Home**, click **New part**. The Front, Top and Right planes appear about the origin.
2. Click **Sketch** and pick a plane (or a flat face of the part). Draw with **Line**, **Rectangle**, **Circle**, **Arc**, **Slot** and the other tools. **Dimension** sets a length, distance, radius, diameter or angle, chosen by what you pick; **Relations** adds horizontal, vertical, coincident, parallel, perpendicular, tangent, equal, concentric or fixed. The status says whether the sketch is under, fully or over defined; an over-defined sketch lists the relations that disagree. Click **Exit sketch** when the outline is closed.
3. Click **Extrude**. Set the depth and the end (blind, through all, mid-plane) and an optional draft, then **OK**. The part rebuilds and the feature appears in the tree.
4. Add more: **Cut**, **Revolve** (around a centre line), **Sweep**, **Loft**, **Fillet** and **Chamfer** (a picked edge rounds the whole edge loop between its two faces), **Shell** (pick the faces to leave open), **Hole** (simple, counterbore or countersink), **Linear** and **Circular** patterns, **Mirror** and **Plane**.
5. Double-click a feature in the tree to change it. Right-click it to suppress, move up or down, or delete it. If a change leaves a later feature without its edge or face, that feature turns red and says why; the rest of the part still builds.

Or start from an example: **Bracket with holes**, **Flanged shaft** and **Shelled box** are made from features you can open and change; the others are drawn design spaces for optimization.

## Holding and loading the part

Open the **Simulation** tab.

1. Click **Fixture**, then click a face, edge or point of the part. Turn the view to reach faces at the back or underneath; every place you click is added to the list in **Properties**. A fixture is **Fixed**, a **Roller** (holds only square to the face) or a **Pin**.
2. Click **Force** and pick where it pushes. Choose its direction: **Normal to the face**, **Along a picked edge** (tilted by an angle toward the face), **Normal of a picked face**, or **Components X, Y, Z**. The arrow in the view shows it. The total is shared over all the places picked.
3. **Pressure**, **Torque**, **Mass** (its weight follows the gravity of its load case), **Gravity** and **Spin** work the same way. **Load case** adds another set of loads.

## Seeing the stress

Press **Analyze** (F5). The part is coloured blue to red by stress, with the scale on the left: its lowest and highest values and, for stress, the yield strength. The scale stops just below the highest value so a single hot spot does not wash out the rest; its top band then reads "≥", and everything above it is drawn in that colour. **View > Results colours** chooses blue to red or the theme's colours, smooth or banded; the view tools show the deformed shape and a section. Hold the pointer over the part: the probe reads the value there.

- **PRELIMINARY** means stress was computed on small cubes. Trust the overall pattern, not single peaks. Press **Verify** (F4) for real values: the shape is smoothed and analysed again on a mesh that follows its surface. These stresses are not preliminary.
- **Optimize** (F6), in the **Optimize** tab, removes material that carries little load. A graph of the objective and the volume draws as each step finishes.

## Tests that play back

Open **Tests** (F3), pick a test, check its settings and press **Run test** (Ctrl+T). While it runs its graphs draw as the numbers arrive. When it ends, the test plays in the view with the rig drawn (grips, supports, the pendulum and anvil, the floor): play, pause, drag along the time bar, change the speed or loop it. The graph marks the moment shown. Tension, compression and the other statics tests are shown as a **load ramp**, not as something happening in time; pull to failure and the impacts play back from real snapshots of the run.

## Studies and reports

Every analysis and test you run is kept in the project's history, with its inputs, results, warnings, graphs and a picture. Open the **Report** tab to see the list. Tick the studies you want and press **PDF report** or **HTML report**: the report holds the part and only those studies. **Delete study** takes one out of the project after asking.

## Saving and exporting

**File** saves the project (Ctrl+S). Projects made with version 1 still open. **Export** offers:

- **STL** (Ctrl+E) or **OBJ** (Ctrl+Shift+E): the shape in millimetres, checked to be closed first
- **Results (CSV)** (Ctrl+Shift+C): the last test's numbers and curves, or the optimization's history, in your units
- **DXF outline** (Ctrl+Shift+D): the shown solid cut at mid-depth, as closed outlines in millimetres
- **Drawing (ISO 128, SVG)** (Ctrl+Shift+W): front, top and left views in first-angle projection, hidden edges dashed, a hatched section A-A, round holes and overall dimensions, and a title block

## Bringing in a part

**Import** (Ctrl+I) reads a part made elsewhere or downloaded (binary or text STL, OBJ). Choose the file's units (most STL files are in millimetres), whether the part becomes the solid, a must-stay region or a hole, and whether the design box takes the part's size. The app checks the surface: gaps and flipped faces are reported, and inside is decided by counting crossings in three directions, so a small gap does not spoil the part. Fixtures and loads are picked on its faces in the 3D view like any other part; on a smooth part with no sharp edges, **Goes round at most** limits how far a face reaches. `assets/examples/ring.stl` is a sample to try.

## The design space (2D drawing for optimization)

The drawn examples, and the **Design space** button in the Optimize tab, use the older 2D drawing: an outline that is extruded into a block of small cubes for optimization.

| Tool | How |
|---|---|
| Rectangle, Circle | Drag |
| Polygon | Click corners; click the first one or press Enter to close |
| Brush | Drag to paint |
| Support, Load | Click a point, or drag along an edge or over an area |
| Select | Click to select, drag to move, Delete to remove |

**Solid** may be removed by the optimizer, **Must stay** may not, **Hole** is empty. Where shapes overlap, the later one wins.

## Kinds of optimization

| Option | What it does |
|---|---|
| **Stiffest** | Stiffest part using the material you keep |
| **Lightest** | Least material that stays under the **Stress limit** |
| **Bone-like** | No neighbourhood (the **Pore size** across) may be fuller than **Fill**, so it grows a porous inside like bone |
| **Stress limit** | Highest stress allowed, away from supports and loads |
| **Prints without supports** | No overhang steeper than 45 degrees from the build direction |
| **Sharpen** | Ends with solid and empty, little in between |

The result card says **Converged**, **Stopped** (with what was missed) or **No design found** when the limits cannot all be kept.

## Virtual tests

**As drawn** tests the part you modelled or drew; **Optimized** tests the shape the last optimization left.

| Test | What it tells you | Typical time |
|---|---|---|
| Tension | Load and movement, stiffness, yield (0.2 % offset), highest load, predicted break | 2-3 min |
| Compression | The same between two platens with friction, plus the buckling load | can take 15 min |
| Suspended | Hanging from its supports under its own weight and hung masses: reactions, sag, stress | seconds |
| Rotation | Spinning at a set speed: stress, growth, the speed where it yields and an estimated burst speed | seconds |
| Buckling | How many times the load it can take before it buckles sideways | seconds |
| Fatigue | Cycles to failure at the worst points, and a safety factor, for a chosen load cycle | minutes |
| Fracture prediction | Where cracks would start, which way they run, the longest safe crack and cycles to grow it | minutes |
| Free fall | Dropped onto a rigid floor: contact force, deceleration, stress, damage, rebound | seconds to minutes |
| Charpy | The standard notched bar (ISO 148) broken by a pendulum: absorbed energy, force against time | about 20 s on a graphics card, minutes on the software renderer |
| Izod | The standard plastics bar (ISO 180) clamped upright and struck: absorbed energy | about 25 s on a graphics card |
| Test to Failure | Your part pulled apart until it breaks: load and movement, energy to break, where it broke | a minute or more |

A test needing material data that is missing is greyed out and says what is missing. Charpy, Izod and Test to Failure need the material's elongation at break and fracture toughness; in the built-in library aluminium 6061-T6 and titanium Ti-6Al-4V have both. Warnings in yellow say where a result goes beyond what the model or the data can tell you; read them. Open **Assumptions** to see how each number was found.

Impact tests report an energy balance: **Unexplained energy** above 5 % means rough numbers, above 10 % (or a run that went unstable) means NOT VALID. Charpy and Izod test the standard bar, or your own part with **Specimen: The drawn part** (choose its length axis and which way the striker moves). Their energies are estimates for comparing parts tested the same way; the tick box **Check on a coarser mesh** shows how much the answer still depends on element size.

## Reading results

- Colours stop at the value 99 % of the part is below; the true peak is written next to the scale.
- **PRELIMINARY** means stress was computed on small cubes. Trust the overall pattern, not single peaks. Press **Verify** for real values.
- After **Verify**: **Mesh** rows show how much the answer changed between a coarse and a fine mesh; big numbers mean less trust. **Peak, clear** leaves out supports, loads and sharp inward corners, where stress has no true highest value.
- **Thin struts** under four cells: their stress is not reliable. Raise **Detail** or **Smallest member**.
- **True error** is the solver's error, checked in 64-bit.
- "Stopped before converging" means the shape might still change. Raise the step limit.

## Layout

- Each side panel has **Left**, **Right**, **Window**, **Float** and **Hide** at its top. **Window** opens it in its own window, which you can move to another screen; close that window to dock the panel again. **Float** makes it a window inside the app that you can move and resize; drop it against the left or right edge to dock it again. **View > Reset panels** puts everything back.
- **View** (or Ctrl+L and Ctrl+K) shows and hides the panels; drag a docked panel's inner edge to resize it.
- The window works at any size down to 640 x 480. When it gets narrow, panels shrink, then become drawers that slide in from the top bar's **Steps** and **Results** buttons, and the menus fold into one **Menu** button.
- **View > Interface size** (or Ctrl + and Ctrl -) makes everything bigger or smaller; **Fit the window** shrinks it on small windows by itself.

## Older and lower-power computers

The app runs on graphics built into the processor (for example Intel HD 620 in a 7th-generation Core i5 laptop) and, slowly, with no graphics driver at all (Windows' software renderer). On those it starts in **Low power** (View menu, Ctrl+Shift+P): models are kept to what the memory can hold, the screen redraws less often while the solver works, and effects are off. The **Detail** line shows how long a step takes on your computer once you have run one.

Impact tests (free fall, Charpy, Izod) and Test to Failure run on the graphics card when it is a real one, which is many times faster than the processor.

![Stress on the bracket example](images/stage-9-stress.png)

## Your own themes

Copy a file from `assets/themes` into `%APPDATA%\toposimlite\themes` and change it; the app reloads it within a second of saving. Fonts go in `%APPDATA%\toposimlite\fonts`.

Amber and Workbench use the Segoe UI font that comes with Windows. The CRT, CRT Console, Azure and White Paper themes use VCR OSD Mono if `VCR_OSD_MONO_1.001.ttf` is in that fonts folder. It is not included because its author published no licence text; without it the app uses VT323.

## Trouble

| Problem | Try |
|---|---|
| "No graphics adapter could run the solver" | Update the graphics driver. The app tries the dedicated card, then the built-in graphics, then Windows' software renderer. |
| Very slow on an older laptop | Make sure **View > Low power** is on and lower **Detail**; the Detail line says how long a step takes |
| Wrong graphics chip used | Start it with the environment variable `TOPO_GPU=integrated` (or `dedicated`, `software`); `TOPO_BACKEND=dx12` or `vulkan` picks the driver kind |
| "needs about N GB of graphics memory" | Lower **Detail** |
| "can still move or spin freely" | Add supports; one point is not enough |
| "does not touch the part" | Move that support or load onto the solid |
| Interface feels slow | Turn **Effects** off (F10) |
| Windows protected your PC | The app is not signed. Check it came from this repository's Releases before choosing to run it. |
