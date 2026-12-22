//! What the game makes as it plays: the plaster of soft walls, the boards and carpets of breakable floors, ceilings,
//! low walls beside stairs, skirting. The archives hold no mesh for them, only a flat pattern: an entity naming a group
//! whose body has, for each pattern,
//!
//! ```text
//! frame    u32 0xE6673B79, then a 4x4 matrix (16 f32, row-vector form): the pattern's frame in the entity's
//! corner   u32 0x80A1A5C6, then x, y (f32) in that frame, then the same corner in metres for the texture
//! triangle u32 0xCD4F2FF0, then three corners (u16 each), after the corners they count
//! ```
//!
//! then the corners again (its back, and its outline), and either the mesh it breaks (the game draws the mesh, and
//! the pattern only says how it breaks) or, straight away, the material it wears: then the pattern is what the game draws.
//!
//! A wall's plaster is often taller than its panel of studs: 3.5 to 4 m over 3 m, up to the ceiling. Replays name
//! these entities as the objects that shots cut. (Checked on six Calypso Casino rounds: 1926 of the 1988 cuts on
//! objects with an outline land inside it.)

use crate::colors::Rgb;
use crate::forge::{f32_at, u32_at, u64_at};
use crate::index::{self, Library};
use crate::level::{self, Mat4};
use crate::skins;
use std::collections::HashSet;

const FRAME: u32 = 0xE6673B79;
const CORNER: u32 = 0x80A1A5C6;
const TRIANGLE: u32 = 0xCD4F2FF0;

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

/// A flat pattern the game draws, in the replays' frame.
pub struct Sheet {
    pub entity: u64,
    pub pos: Vec<[f64; 3]>,
    /// Metres on the pattern, for its picture.
    pub uv: Vec<[f32; 2]>,
    pub tris: Vec<[u32; 3]>,
    pub material: u64,
    pub paint: Option<Rgb>,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
}

impl Sheet {
    pub fn flat(&self) -> bool {
        self.hi[2] - self.lo[2] < 0.05
    }
}

/// The patterns of one group that have no mesh of their own: corners (in the entity's frame), triangles, material.
type Pattern = (Vec<([f64; 3], [f32; 2])>, Vec<[u32; 3]>, u64);
fn patterns(b: &[u8], mats: &HashSet<u64>, lib: &Library) -> Vec<Pattern> {
    #[derive(Default)]
    struct Open {
        m: Mat4,
        corners: Vec<([f64; 3], [f32; 2])>,
        tris: Vec<[u32; 3]>,
        closed: bool, // its triangles are read: what follows is its back and its outline
        mesh: bool,
        material: Option<u64>,
    }
    let mut out = Vec::new();
    let mut open: Option<Open> = None;
    let mut done = |o: Option<Open>| {
        if let Some(Open { corners, tris, mesh: false, material: Some(m), .. }) = o {
            if !tris.is_empty() && tris.iter().flatten().all(|i| (*i as usize) < corners.len()) {
                out.push((corners, tris, m));
            }
        }
    };
    let mut o = 0;
    while o + 4 <= b.len() {
        match u32_at(b, o) {
            Some(FRAME) => {
                done(open.take());
                let mut m: Mat4 = [[0.0; 4]; 4];
                for (i, v) in m.iter_mut().flatten().enumerate() {
                    *v = f32_at(b, o + 4 + 4 * i).unwrap_or(f32::NAN) as f64;
                }
                if m.iter().flatten().all(|v| v.is_finite()) && (m[3][3] - 1.0).abs() < 1e-3 {
                    open = Some(Open { m, ..Default::default() });
                }
                o += 68;
                continue;
            }
            Some(CORNER) => {
                if let Some(p) = open.as_mut() {
                    if !p.tris.is_empty() {
                        p.closed = true;
                    }
                    if !p.closed {
                        let v = [4, 8, 12, 16].map(|k| f32_at(b, o + k).unwrap_or(0.0));
                        let (x, y) = (v[0] as f64, v[1] as f64);
                        p.corners.push(([0, 1, 2].map(|k| x * p.m[0][k] + y * p.m[1][k] + p.m[3][k]), [v[2], v[3]]));
                    }
                }
                o += 20;
                continue;
            }
            Some(TRIANGLE) => {
                if let Some(p) = open.as_mut().filter(|p| !p.closed) {
                    let i = u64_at(b, o + 4).unwrap_or(0);
                    p.tris.push([(i & 0xffff) as u32, (i >> 16 & 0xffff) as u32, (i >> 32 & 0xffff) as u32]);
                }
                o += 10;
                continue;
            }
            _ => {}
        }
        if let (Some(p), Some(id)) = (open.as_mut(), u64_at(b, o)) {
            if lib.meshes.contains_key(&id) {
                p.mesh |= p.material.is_none();
            } else if p.material.is_none() && mats.contains(&id) {
                p.material = Some(id);
            }
        }
        o += 1;
    }
    done(open);
    out
}

/// Every pattern a map draws.
pub fn sheets(lib: &Library, map: &str) -> Vec<Sheet> {
    let Some(m) = lib.maps.get(map) else { return vec![] };
    let groups = lib.ids_of(&[index::GROUP]);
    let mats = lib.ids_of(&[index::MATERIAL]);
    let mut cache: std::collections::HashMap<u64, Vec<Pattern>> = Default::default();
    let mut out = Vec::new();
    for (entity, body) in &m.entities {
        let Some(w) = level::matrix_of(body) else { continue };
        let mut seen = HashSet::new();
        for g in level::refs(body, &groups, 80).into_iter().filter(|g| seen.insert(*g)) {
            let Some(b) = lib.small.get(&g) else { continue };
            let all = cache.entry(g).or_insert_with(|| patterns(b, &mats, lib));
            if all.is_empty() {
                continue;
            }
            let (paints, swaps) = (skins::paints(body), skins::swaps(body));
            for (corners, tris, own) in all.iter() {
                let pos: Vec<[f64; 3]> = corners.iter().map(|(p, _)| [0, 1, 2].map(|k| p[0] * w[0][k] + p[1] * w[1][k] + p[2] * w[2][k] + w[3][k])).collect();
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for v in &pos {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v[k]);
                        hi[k] = hi[k].max(v[k]);
                    }
                }
                let material = swaps.get(own).copied().unwrap_or(*own);
                let paint = paints.get(&material).or(paints.get(own)).copied();
                out.push(Sheet { entity: *entity, pos, uv: corners.iter().map(|c| c.1).collect(), tris: tris.clone(), material, paint, lo, hi });
            }
        }
    }
    out
}
