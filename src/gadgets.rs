//! The game's own models of what operators place and carry (jammers, cameras, shields, drones, the defuser), as one
//! `Gadgets.glb`. Replays name the kind of each object with a 32-bit number, its `asset`: the low half of the id of an
//! item in `datapc64.forge`.
//!
//! ```text
//! item      kinds `ITEMS` -> 0x43B5E8AF -> 0xAA587B58 -> entity (0x3ADFCF6C), each naming the next by id
//! entity    names wrappers and groups, as the maps' entities do (level.rs). An item has up to four: the object as it
//!           stands in the world (the longest record), the one in the player's hands, its preview and its sound
//! ```
//!
//! Ids are 64-bit, but objects from the game's first years have ids that fit in 32.

use crate::forge::{self, Forge, u64_at};
use crate::glb::{Wear, Writer};
use crate::index::{self, ENTITY, GROUP, Library, MATERIAL, WRAPPER};
use crate::{export, level, skins};
use anyhow::Result;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

/// Goes up when `Gadgets.glb` changes.
pub const FORMAT: u32 = 1;
pub const FILE: &str = "Gadgets.glb";
/// Kinds of items replays name: carried and placed, effects and covers, others (guns are 0x24894973).
const ITEMS: [u32; 4] = [0xCBEE7AAE, 0xC75217ED, 0x1685EACB, 0x70A88F51];
const LINKS: [u32; 2] = [0x43B5E8AF, 0xAA587B58];
const LEAST_ID: u64 = 0x40_0000;

/// One kind of object: its number in replays, and its entities with the wrappers and groups each names, longest first.
pub struct Item {
    pub asset: u32,
    pub kind: u32,
    pub entities: Vec<(u64, usize, Vec<u64>)>,
}

fn reads(n: &str) -> bool {
    n == "datapc64.forge" || n.starts_with("datapc64_ondemand") || n.starts_with("datapc64_mtx")
}

/// Every item of the game with the models it shows.
pub fn items(lib: &Library, game: &Path) -> Result<Vec<Item>> {
    let mut paths: Vec<_> = std::fs::read_dir(game)?.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".forge") && reads(&n.to_lowercase()))).collect();
    paths.sort();
    let forges: Vec<Forge> = paths.iter().filter_map(|p| Forge::open(p).ok()).collect();
    // the resources of the kinds that matter; meshes, wrappers and groups are in the library already
    type Bodies = HashMap<u64, (u32, Vec<u8>)>;
    let parts: Vec<Bodies> = forges
        .par_iter()
        .flat_map_iter(|f| f.entries().into_iter().map(move |e| (f, e)).collect::<Vec<_>>())
        .map(|(f, e)| {
            let mut out = Bodies::new();
            let Ok(body) = forge::unpack(&f.data, &e) else { return out };
            let mut o = 0usize;
            for &(id, size) in &e.resources {
                let r = &body[o.min(body.len())..(o + size as usize).min(body.len())];
                o += size as usize;
                let k = index::canon(forge::head(r).0);
                if k == ENTITY || LINKS.contains(&k) || ITEMS.contains(&k) {
                    out.insert(id, (k, r.to_vec()));
                }
            }
            out
        })
        .collect();
    let mut all = Bodies::new();
    for p in parts {
        for (id, b) in p {
            all.entry(id).or_insert(b);
        }
    }
    let names = |b: &[u8]| -> Vec<u64> {
        let from = forge::head(b).2 + 12;
        let mut seen = HashSet::new();
        (from..b.len().saturating_sub(7)).filter_map(|o| u64_at(b, o)).filter(|v| *v > LEAST_ID && seen.insert(*v)).collect()
    };
    let models = |b: &[u8]| -> Vec<u64> { names(b).into_iter().filter(|v| matches!(lib.kind(*v), Some(WRAPPER | GROUP))).collect() };
    let mut out: Vec<Item> = all
        .par_iter()
        .filter(|(_, (k, _))| ITEMS.contains(k))
        .map(|(id, (kind, _))| {
            let (mut q, mut seen, mut entities) = (VecDeque::from([(*id, 0)]), HashSet::new(), vec![]);
            while let Some((at, depth)) = q.pop_front() {
                let Some((k, b)) = all.get(&at).filter(|_| seen.insert(at)) else { continue };
                if *k == ENTITY {
                    entities.push((at, b.len(), models(b)));
                } else if depth == 0 || depth < 3 && LINKS.contains(k) {
                    q.extend(names(b).into_iter().filter(|v| all.get(v).is_some_and(|x| x.0 == ENTITY || LINKS.contains(&x.0))).map(|v| (v, depth + 1)));
                }
            }
            entities.sort_by_key(|e| std::cmp::Reverse(e.1));
            Item { asset: *id as u32, kind: *kind, entities }
        })
        .collect();
    out.sort_by_key(|i| (i.asset, i.kind));
    Ok(out)
}

/// The entity an item is drawn from: the one that stands in the world, but where that is made of the pieces it breaks into
/// (Mira's window, Castle's panel, barricades) the next, which has it whole. Of its models, those the next one has too
/// when they share some: the rest are other states (an Evil Eye's shell, broken off).
fn shown(lib: &Library, i: &Item) -> Option<(u64, Vec<u64>)> {
    let with: Vec<_> = i.entities.iter().filter(|e| !e.2.is_empty()).collect();
    let first = with.first()?;
    let Some(next) = with.get(1) else { return Some((first.0, first.2.clone())) };
    if first.2.iter().any(|m| lib.kind(*m) == Some(GROUP)) && !next.2.iter().any(|m| lib.kind(*m) == Some(GROUP)) {
        return Some((next.0, next.2.clone()));
    }
    let both: Vec<u64> = first.2.iter().copied().filter(|m| next.2.contains(m)).collect();
    // (one alone in common may be a lamp)
    Some((first.0, if both.len() < 2 { first.2.clone() } else { both }))
}

/// Smaller parts than this (metres) are not drawn: lamps and sockets of a centimetre.
const LEAST: f32 = 0.02;
/// Models of more triangles have the corners within 1/`GRAIN` of their size merged, then within more.
const BUDGET: usize = 3000;
const GRAIN: f32 = 90.0;
/// The colour of parts whose picture is not one.
const STEEL: [u8; 3] = [104, 108, 114];

/// Writes `Gadgets.glb`: a node named by its entity for each model, in the levels' frame (y up), one colour for each of its
/// materials (glass has an alpha of 90); its `extras.items` say which entity each asset (hex, as replays give it) shows.
pub fn build(lib: &Library, game: &Path, out: &Path) -> Result<serde_json::Value> {
    let mut items: Vec<(Item, (u64, Vec<u64>))> = items(lib, game)?.into_iter().filter_map(|i| { let s = shown(lib, &i)?; Some((i, s)) }).collect();
    // the bomb, which is part of the maps and no item: asset 0
    items.push((Item { asset: 0, kind: 0, entities: vec![] }, (export::BOMB, vec![export::BOMB])));
    let mats = lib.ids_of(&[MATERIAL]);
    let meshes: HashSet<u64> = lib.meshes.keys().copied().collect();
    let mesh_of = |holder: u64| lib.small.get(&holder).map(|b| { let mut s = HashSet::new(); level::refs(b, &meshes, 0).into_iter().filter(|m| s.insert(*m)).collect::<Vec<_>>() }).unwrap_or_default();
    let holders: HashSet<u64> = items.iter().flat_map(|i| i.1.1.clone()).collect();
    let of: HashMap<u64, Vec<u64>> = holders.into_iter().map(|h| (h, mesh_of(h))).collect();
    let mut want: Vec<u64> = of.values().flatten().copied().collect();
    want.sort();
    want.dedup();
    let bodies = lib.read_meshes(&want);
    let mut w = Writer::default();
    let mut drawn: HashMap<u64, bool> = HashMap::new();
    let mut index = serde_json::Map::new();
    let mut n = 0usize;
    for (i, (entity, models)) in &items {
        let any = *drawn.entry(*entity).or_insert_with(|| {
            let (mut pos, mut wears, mut tris): (Vec<[f32; 3]>, Vec<Wear>, Vec<[u32; 3]>) = Default::default();
            for (h, mesh) in models.iter().flat_map(|h| of[h].iter().map(move |m| (h, m))) {
                let Some((p, t)) = bodies.get(mesh).and_then(|b| level::decode_mesh(b).ok()) else { continue };
                let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
                for v in &p {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v[k]);
                        hi[k] = hi[k].max(v[k]);
                    }
                }
                let size = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max);
                // (over 12 m: an effect's range, not an object)
                if t.is_empty() || !(LEAST..12.0).contains(&size) {
                    continue;
                }
                let worn = level::materials(lib, *h, *mesh, &mats);
                let ends: Vec<(u32, u8)> = level::submeshes(&bodies[mesh]).unwrap_or_default().iter().scan(0, |n, x| { *n += x.0; Some((*n, x.1)) }).collect();
                let parts: Vec<Option<Wear>> = (0..ends.len().max(1)).map(|k| {
                    let m = worn.get(ends.get(k).map(|e| e.1 as usize).unwrap_or(0))?;
                    if skins::kind(lib, *m) == skins::Kind::Hidden {
                        return None;
                    }
                    // most of what operators carry is painted by masks (a colour's strength says which paint goes there)
                    let c = lib.colors.get(m).map(|l| skins::painted(l.rgb, skins::own_paint(lib, *m))).filter(|c| c.iter().max().unwrap() - c.iter().min().unwrap() < 90 && *c.iter().min().unwrap() < 225);
                    let glass = skins::kind(lib, *m) == skins::Kind::Glass;
                    Some(Wear { there: if glass { 90 } else { 255 }, ..Wear::plain(c.unwrap_or(STEEL)) })
                }).collect();
                // each triangle with its part, as in export.rs
                let t: Vec<[u32; 4]> = t.iter().map(|t| [t[0], t[1], t[2], ends.partition_point(|e| e.0 <= t[0]) as u32]).collect();
                let (mut p, mut t) = (p, t);
                let mut cell = size / GRAIN;
                while t.len() > BUDGET && cell < size / 20.0 {
                    (p, t) = export::cluster(&p, &t, lo, cell).unwrap_or((p, t));
                    cell *= 1.3;
                }
                let mut at: HashMap<(u32, u32), u32> = HashMap::new();
                for t in &t {
                    let Some(wear) = parts.get(t[3] as usize).copied().flatten() else { continue };
                    tris.push([0, 1, 2].map(|k| *at.entry((t[k], t[3])).or_insert_with(|| {
                        let v = p[t[k] as usize];
                        pos.push([v[0], v[2], -v[1]]);
                        wears.push(wear);
                        pos.len() as u32 - 1
                    })));
                }
            }
            if !tris.is_empty() {
                w.skinned(&format!("{entity:x}"), &pos, &wears, &tris);
                n += tris.len();
            }
            !tris.is_empty()
        });
        if any {
            index.insert(format!("{:08X}", i.asset), serde_json::json!(format!("{entity:x}")));
        }
    }
    let count = index.len();
    let bytes = w.write(&out.join(FILE), serde_json::json!({"format": FORMAT, "items": index}))?;
    Ok(serde_json::json!({"items": count, "models": drawn.values().filter(|d| **d).count(), "triangles": n, "bytes": bytes}))
}
