//! A map as placed meshes, from the archives' resources.
//!
//! ```text
//! mesh     kind 0xABEB2DFB (mesh banks). After `kind, id, kind`, u32 words: ..., [7] vertex stride,
//!          [8] vertex bytes, [9] index bytes, ...; at payload+108 the buffer: positions first, one
//!          `x, y, z, s: i16` per vertex (position = xyz * s / 32768), the other streams, then u16
//!          triangle indices (padded with repeated triangles)
//! wrapper  kind 0x7DFEB735: names one mesh (by id)
//! group    kind 0xADBF7FFE: several meshes: a breakable object
//! entity   kind 0x3ADFCF6C (map archive): `kind, id, kind`, its 4x4 world matrix (16 f32, row-vector
//!          form, translation in 12..14), then components naming wrappers or groups
//! ```
//!
//! The world matrix is in the replays' frame: metres, Z up. Layout from Holdi601's heat3d-r6-maps (MIT).

use crate::forge::{self, f32_at, u32_at, u64_at};
use crate::index::{self, Library};
use anyhow::{Result, bail};
use std::collections::{HashMap, HashSet};

pub type Mat4 = [[f64; 4]; 4];

/// (positions, triangles) of a mesh's first level of detail.
pub fn decode_mesh(body: &[u8]) -> Result<(Vec<[f32; 3]>, Vec<[u32; 3]>)> {
    let (kind, _, at) = forge::head(body);
    if kind != index::MESH {
        bail!("not a mesh ({kind:#x})");
    }
    let w = |i: usize| u32_at(body, at + 12 + 4 * i).unwrap_or(0) as usize;
    let (stride, vbytes, ibytes) = (w(7), w(8), w(9));
    if stride == 0 || vbytes % stride != 0 {
        bail!("mesh with an unexpected vertex layout");
    }
    let count = vbytes / stride;
    let buf = at + 108;
    if buf + vbytes + ibytes > body.len() || count * 8 > vbytes {
        bail!("mesh runs past its resource");
    }
    let i16_at = |p: usize| i16::from_le_bytes([body[p], body[p + 1]]) as f32;
    let pos: Vec<[f32; 3]> = (0..count)
        .map(|v| {
            let p = buf + 8 * v;
            let s = i16_at(p + 6) / 32768.0;
            [i16_at(p) * s, i16_at(p + 2) * s, i16_at(p + 4) * s]
        })
        .collect();
    let n = ibytes / 2 / 3;
    let mut seen = HashSet::new();
    let mut tris = Vec::with_capacity(n);
    for t in 0..n {
        let p = buf + vbytes + 6 * t;
        let a = u16::from_le_bytes([body[p], body[p + 1]]) as u32;
        let b = u16::from_le_bytes([body[p + 2], body[p + 3]]) as u32;
        let c = u16::from_le_bytes([body[p + 4], body[p + 5]]) as u32;
        if a == b || b == c || a == c || a.max(b).max(c) as usize >= count {
            continue;
        }
        let mut k = [a, b, c];
        k.sort();
        if seen.insert(k) {
            tris.push([a, b, c]); // the padding repeats triangles: keep each once, in order
        }
    }
    Ok((pos, tris))
}

/// An entity's world matrix (row-vector form: p' = [p, 1] M), or None.
pub fn matrix_of(body: &[u8]) -> Option<Mat4> {
    let (kind, _, at) = forge::head(body);
    if at + 80 > body.len() || u32_at(body, at + 12)? != kind {
        return None;
    }
    let mut m = [[0f64; 4]; 4];
    for (i, v) in m.iter_mut().flatten().enumerate() {
        *v = f32_at(body, at + 16 + 4 * i)? as f64;
    }
    if !m.iter().flatten().all(|v| v.is_finite()) || (m[3][3] - 1.0).abs() > 1e-4 || (0..3).any(|r| m[r][3].abs() > 1e-4) {
        return None;
    }
    Some(m)
}

/// Each 8-byte value from `start` on that is one of `ids`, in offset order.
pub fn refs(body: &[u8], ids: &HashSet<u64>, start: usize) -> Vec<u64> {
    if body.len() < 8 {
        return vec![];
    }
    (start..=body.len() - 8).filter_map(|o| u64_at(body, o)).filter(|v| ids.contains(v)).collect()
}

fn dedup(v: Vec<u64>) -> Vec<u64> {
    let mut seen = HashSet::new();
    v.into_iter().filter(|x| seen.insert(*x)).collect()
}

#[derive(Clone, Debug)]
pub struct Placed {
    pub entity: u64,
    pub mesh: u64,
    pub via: u64,
    pub group: bool,
    pub matrix: Mat4,
}

/// Every mesh the map's entities place, with its world matrix.
pub fn placements(lib: &Library, map: &str) -> Vec<Placed> {
    let Some(m) = lib.maps.get(map) else { return vec![] };
    let holders = lib.ids_of(&[index::WRAPPER, index::GROUP]);
    let meshes: HashSet<u64> = lib.meshes.keys().copied().collect();
    let mut mesh_of: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (eid, body) in &m.entities {
        let Some(mat) = matrix_of(body) else { continue };
        for h in dedup(refs(body, &holders, 80)) {
            let ms = mesh_of
                .entry(h)
                .or_insert_with(|| lib.small.get(&h).map(|hb| dedup(refs(hb, &meshes, 0))).unwrap_or_default());
            for &mid in ms.iter() {
                if seen.insert((*eid, mid, h)) {
                    out.push(Placed { entity: *eid, mesh: mid, via: h, group: lib.kind(h) == Some(index::GROUP), matrix: mat });
                }
            }
        }
    }
    out
}

/// Whether a wrapper draws its mesh only with materials that name no texture: such materials dress the wide
/// flat ground plates that run under and through a map's buildings.
pub fn untextured(lib: &Library, holder: u64, mats: &HashSet<u64>, textures: &HashSet<u64>, cache: &mut HashMap<u64, bool>) -> bool {
    if let Some(v) = cache.get(&holder) {
        return *v;
    }
    let found = if lib.kind(holder) == Some(index::WRAPPER) {
        let ms = dedup(lib.small.get(&holder).map(|b| refs(b, mats, 0)).unwrap_or_default());
        !ms.is_empty() && ms.iter().all(|m| lib.small.get(m).map(|b| refs(b, textures, 0).is_empty()).unwrap_or(true))
    } else {
        false
    };
    cache.insert(holder, found);
    found
}
