# Getting started

## First part in two minutes

1. Open the app. Pick **Examples > 3D L-bracket**, or draw your own in **Sketch**.
2. Press **Analyze** (F5). The colours show stress. Try **Load paths**, **Displacement** and **Bend**.
3. Press **Optimize** (F6). Material that carries little load disappears.
4. Press **Verify** (F4). The shape is smoothed and analysed again on a mesh that follows its surface. These stresses are not preliminary.
5. **Export STL** (Ctrl+E) saves the shape in millimetres.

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

## Drawing

| Tool | How |
|---|---|
| Rectangle, Circle | Drag |
| Polygon | Click corners; click the first one or press Enter to close |
| Brush | Drag to paint |
| Support, Load | Click a point, or drag along an edge or over an area |
| Select | Click to select, drag to move, Delete to remove |

**Solid** may be removed by the optimizer, **Must stay** may not, **Hole** is empty. Where shapes overlap, the later one wins. Exact numbers are on the right.

## Reading results

- Colours stop at the value 99 % of the part is below; the true peak is written next to the scale.
- **PRELIMINARY** means stress was computed on small cubes. Trust the overall pattern, not single peaks. Press **Verify** for real values.
- After **Verify**: **Mesh** rows show how much the answer changed between a coarse and a fine mesh; big numbers mean less trust. **Peak, clear** leaves out supports, loads and sharp inward corners, where stress has no true highest value.
- **Thin struts** under four cells: their stress is not reliable. Raise **Detail** or **Smallest member**.
- **True error** is the solver's error, checked in 64-bit.
- "Stopped before converging" means the shape might still change. Raise the step limit.

## Your own themes

Copy a file from `assets/themes` into `%APPDATA%\toposimlite\themes`, change it, and pick the theme again. Fonts go in `%APPDATA%\toposimlite\fonts`.

## Trouble

| Problem | Try |
|---|---|
| "No dedicated graphics card found" | This version needs one. Older systems are planned. |
| "needs about N GB of graphics memory" | Lower **Detail** |
| "can still move or spin freely" | Add supports; one point is not enough |
| "does not touch the part" | Move that support or load onto the solid |
| Interface feels slow | Turn **Effects** off (F10) |
| Windows protected your PC | The app is not signed. Check it came from this repository's Releases before choosing to run it. |
