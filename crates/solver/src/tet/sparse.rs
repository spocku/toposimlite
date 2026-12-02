//! Sparse matrices and a smoothed-aggregation multigrid preconditioner (Vanek, Mandel and
//! Brezina 1996) for elasticity, in 64-bit on the processor.
use rayon::prelude::*;

const CHUNK: usize = 2048;

pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.par_iter()
        .with_min_len(CHUNK)
        .zip(b)
        .map(|(x, y)| x * y)
        .sum()
}
/// y += a x
pub fn add(y: &mut [f64], a: f64, x: &[f64]) {
    y.par_iter_mut()
        .with_min_len(CHUNK)
        .zip(x)
        .for_each(|(y, x)| *y += a * x);
}

/// Square matrix of 3 x 3 blocks, one block row per point.
#[derive(Clone, Default)]
pub struct Blocks {
    pub start: Vec<usize>,
    pub col: Vec<u32>,
    pub val: Vec<[f64; 9]>,
}

impl Blocks {
    /// Empty matrix with room for every pair of points sharing an element.
    pub fn pattern<const N: usize>(points: usize, elements: &[[u32; N]]) -> Self {
        let mut count = vec![0usize; points + 1];
        for e in elements {
            for &i in e {
                count[i as usize + 1] += 1;
            }
        }
        for i in 0..points {
            count[i + 1] += count[i];
        }
        let mut of = vec![0u32; count[points]];
        let mut at = count.clone();
        for (k, e) in elements.iter().enumerate() {
            for &i in e {
                of[at[i as usize]] = k as u32;
                at[i as usize] += 1;
            }
        }
        let rows: Vec<Vec<u32>> = (0..points)
            .into_par_iter()
            .map(|i| {
                let mut r: Vec<u32> = of[count[i]..count[i + 1]]
                    .iter()
                    .flat_map(|&e| elements[e as usize])
                    .collect();
                r.sort_unstable();
                r.dedup();
                r
            })
            .collect();
        let mut start = vec![0];
        for r in &rows {
            start.push(start.last().unwrap() + r.len());
        }
        let col: Vec<u32> = rows.into_iter().flatten().collect();
        Self {
            val: vec![[0.0; 9]; col.len()],
            start,
            col,
        }
    }

    pub fn points(&self) -> usize {
        self.start.len() - 1
    }

    pub fn find(&self, i: usize, j: u32) -> usize {
        let r = &self.col[self.start[i]..self.start[i + 1]];
        self.start[i] + r.binary_search(&j).expect("entry is in the pattern")
    }

    pub fn multiply(&self, x: &[f64], y: &mut [f64]) {
        y.par_chunks_mut(3)
            .with_min_len(256)
            .enumerate()
            .for_each(|(i, y)| {
                let mut s = [0.0; 3];
                for k in self.start[i]..self.start[i + 1] {
                    let (m, j) = (&self.val[k], 3 * self.col[k] as usize);
                    let v = &x[j..j + 3];
                    s[0] += m[0] * v[0] + m[1] * v[1] + m[2] * v[2];
                    s[1] += m[3] * v[0] + m[4] * v[1] + m[5] * v[2];
                    s[2] += m[6] * v[0] + m[7] * v[1] + m[8] * v[2];
                }
                y.copy_from_slice(&s);
            });
    }

    /// Removes held directions: zero rows and columns, and the mean diagonal in their place.
    pub fn hold(&mut self, fixed: &[bool]) {
        let n = self.points();
        let mut total = 0.0;
        for i in 0..n {
            let k = self.find(i, i as u32);
            total += self.val[k][0] + self.val[k][4] + self.val[k][8];
        }
        let mean = total / (3 * n).max(1) as f64;
        let (start, col) = (&self.start, &self.col);
        let mut rows: Vec<&mut [[f64; 9]]> = vec![];
        let mut rest = &mut self.val[..];
        for i in 0..n {
            let (a, b) = rest.split_at_mut(start[i + 1] - start[i]);
            rows.push(a);
            rest = b;
        }
        rows.par_iter_mut().enumerate().for_each(|(i, row)| {
            for (k, m) in row.iter_mut().enumerate() {
                let j = col[start[i] + k] as usize;
                for a in 0..3 {
                    for b in 0..3 {
                        let (r, c) = (3 * i + a, 3 * j + b);
                        if fixed[r] || fixed[c] {
                            m[3 * a + b] = if r == c { mean } else { 0.0 };
                        }
                    }
                }
            }
        });
    }

    fn diagonal(&self) -> Vec<[f64; 9]> {
        (0..self.points())
            .into_par_iter()
            .map(|i| invert3(self.val[self.find(i, i as u32)]))
            .collect()
    }

    pub fn to_csr(&self) -> Csr {
        let n = self.points();
        let mut m = Csr {
            rows: 3 * n,
            cols: 3 * n,
            start: vec![0],
            col: Vec::with_capacity(9 * self.col.len()),
            val: Vec::with_capacity(9 * self.col.len()),
        };
        for i in 0..n {
            for a in 0..3 {
                for k in self.start[i]..self.start[i + 1] {
                    for b in 0..3 {
                        let v = self.val[k][3 * a + b];
                        if v != 0.0 {
                            m.col.push(3 * self.col[k] + b as u32);
                            m.val.push(v);
                        }
                    }
                }
                m.start.push(m.col.len());
            }
        }
        m
    }
}

fn invert3(m: [f64; 9]) -> [f64; 9] {
    let c = [
        m[4] * m[8] - m[5] * m[7],
        m[2] * m[7] - m[1] * m[8],
        m[1] * m[5] - m[2] * m[4],
        m[5] * m[6] - m[3] * m[8],
        m[0] * m[8] - m[2] * m[6],
        m[2] * m[3] - m[0] * m[5],
        m[3] * m[7] - m[4] * m[6],
        m[1] * m[6] - m[0] * m[7],
        m[0] * m[4] - m[1] * m[3],
    ];
    let d = m[0] * c[0] + m[1] * c[3] + m[2] * c[6];
    if d == 0.0 {
        return [0.0; 9];
    }
    c.map(|v| v / d)
}

/// Plain sparse rows.
#[derive(Clone, Default)]
pub struct Csr {
    pub rows: usize,
    pub cols: usize,
    pub start: Vec<usize>,
    pub col: Vec<u32>,
    pub val: Vec<f64>,
}

impl Csr {
    fn from_rows(cols: usize, rows: Vec<Vec<(u32, f64)>>) -> Self {
        let mut m = Csr {
            rows: rows.len(),
            cols,
            start: vec![0],
            ..Default::default()
        };
        for r in rows {
            for (c, v) in r {
                m.col.push(c);
                m.val.push(v);
            }
            m.start.push(m.col.len());
        }
        m
    }

    fn row(&self, i: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
        (self.start[i]..self.start[i + 1]).map(|k| (self.col[k] as usize, self.val[k]))
    }

    pub fn multiply(&self, x: &[f64], y: &mut [f64]) {
        y.par_iter_mut()
            .with_min_len(512)
            .enumerate()
            .for_each(|(i, y)| *y = self.row(i).map(|(j, v)| v * x[j]).sum());
    }

    fn transpose(&self) -> Csr {
        let mut start = vec![0usize; self.cols + 1];
        for &c in &self.col {
            start[c as usize + 1] += 1;
        }
        for i in 0..self.cols {
            start[i + 1] += start[i];
        }
        let mut at = start.clone();
        let mut col = vec![0; self.col.len()];
        let mut val = vec![0.0; self.val.len()];
        for i in 0..self.rows {
            for (j, v) in self.row(i) {
                col[at[j]] = i as u32;
                val[at[j]] = v;
                at[j] += 1;
            }
        }
        Csr {
            rows: self.cols,
            cols: self.rows,
            start,
            col,
            val,
        }
    }

    fn times(&self, b: &Csr) -> Csr {
        let rows: Vec<Vec<(u32, f64)>> = (0..self.rows)
            .into_par_iter()
            .map_init(
                || (vec![0.0f64; b.cols], vec![false; b.cols]),
                |(sum, seen), i| {
                    let mut used: Vec<u32> = vec![];
                    for (k, v) in self.row(i) {
                        for (j, w) in b.row(k) {
                            if !seen[j] {
                                seen[j] = true;
                                used.push(j as u32);
                            }
                            sum[j] += v * w;
                        }
                    }
                    used.sort_unstable();
                    used.iter()
                        .map(|&j| {
                            let v = sum[j as usize];
                            sum[j as usize] = 0.0;
                            seen[j as usize] = false;
                            (j, v)
                        })
                        .filter(|(_, v)| *v != 0.0)
                        .collect()
                },
            )
            .collect();
        Csr::from_rows(b.cols, rows)
    }

    fn diagonal(&self) -> Vec<f64> {
        (0..self.rows)
            .map(|i| self.row(i).find(|(j, _)| *j == i).map_or(0.0, |(_, v)| v))
            .collect()
    }
}

/// Largest eigenvalue of D^-1 A, by power iteration with a margin.
fn largest(n: usize, mut step: impl FnMut(&[f64], &mut [f64])) -> f64 {
    let mut x: Vec<f64> = (0..n)
        .map(|i| ((i as f64 + 0.5) * 12.9898).sin() * 43758.5453 % 1.0 + 0.1)
        .collect();
    let mut y = vec![0.0; n];
    let mut l = 1.0;
    for _ in 0..15 {
        let norm = dot(&x, &x).sqrt().max(1e-300);
        x.iter_mut().for_each(|v| *v /= norm);
        step(&x, &mut y);
        l = dot(&y, &y).sqrt();
        std::mem::swap(&mut x, &mut y);
    }
    1.1 * l
}

enum Matrix {
    Block(Blocks, Vec<[f64; 9]>),
    Plain(Csr, Vec<f64>),
}

struct Level {
    a: Matrix,
    lambda: f64,
    /// To this level from the next coarser one, and back.
    p: Csr,
    r: Csr,
}

/// Multigrid cycle: a fixed symmetric positive operator close to the inverse.
pub struct Multigrid {
    levels: Vec<Level>,
    /// Dense Cholesky factor of the coarsest matrix.
    coarse: Vec<Vec<f64>>,
}

const SMOOTH: usize = 3;
const DIRECT: usize = 700;

impl Matrix {
    fn size(&self) -> usize {
        match self {
            Matrix::Block(m, _) => 3 * m.points(),
            Matrix::Plain(m, _) => m.rows,
        }
    }
    fn multiply(&self, x: &[f64], y: &mut [f64]) {
        match self {
            Matrix::Block(m, _) => m.multiply(x, y),
            Matrix::Plain(m, _) => m.multiply(x, y),
        }
    }
    fn scale(&self, r: &[f64], z: &mut [f64]) {
        match self {
            Matrix::Block(_, d) => z
                .par_chunks_mut(3)
                .with_min_len(1024)
                .zip(r.par_chunks(3))
                .zip(d)
                .for_each(|((z, r), d)| {
                    for a in 0..3 {
                        z[a] = (0..3).map(|b| d[3 * a + b] * r[b]).sum();
                    }
                }),
            Matrix::Plain(_, d) => z
                .par_iter_mut()
                .with_min_len(CHUNK)
                .zip(r.par_iter().zip(d))
                .for_each(|(z, (r, d))| *z = r * d),
        }
    }
    fn lambda(&self) -> f64 {
        let n = self.size();
        let mut t = vec![0.0; n];
        largest(n, |x, y| {
            self.multiply(x, &mut t);
            self.scale(&t, y);
        })
    }
}

impl Level {
    /// Chebyshev smoothing of A x = b; `zero` starts from x = 0.
    fn smooth(&self, b: &[f64], x: &mut [f64], zero: bool) {
        let n = b.len();
        let (hi, lo) = (self.lambda, 0.1 * self.lambda);
        let (theta, delta) = ((hi + lo) / 2.0, (hi - lo) / 2.0);
        let sigma = theta / delta;
        let mut rho = 1.0 / sigma;
        let mut r = b.to_vec();
        let mut t = vec![0.0; n];
        if zero {
            x.fill(0.0);
        } else {
            self.a.multiply(x, &mut t);
            add(&mut r, -1.0, &t);
        }
        let mut z = vec![0.0; n];
        self.a.scale(&r, &mut z);
        let mut d: Vec<f64> = z.iter().map(|v| v / theta).collect();
        for k in 0..SMOOTH {
            add(x, 1.0, &d);
            if k + 1 == SMOOTH {
                break;
            }
            self.a.multiply(&d, &mut t);
            add(&mut r, -1.0, &t);
            self.a.scale(&r, &mut z);
            let next = 1.0 / (2.0 * sigma - rho);
            let (f, g) = (next * rho, 2.0 * next / delta);
            rho = next;
            d.par_iter_mut()
                .with_min_len(CHUNK)
                .zip(&z)
                .for_each(|(d, z)| *d = f * *d + g * z);
        }
    }
}

/// Groups points so each group is about one neighbourhood.
fn aggregate(graph: &[Vec<u32>], idle: &[bool]) -> (Vec<u32>, usize) {
    const NONE: u32 = u32::MAX;
    let n = graph.len();
    let mut of = vec![NONE; n];
    let mut count = 0;
    for i in 0..n {
        let alone = |j: &u32| of[*j as usize] == NONE && !idle[*j as usize];
        if !idle[i] && of[i] == NONE && graph[i].iter().all(alone) {
            of[i] = count;
            for &j in &graph[i] {
                of[j as usize] = count;
            }
            count += 1;
        }
    }
    let first = of.clone();
    for i in 0..n {
        if of[i] == NONE && !idle[i] {
            if let Some(&j) = graph[i].iter().find(|&&j| first[j as usize] != NONE) {
                of[i] = first[j as usize];
            }
        }
    }
    for i in 0..n {
        if of[i] == NONE && !idle[i] {
            of[i] = count;
            for &j in &graph[i] {
                if of[j as usize] == NONE && !idle[j as usize] {
                    of[j as usize] = count;
                }
            }
            count += 1;
        }
    }
    (of, count as usize)
}

/// `near`: six motions that cost no energy, one column each, at the points of the matrix.
fn coarsen(a: &Csr, block: usize, near: &[[f64; 6]], weak: f64) -> Option<(Csr, Vec<[f64; 6]>)> {
    let points = a.rows / block;
    let size: Vec<f64> = (0..points)
        .map(|i| {
            (0..block)
                .map(|k| {
                    let r = i * block + k;
                    a.row(r).find(|(j, _)| *j == r).map_or(0.0, |(_, v)| v)
                })
                .sum::<f64>()
        })
        .collect();
    let graph: Vec<Vec<u32>> = (0..points)
        .into_par_iter()
        .map(|i| {
            let mut w: Vec<(u32, f64)> = vec![];
            for r in i * block..(i + 1) * block {
                for (j, v) in a.row(r) {
                    w.push(((j / block) as u32, v * v));
                }
            }
            w.sort_unstable_by_key(|v| v.0);
            let mut out = vec![];
            for g in w.chunk_by(|a, b| a.0 == b.0) {
                let j = g[0].0 as usize;
                let total: f64 = g.iter().map(|v| v.1).sum();
                if j != i && total > weak * weak * size[i] * size[j] {
                    out.push(j as u32);
                }
            }
            out
        })
        .collect();
    // Points that are held altogether need no group: the finer level solves them exactly.
    let idle: Vec<bool> = (0..points)
        .map(|i| (i * block..(i + 1) * block).all(|d| near[d] == [0.0; 6]))
        .collect();
    let (of, count) = aggregate(&graph, &idle);

    if count * 6 >= a.rows * 3 / 4 {
        return None;
    }
    let mut members = vec![vec![]; count];
    for (i, g) in of.iter().enumerate().filter(|(i, _)| !idle[*i]) {
        members[*g as usize].push(i);
    }
    // An orthonormal basis of the six motions on every group.
    let mut coarse = vec![[0.0; 6]; 6 * count];
    let mut rows: Vec<Vec<(u32, f64)>> = vec![vec![]; a.rows];
    for (g, m) in members.iter().enumerate() {
        let dofs: Vec<usize> = m.iter().flat_map(|i| i * block..(i + 1) * block).collect();
        let mut q: Vec<[f64; 6]> = dofs.iter().map(|d| near[*d]).collect();
        for c in 0..6 {
            let size0: f64 = q.iter().map(|r| r[c] * r[c]).sum::<f64>().sqrt();
            for _ in 0..2 {
                for e in 0..c {
                    let d: f64 = q.iter().map(|r| r[c] * r[e]).sum();
                    q.iter_mut().for_each(|r| r[c] -= d * r[e]);
                    coarse[6 * g + e][c] += d;
                }
            }
            let l: f64 = q.iter().map(|r| r[c] * r[c]).sum::<f64>().sqrt();
            if l > 1e-8 * size0 && l > 0.0 {
                q.iter_mut().for_each(|r| r[c] /= l);
                coarse[6 * g + c][c] = l;
            } else {
                q.iter_mut().for_each(|r| r[c] = 0.0);
            }
        }
        for (d, r) in dofs.iter().zip(q) {
            rows[*d] = (0..6)
                .filter(|&c| r[c] != 0.0)
                .map(|c| ((6 * g + c) as u32, r[c]))
                .collect();
        }
    }
    Some((Csr::from_rows(6 * count, rows), coarse))
}

impl Multigrid {
    /// `fine` is the matrix to solve; `up` carries the vertex matrix's unknowns to it. Both
    /// have their held directions removed already.
    pub fn new(
        fine: Blocks,
        vertex: Blocks,
        up: Csr,
        positions: &[[f64; 3]],
        fixed: &[bool],
    ) -> Self {
        let d = fine.diagonal();
        let a = Matrix::Block(fine, d);
        let mut levels = vec![Level {
            lambda: a.lambda(),
            r: up.transpose(),
            p: up,
            a,
        }];
        // Rigid motions at the vertices, zero where held.
        let n = positions.len();
        let mid: [f64; 3] =
            std::array::from_fn(|a| positions.iter().map(|p| p[a]).sum::<f64>() / n.max(1) as f64);
        let big = positions
            .iter()
            .flat_map(|p| (0..3).map(move |a| (p[a] - mid[a]).abs()))
            .fold(1e-300, f64::max);
        let mut near = vec![[0.0; 6]; 3 * n];
        for (i, p) in positions.iter().enumerate() {
            let x: [f64; 3] = std::array::from_fn(|a| (p[a] - mid[a]) / big);
            for a in 0..3 {
                let (b, c) = ((a + 1) % 3, (a + 2) % 3);
                near[3 * i + a][a] = 1.0;
                near[3 * i + b][3 + a] = -x[c];
                near[3 * i + c][3 + a] = x[b];
            }
        }
        for (d, f) in fixed.iter().enumerate().take(3 * n) {
            if *f {
                near[d] = [0.0; 6];
            }
        }
        let mut a = vertex.to_csr();
        let mut block = 3;
        let mut weak = 0.02;
        while a.rows > DIRECT && levels.len() < 12 {
            let Some((tent, coarse)) = coarsen(&a, block, &near, weak) else {
                break;
            };
            let inv: Vec<f64> = a
                .diagonal()
                .iter()
                .map(|d| if *d > 0.0 { 1.0 / d } else { 0.0 })
                .collect();
            let m = Matrix::Plain(a, inv);
            let lambda = m.lambda();
            let Matrix::Plain(a0, inv) = &m else {
                unreachable!()
            };
            // Smoothing the group motions lowers their energy at the group edges.
            let omega = 4.0 / 3.0 / lambda;
            let at = a0.times(&tent);
            let rows = (0..a0.rows)
                .into_par_iter()
                .map(|i| {
                    let mut r: Vec<(u32, f64)> = at
                        .row(i)
                        .map(|(j, v)| (j as u32, -omega * inv[i] * v))
                        .collect();
                    for (j, v) in tent.row(i) {
                        match r.binary_search_by_key(&(j as u32), |x| x.0) {
                            Ok(k) => r[k].1 += v,
                            Err(k) => r.insert(k, (j as u32, v)),
                        }
                    }
                    r
                })
                .collect();
            let p = Csr::from_rows(tent.cols, rows);
            let r = p.transpose();
            let mut next = r.times(&a0.times(&p));
            // Motions that no group has (small groups) are left out.
            for i in 0..next.rows {
                let range = next.start[i]..next.start[i + 1];
                if !range.clone().any(|k| next.col[k] as usize == i) {
                    next = with_unit(next, i);
                }
            }
            levels.push(Level { a: m, lambda, p, r });
            a = next;
            // Couplings spread out on coarser levels, so weaker ones count.
            weak *= 0.1;
            block = 6;
            near = coarse;
        }
        let coarse = cholesky(&a);
        Self { levels, coarse }
    }

    pub fn apply(&self, b: &[f64], x: &mut [f64]) {
        self.cycle(0, b, x);
    }

    fn cycle(&self, i: usize, b: &[f64], x: &mut [f64]) {
        let Some(l) = self.levels.get(i) else {
            solve_dense(&self.coarse, b, x);
            return;
        };
        l.smooth(b, x, true);
        let mut t = vec![0.0; b.len()];
        l.a.multiply(x, &mut t);
        let r: Vec<f64> = b.iter().zip(&t).map(|(b, t)| b - t).collect();
        let mut rc = vec![0.0; l.r.rows];
        l.r.multiply(&r, &mut rc);
        let mut xc = vec![0.0; rc.len()];
        self.cycle(i + 1, &rc, &mut xc);
        l.p.multiply(&xc, &mut t);
        add(x, 1.0, &t);
        l.smooth(b, x, false);
    }

    /// The matrix being solved.
    pub fn matrix(&self) -> &Blocks {
        match &self.levels[0].a {
            Matrix::Block(m, _) => m,
            Matrix::Plain(..) => unreachable!("the finest level is made of blocks"),
        }
    }
}

fn with_unit(m: Csr, i: usize) -> Csr {
    let mut rows: Vec<Vec<(u32, f64)>> = (0..m.rows)
        .map(|r| m.row(r).map(|(j, v)| (j as u32, v)).collect())
        .collect();
    let k = rows[i].partition_point(|v| (v.0 as usize) < i);
    rows[i].insert(k, (i as u32, 1.0));
    // Others like it are fixed in the same go.
    for (r, row) in rows.iter_mut().enumerate() {
        if row.is_empty() {
            row.push((r as u32, 1.0));
        }
    }
    Csr::from_rows(m.cols, rows)
}

fn cholesky(a: &Csr) -> Vec<Vec<f64>> {
    let n = a.rows;
    let mut l: Vec<Vec<f64>> = (0..n).map(|i| vec![0.0; i + 1]).collect();
    for i in 0..n {
        for (j, v) in a.row(i) {
            if j <= i {
                l[i][j] = v;
            }
        }
    }
    for i in 0..n {
        for j in 0..=i {
            let (top, rest) = l.split_at_mut(i);
            let row = &mut rest[0];
            let s: f64 = if j < i {
                (0..j).map(|k| row[k] * top[j][k]).sum()
            } else {
                (0..j).map(|k| row[k] * row[k]).sum()
            };
            if j < i {
                row[j] = (row[j] - s) / top[j][j];
            } else {
                let d = row[i] - s;
                // A motion nothing resists is left where it is.
                row[i] = if d > 1e-12 * row[i].abs() && d > 0.0 {
                    d.sqrt()
                } else {
                    1e150
                };
            }
        }
    }
    l
}

fn solve_dense(l: &[Vec<f64>], b: &[f64], x: &mut [f64]) {
    let n = l.len();
    for i in 0..n {
        let s: f64 = (0..i).map(|k| l[i][k] * x[k]).sum();
        x[i] = (b[i] - s) / l[i][i];
    }
    for i in (0..n).rev() {
        let s: f64 = (i + 1..n).map(|k| l[k][i] * x[k]).sum();
        x[i] = (x[i] - s) / l[i][i];
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CgReport {
    pub iterations: usize,
    pub rel_residual: f64,
    pub converged: bool,
    pub cancelled: bool,
}

/// Preconditioned conjugate gradients. `x` holds the start and receives the result.
pub fn conjugate_gradients(
    a: impl Fn(&[f64], &mut [f64]),
    m: &Multigrid,
    b: &[f64],
    x: &mut [f64],
    tolerance: f64,
    max: usize,
    cancel: &std::sync::atomic::AtomicBool,
) -> CgReport {
    let n = b.len();
    let size = dot(b, b).sqrt();
    let mut q = vec![0.0; n];
    let residual = |x: &[f64], q: &mut [f64]| -> Vec<f64> {
        a(x, q);
        b.iter().zip(q.iter()).map(|(b, q)| b - q).collect()
    };
    let mut r = residual(x, &mut q);
    let mut rel = dot(&r, &r).sqrt() / size.max(1e-300);
    let mut report = CgReport {
        iterations: 0,
        rel_residual: rel,
        converged: rel <= tolerance || size == 0.0,
        cancelled: false,
    };
    if report.converged {
        return report;
    }
    let mut z = vec![0.0; n];
    m.apply(&r, &mut z);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    while report.iterations < max {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            report.cancelled = true;
            return report;
        }
        a(&p, &mut q);
        let pq = dot(&p, &q);
        if pq <= 0.0 || !pq.is_finite() {
            break;
        }
        let alpha = rz / pq;
        add(x, alpha, &p);
        let old = r.clone();
        add(&mut r, -alpha, &q);
        report.iterations += 1;
        rel = dot(&r, &r).sqrt() / size;
        if rel <= tolerance {
            break;
        }
        m.apply(&r, &mut z);
        // The flexible form forgives a preconditioner that is not quite symmetric.
        let next = dot(&r, &z);
        let beta = (next - dot(&old, &z)) / rz;
        rz = next;
        p.par_iter_mut()
            .with_min_len(CHUNK)
            .zip(&z)
            .for_each(|(p, z)| *p = z + beta * *p);
    }
    // The running value drifts; report the real one.
    r = residual(x, &mut q);
    report.rel_residual = dot(&r, &r).sqrt() / size;
    report.converged = report.rel_residual <= 2.0 * tolerance;
    report
}
