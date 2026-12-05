//! Just enough binary glTF for a level: each mesh stored once, every placement a node with its matrix.

use serde_json::{Value, json};
use std::path::Path;

#[derive(Default)]
pub struct Writer {
    blob: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    meshes: Vec<Value>,
    nodes: Vec<Value>,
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
        let doc = json!({
            "asset": {"version": "2.0", "generator": "r6-maps", "extras": extras},
            "scene": 0,
            "scenes": [{"nodes": (0..self.nodes.len()).collect::<Vec<_>>()}],
            "nodes": self.nodes,
            "meshes": self.meshes,
            "accessors": self.accessors,
            "bufferViews": self.views,
            "buffers": [{"byteLength": self.blob.len()}],
        });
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
