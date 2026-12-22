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
//! composite  kind 0xBF72B398 (map archive): several entities, each inside it from its own id: `id, kind` and then as
//!          above. Their matrices are the world's too
//! ```
//!
//! The world matrix is in the replays' frame: metres, Z up. Layout from Holdi601's heat3d-r6-maps (MIT).

use crate::forge::{self, f32_at, u32_at, u64_at};
use crate::index::{self, Library};
use anyhow::{Result, bail};
use std::collections::{HashMap, HashSet};

pub type Mat4 = [[f64; 4]; 4];

/// The least vertex stride of meshes with moving parts (gadgets, drones, weapons): positions as `x, y, z: f32`, normals and two
/// more runs of 4 bytes, texture coordinates, then the bones and their weights.
const SKINNED: usize = 36;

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
            if stride >= SKINNED {
                return [0, 4, 8].map(|k| f32_at(body, buf + 12 * v + k).unwrap_or(0.0));
            }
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

/// The texture coordinates of a mesh's vertices, in metres, as the half floats they are stored as. A mesh's vertex data
/// is one run for each thing: positions (8 bytes a vertex), normals, tangents, colours (the last byte mixes a material's
/// two layers), texture coordinates (4 each).
pub fn decode_uvs(body: &[u8]) -> Vec<[u16; 2]> {
    let at = forge::head(body).2;
    let w = |i: usize| u32_at(body, at + 12 + 4 * i).unwrap_or(0) as usize;
    if w(7) != 24 {
        return vec![];
    }
    let n = w(8) / 24;
    let run = at + 108 + 20 * n;
    let Some(b) = body.get(run..run + 4 * n) else { return vec![] };
    b.chunks_exact(4).map(|c| [u16::from_le_bytes([c[0], c[1]]), u16::from_le_bytes([c[2], c[3]])]).collect()
}

/// How much of each vertex is there (255: all), for what is laid over a surface: it fades out to 0 at its edges.
pub fn decode_fades(body: &[u8]) -> Vec<u8> {
    let at = forge::head(body).2;
    let w = |i: usize| u32_at(body, at + 12 + 4 * i).unwrap_or(0) as usize;
    if w(7) != 24 {
        return vec![];
    }
    let n = w(8) / 24;
    body.get(at + 108 + 16 * n..at + 108 + 20 * n).map(|b| b.chunks_exact(4).map(|c| c[3]).collect()).unwrap_or_default()
}

/// The parts of a mesh: how many vertices each has, in order, and which of its holder's materials it wears. Word 19 of
/// the mesh is their number and word 23 where their table starts (from payload+12): 268 bytes each, with a number at
/// +99 and the vertices at +102. Holders list materials in the parts' own order; the number is that same order except
/// in a fifth of the models, where it is another one (wearing by it stretches pictures wrongly on two parts in three).
/// It counts only where parts share one. None when the counts do not add up.
pub fn submeshes(body: &[u8]) -> Option<Vec<(u32, u8)>> {
    let at = forge::head(body).2;
    let w = |i: usize| u32_at(body, at + 12 + 4 * i);
    let (n, table, verts) = (w(19)? as usize, at + 12 + w(23)? as usize, w(8)? / w(7)?.max(1));
    if n == 0 || n > 64 {
        return None;
    }
    let out: Vec<(u32, u8)> = (0..n)
        .map(|k| {
            let r = table + 268 * k;
            Some((u16::from_le_bytes([*body.get(r + 102)?, *body.get(r + 103)?]) as u32, *body.get(r + 99)?))
        })
        .collect::<Option<_>>()?;
    let shared = (1..n).any(|k| out[..k].iter().any(|x| x.1 == out[k].1));
    let out = out.into_iter().enumerate().map(|(k, x)| (x.0, if shared { x.1 } else { k as u8 })).collect::<Vec<_>>();
    (out.iter().map(|x| x.0).sum::<u32>() == verts).then_some(out)
}

/// The materials a holder gives one of its meshes, in order: a wrapper's all belong to its mesh, a group names each
/// mesh and then its materials.
pub fn materials(lib: &Library, holder: u64, mesh: u64, mats: &HashSet<u64>) -> Vec<u64> {
    let Some(b) = lib.small.get(&holder) else { return vec![] };
    let group = lib.kind(holder) == Some(index::GROUP);
    let mut out = Vec::new();
    let mut on = !group;
    for o in 0..b.len().saturating_sub(7) {
        let v = u64_at(b, o).unwrap();
        if group && v == mesh {
            on = true;
        } else if group && on && lib.meshes.contains_key(&v) {
            break;
        } else if on && mats.contains(&v) {
            out.push(v);
        }
    }
    out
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

/// The entities a composite holds, each as a resource of its own.
pub fn parts_of(body: &[u8]) -> Vec<(u64, Vec<u8>)> {
    let at = forge::head(body).2;
    let starts: Vec<usize> = (at + 24..body.len().saturating_sub(76)).filter(|&o| u32_at(body, o).map(index::canon) == Some(index::ENTITY)).collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(i, &o)| {
            let (kind, id) = (u32_at(body, o)?, u64_at(body, o - 8)?);
            let end = starts.get(i + 1).map(|n| n - 8).unwrap_or(body.len());
            let mut out = vec![0u8; 8];
            out.extend(kind.to_le_bytes());
            out.extend(id.to_le_bytes());
            out.extend(&body[o..end]);
            matrix_of(&out)?;
            Some((id, out))
        })
        .collect()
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
