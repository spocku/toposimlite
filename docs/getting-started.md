# Getting started

## First part in two minutes

1. Open the app. Pick **Examples > 3D L-bracket**, or draw your own in **Sketch**.
2. Press **Analyze** (F5). The colours show stress. Try **Load paths**, **Displacement** and **Bend**.
3. Press **Optimize** (F6). Material that carries little load disappears.
4. **Export STL** (Ctrl+E) saves the shape in millimetres.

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
- **PRELIMINARY** means stress was computed on small cubes. Trust the overall pattern, not single peaks.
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
