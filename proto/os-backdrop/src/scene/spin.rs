//! A turning torus of dots: points on its surface, turned about two axes at slow incommensurate
//! rates, projected into the grid; nearer points are larger and brighter and win their cell.

use super::{backdrop, Glyph, Grid, Tones};

const U: usize = 72;
const V: usize = 26;
const MAJOR: f32 = 1.0;
const MINOR: f32 = 0.4;

pub struct Spin {
    points: Vec<[f32; 3]>,
}

impl Spin {
    pub fn new() -> Self {
        let mut points = Vec::with_capacity(U * V);
        for i in 0..U {
            let a = i as f32 / U as f32 * std::f32::consts::TAU;
            for j in 0..V {
                let b = j as f32 / V as f32 * std::f32::consts::TAU;
                let r = MAJOR + MINOR * b.cos();
                points.push([r * a.cos(), MINOR * b.sin(), r * a.sin()]);
            }
        }
        Self { points }
    }

    /// The torus turned to scene time `t`: (x, y, depth), depth −1 far .. 1 near.
    pub fn turned(&self, t: f32) -> impl Iterator<Item = [f32; 3]> + '_ {
        let (sa, ca) = (t * 0.31).sin_cos();
        let (sb, cb) = (0.55 + 0.25 * (t * 0.13).sin()).sin_cos();
        self.points.iter().map(move |p| {
            // About y, then tilted about x.
            let x = p[0] * ca + p[2] * sa;
            let z = -p[0] * sa + p[2] * ca;
            let y = p[1] * cb - z * sb;
            let z = p[1] * sb + z * cb;
            [x, y, z / (MAJOR + MINOR)]
        })
    }

    pub fn draw(&self, grid: &mut Grid, t: f32, tones: &Tones) {
        backdrop(grid, t, tones, tones.dot, 0.0);
        let (cols, rows) = (grid.cols as f32, grid.rows as f32);
        let s = rows * 0.3;
        let near = tones.tint(0x8FA9FF);
        let mut pts: Vec<[f32; 3]> = self.turned(t).collect();
        // Far to near, so nearer points are written last.
        pts.sort_by(|a, b| a[2].total_cmp(&b[2]));
        for [x, y, z] in pts {
            let k = 0.5 + 0.5 * z;
            let c = tones.fade(near, 0.65 * (1.0 - k));
            grid.put((cols * 0.5 + x * s).round() as i32, (rows * 0.5 + y * s).round() as i32, c, 0.4 + 0.5 * k, Glyph::Dot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_object_keeps_its_shape_and_place() {
        let s = Spin::new();
        for i in 0..600 {
            for [x, y, z] in s.turned(i as f32 / 30.0) {
                assert!(x.abs() <= 1.41 && y.abs() <= 1.41 && z.abs() <= 1.001, "{x} {y} {z}");
            }
        }
    }
}
