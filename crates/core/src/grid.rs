/// Regular grid of cube elements with edge length `h` metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub nx: usize,
    pub ny: usize,
    pub nz: usize,
    pub h: f64,
}

impl Grid {
    pub fn new(nx: usize, ny: usize, nz: usize, h: f64) -> Self {
        Self { nx, ny, nz, h }
    }
    pub fn elements(&self) -> usize {
        self.nx * self.ny * self.nz
    }
    pub fn nodes(&self) -> usize {
        (self.nx + 1) * (self.ny + 1) * (self.nz + 1)
    }
    pub fn dofs(&self) -> usize {
        3 * self.nodes()
    }
    pub fn node(&self, i: usize, j: usize, k: usize) -> usize {
        i + (self.nx + 1) * (j + (self.ny + 1) * k)
    }
    pub fn elem(&self, i: usize, j: usize, k: usize) -> usize {
        i + self.nx * (j + self.ny * k)
    }
    pub fn node_ijk(&self, n: usize) -> [usize; 3] {
        let (a, b) = (self.nx + 1, self.ny + 1);
        [n % a, n / a % b, n / (a * b)]
    }
    pub fn elem_ijk(&self, e: usize) -> [usize; 3] {
        [e % self.nx, e / self.nx % self.ny, e / (self.nx * self.ny)]
    }
    /// Corner `c` sits at offset (bit 0, bit 1, bit 2) of `c`.
    pub fn elem_nodes(&self, e: usize) -> [usize; 8] {
        let [i, j, k] = self.elem_ijk(e);
        std::array::from_fn(|c| self.node(i + (c & 1), j + (c >> 1 & 1), k + (c >> 2)))
    }
}
