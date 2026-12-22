//! Just enough binary glTF for a level: each mesh stored once, every placement a node with its matrix.

use crate::skins::{self, Skin};
use serde_json::{Value, json};
use std::path::Path;

/// What a corner wears: its colour, and its place on a picture as `_TEX` holds it (u and v as half floats, the
/// picture's layer, the paint in 5, 6 and 5 bits).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Wear {
    pub rgb: [u8; 3],
    /// How much of a cut-out picture is there (255: all).
    pub there: u8,
    pub tex: [u16; 4],
}

impl Wear {
    pub fn plain(rgb: [u8; 3]) -> Wear {
        Wear { rgb, there: 255, tex: [0, 0, skins::NONE, 0] }
    }

    /// At a mesh's own texture coordinates.
    pub fn at(s: &Skin, uv: [u16; 2], there: u8) -> Wear {
        let [u, v] = [0, 1].map(|k| skins::unhalf(uv[k]) * s.repeats[k]);
        Wear { there: if s.cutout { there } else { 255 }, ..Wear::on(s, u, v) }
    }

    /// Laid flat over the map: `x`, `y` in metres.
    pub fn flat(s: &Skin, x: f32, y: f32) -> Wear {
        Wear::on(s, x * s.repeats[0], y * s.repeats[1])
    }

    fn on(s: &Skin, u: f32, v: f32) -> Wear {
        if s.layer == skins::NONE {
            return Wear::plain(s.rgb);
        }
        Wear { rgb: s.rgb, there: 255, tex: [skins::half(u), skins::half(v), s.layer, skins::packed(s.paint)] }
    }
}

#[derive(Default)]
pub struct Writer {
    blob: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    meshes: Vec<Value>,
    nodes: Vec<Value>,
    quantized: bool,
}

impl Writer {
    fn add(&mut self, raw: &[u8], target: u32, kind: &str, component: u32, count: usize, bounds: Option<([f32; 3], [f32; 3])>) -> usize {
        while self.blob.len() % 4 != 0 {
            self.blob.push(0);
        }
        self.views.push(json!({"buffer": 0, "byteOffset": self.blob.len(), "byteLength": raw.len(), "target": target}));
        self.blob.extend_from_slice(raw);
        let mut acc = json!({"bufferView": self.views.len() - 1, "componentType": component, "count": count, "type": kind});
        if let Some((lo, hi)) = bounds {
            acc["min"] = json!(lo);
            acc["max"] = json!(hi);
        }
        self.accessors.push(acc);
        self.accessors.len() - 1
    }

    pub fn positions(&mut self, pts: &[[f32; 3]]) -> usize {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        let mut raw = Vec::with_capacity(pts.len() * 12);
        for p in pts {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
                raw.extend_from_slice(&p[k].to_le_bytes());
            }
        }
        self.add(&raw, 34962, "VEC3", 5126, pts.len(), Some((lo, hi)))
    }

    /// A coloured mesh with its node, in the compact form: positions as whole numbers from 0 to 65535 across the mesh's
    /// bounds (KHR_mesh_quantization; the node scales them back, to about a millimetre over 40 m), a colour and
    /// a place on a picture (`_TEX`) per vertex, and 16-bit indices, so a mesh of more than 65535 vertices becomes several nodes of the same name.
    pub fn skinned(&mut self, name: &str, pos: &[[f32; 3]], wears: &[Wear], tris: &[[u32; 3]]) {
        let mut start = 0;
        while start < tris.len() {
            let mut at: std::collections::HashMap<u32, u16> = Default::default();
            let mut verts: Vec<u32> = Vec::new();
            let mut idx: Vec<u8> = Vec::new();
            let mut end = start;
            while end < tris.len() && verts.len() + 3 <= 65535 {
                for v in tris[end] {
                    let i = *at.entry(v).or_insert_with(|| {
                        verts.push(v);
                        (verts.len() - 1) as u16
                    });
                    idx.extend_from_slice(&i.to_le_bytes());
                }
                end += 1;
            }
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for v in &verts {
                for k in 0..3 {
                    lo[k] = lo[k].min(pos[*v as usize][k]);
                    hi[k] = hi[k].max(pos[*v as usize][k]);
                }
            }
            let span = [0, 1, 2].map(|k| (hi[k] - lo[k]).max(1e-3));
            let (mut raw, mut col, mut tex) = (Vec::with_capacity(verts.len() * 8), Vec::with_capacity(verts.len() * 4), Vec::with_capacity(verts.len() * 8));
            let (mut qlo, mut qhi) = ([u16::MAX; 3], [0u16; 3]);
            for v in &verts {
                for k in 0..3 {
                    let q = ((pos[*v as usize][k] - lo[k]) / span[k] * 65535.0).round() as u16;
                    qlo[k] = qlo[k].min(q);
                    qhi[k] = qhi[k].max(q);
                    raw.extend_from_slice(&q.to_le_bytes());
                }
                raw.extend_from_slice(&[0, 0]);
                // glTF colours are linear light
                col.extend(wears[*v as usize].rgb.map(|c| ((c as f32 / 255.0).powf(2.2) * 255.0).round() as u8));
                col.push(wears[*v as usize].there);
                tex.extend(wears[*v as usize].tex.iter().flat_map(|x| x.to_le_bytes()));
            }
            let p = self.add(&raw, 34962, "VEC3", 5123, verts.len(), None);
            let view = self.views.len() - 1;
            self.views[view]["byteStride"] = json!(8);
            self.accessors[p]["normalized"] = json!(true);
            self.accessors[p]["min"] = json!(qlo);
            self.accessors[p]["max"] = json!(qhi);
            let c = self.add(&col, 34962, "VEC4", 5121, verts.len(), None);
            self.accessors[c]["normalized"] = json!(true);
            let t = self.add(&tex, 34962, "VEC4", 5123, verts.len(), None);
            let i = self.add(&idx, 34963, "SCALAR", 5123, idx.len() / 2, None);
            self.meshes.push(json!({"name": name, "primitives": [{"attributes": {"POSITION": p, "COLOR_0": c, "_TEX": t}, "indices": i}]}));
            let s = span;
            self.nodes.push(json!({"name": name, "mesh": self.meshes.len() - 1, "matrix": [s[0], 0, 0, 0, 0, s[1], 0, 0, 0, 0, s[2], 0, lo[0], lo[1], lo[2], 1]}));
            self.quantized = true;
            start = end;
        }
    }

    /// Data of no kind glTF knows (the pictures); its buffer view.
    pub fn data(&mut self, raw: &[u8]) -> usize {
        while self.blob.len() % 4 != 0 {
            self.blob.push(0);
        }
        self.views.push(json!({"buffer": 0, "byteOffset": self.blob.len(), "byteLength": raw.len()}));
        self.blob.extend_from_slice(raw);
        self.views.len() - 1
    }

    pub fn mesh(&mut self, name: &str, positions: usize, tris: &[[u32; 3]]) -> usize {
        let raw: Vec<u8> = tris.iter().flatten().flat_map(|i| i.to_le_bytes()).collect();
        let idx = self.add(&raw, 34963, "SCALAR", 5125, tris.len() * 3, None);
        self.meshes.push(json!({"name": name, "primitives": [{"attributes": {"POSITION": positions}, "indices": idx}]}));
        self.meshes.len() - 1
    }

    /// `matrix` in column-vector form (row-major here; written column-major as glTF wants).
    pub fn node(&mut self, name: &str, mesh: usize, matrix: &[[f64; 4]; 4], extras: Option<Value>) {
        let mut cols = Vec::with_capacity(16);
        for c in 0..4 {
            for r in 0..4 {
                cols.push(matrix[r][c]);
            }
        }
        let mut n = json!({"name": name, "mesh": mesh, "matrix": cols});
        if let Some(e) = extras {
            n["extras"] = e;
        }
        self.nodes.push(n);
    }

    pub fn write(mut self, path: &Path, extras: Value) -> std::io::Result<usize> {
        let mut doc = json!({
            "asset": {"version": "2.0", "generator": "r6-maps", "extras": extras},
            "scene": 0,
            "scenes": [{"nodes": (0..self.nodes.len()).collect::<Vec<_>>()}],
            "nodes": self.nodes,
            "meshes": self.meshes,
            "accessors": self.accessors,
            "bufferViews": self.views,
            "buffers": [{"byteLength": self.blob.len()}],
        });
        if self.quantized {
            doc["extensionsUsed"] = json!(["KHR_mesh_quantization"]);
            doc["extensionsRequired"] = json!(["KHR_mesh_quantization"]);
        }
        let mut text = serde_json::to_vec(&doc)?;
        while text.len() % 4 != 0 {
            text.push(b' ');
        }
        while self.blob.len() % 4 != 0 {
            self.blob.push(0);
        }
        let total = 12 + 8 + text.len() + 8 + self.blob.len();
        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(&0x46546C67u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&(text.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x4E4F534Au32.to_le_bytes());
        out.extend_from_slice(&text);
        out.extend_from_slice(&(self.blob.len() as u32).to_le_bytes());
        out.extend_from_slice(&0x004E4942u32.to_le_bytes());
        out.extend_from_slice(&self.blob);
        let tmp = path.with_extension("glb.part");
        std::fs::write(&tmp, &out)?;
        std::fs::rename(&tmp, path)?;
        Ok(total)
    }
}
