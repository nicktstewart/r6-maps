//! The plaster faces of soft walls. The game makes them as it plays, so the archives hold no mesh for them, only
//! their outline: an entity naming a group whose body has, instead of meshes,
//!
//! ```text
//! frame    u32 0xE6673B79, then a 4x4 matrix (16 f32, row-vector form): the outline's frame in the entity's
//! corner   u32 0x80A1A5C6, then x, y (f32) in that frame, then the same corner in metres for the texture
//! ```
//!
//! A wall's plaster is often taller than its panel of studs: 3.5 to 4 m over 3 m, up to the ceiling. Replays name
//! these entities as the objects that shots cut. (Checked on six Calypso Casino rounds: 1926 of the 1988 cuts on
//! objects with an outline land inside it.)

use crate::colors::Rgb;
use crate::forge::{f32_at, u32_at};
use crate::index::{self, Library};
use crate::level::{self, Mat4};
use crate::skins;
use std::collections::HashSet;

const FRAME: u32 = 0xE6673B79;
const CORNER: u32 = 0x80A1A5C6;

#[derive(Clone, Debug)]
pub struct Face {
    pub entity: u64,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    /// The material its group names, and the paint the entity puts on it.
    pub material: Option<(u64, Option<Rgb>)>,
}

impl Face {
    /// The axis an upright face looks along (0 or 1); None for floors, ceilings and slanted faces.
    pub fn axis(&self) -> Option<usize> {
        let e = [0, 1, 2].map(|k| self.hi[k] - self.lo[k]);
        let k = if e[0] < e[1] { 0 } else { 1 };
        (e[k] < 0.05 && e[2] > 1.0).then_some(k)
    }
}

/// The corners of an outline in its entity's frame; empty when the group holds none.
fn outline(b: &[u8]) -> Vec<[f64; 3]> {
    let find = |tag: u32, from: usize| (from..b.len().saturating_sub(3)).find(|&o| u32_at(b, o) == Some(tag));
    let Some(at) = find(FRAME, 0) else { return vec![] };
    let mut m: Mat4 = [[0.0; 4]; 4];
    for (i, v) in m.iter_mut().flatten().enumerate() {
        let Some(x) = f32_at(b, at + 4 + 4 * i) else { return vec![] };
        *v = x as f64;
    }
    if !m.iter().flatten().all(|v| v.is_finite()) || (m[3][3] - 1.0).abs() > 1e-3 {
        return vec![];
    }
    let mut out = Vec::new();
    let mut o = at;
    while let Some(c) = find(CORNER, o) {
        o = c + 4;
        if let (Some(x), Some(y)) = (f32_at(b, c + 4), f32_at(b, c + 8)) {
            if x.abs() < 200.0 && y.abs() < 200.0 {
                out.push([0, 1, 2].map(|k| x as f64 * m[0][k] + y as f64 * m[1][k] + m[3][k]));
            }
        }
    }
    out
}

/// Every plaster outline of a map, as its bounds in the replays' frame.
pub fn faces(lib: &Library, map: &str) -> Vec<Face> {
    let Some(m) = lib.maps.get(map) else { return vec![] };
    let groups = lib.ids_of(&[index::GROUP]);
    let mats: HashSet<u64> = lib.colors.keys().copied().collect();
    let mut out = Vec::new();
    for (entity, body) in &m.entities {
        let Some(w) = level::matrix_of(body) else { continue };
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        let mut worn = Vec::new();
        for g in level::refs(body, &groups, 80) {
            let Some(b) = lib.small.get(&g) else { continue };
            let corners = outline(b);
            if !corners.is_empty() {
                worn.extend(level::refs(b, &mats, 0));
            }
            for p in corners {
                for k in 0..3 {
                    let v = p[0] * w[0][k] + p[1] * w[1][k] + p[2] * w[2][k] + w[3][k];
                    lo[k] = lo[k].min(v);
                    hi[k] = hi[k].max(v);
                }
            }
        }
        if lo[0].is_finite() {
            // the painted one, if any: the others are the studs' and the broken edges'
            let paints = skins::paints(body);
            let material = worn.iter().find(|m| paints.contains_key(m)).or(worn.first()).map(|m| (*m, paints.get(m).copied()));
            out.push(Face { entity: *entity, lo, hi, material });
        }
    }
    out
}

/// The faces of the wall panel `lo`..`hi`: upright, along it, within 15 cm of it, and over at least half its length
/// and height.
pub fn of_panel<'a>(faces: &'a [Face], lo: [f64; 3], hi: [f64; 3]) -> Vec<&'a Face> {
    let k = if hi[0] - lo[0] < hi[1] - lo[1] { 0 } else { 1 };
    let over = |f: &Face, a: usize| f.hi[a].min(hi[a]) - f.lo[a].max(lo[a]) >= 0.5 * (hi[a] - lo[a]);
    faces.iter().filter(|f| f.axis() == Some(k) && f.lo[k] > lo[k] - 0.15 && f.hi[k] < hi[k] + 0.15 && over(f, 1 - k) && over(f, 2)).collect()
}
