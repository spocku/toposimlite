//! Visible faces of the voxels above a density threshold. Runs off the interface thread.
use topo_core::Grid;

pub struct Faces {
    pub grid: Grid,
    /// Packed position (10 bits per axis), then direction (3 bits) with density (8 bits) above it.
    pub data: Vec<[u32; 2]>,
    pub version: u64,
}

/// Directions: 0/1 = -x/+x, 2/3 = -y/+y, 4/5 = -z/+z.
pub fn faces(grid: Grid, density: &[f32], threshold: f32) -> Vec<[u32; 2]> {
    let n = [grid.nx as i32, grid.ny as i32, grid.nz as i32];
    let solid = |q: [i32; 3]| {
        (0..3).all(|a| q[a] >= 0 && q[a] < n[a])
            && density[grid.elem(q[0] as usize, q[1] as usize, q[2] as usize)] >= threshold
    };
    let mut out = vec![];
    for (e, &r) in density.iter().enumerate() {
        if r < threshold {
            continue;
        }
        let p = grid.elem_ijk(e);
        let packed = (p[0] | p[1] << 10 | p[2] << 20) as u32;
        let shade = (r.clamp(0.0, 1.0) * 255.0) as u32;
        for d in 0..6usize {
            let mut q = p.map(|v| v as i32);
            q[d / 2] += if d & 1 == 1 { 1 } else { -1 };
            if !solid(q) {
                out.push([packed, d as u32 | shade << 3]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_voxel_has_six_faces() {
        let g = Grid::new(3, 3, 3, 1.0);
        let mut d = vec![0.0; 27];
        d[g.elem(1, 1, 1)] = 1.0;
        assert_eq!(faces(g, &d, 0.5).len(), 6);
    }

    #[test]
    fn touching_faces_are_hidden() {
        let g = Grid::new(4, 3, 2, 1.0);
        assert_eq!(faces(g, &[1.0; 24], 0.5).len(), 2 * (12 + 8 + 6));
    }

    #[test]
    fn nothing_above_threshold() {
        assert!(faces(Grid::new(2, 2, 2, 1.0), &[0.4; 8], 0.5).is_empty());
    }
}
