//! Every resource the maps need, found across the installation's archives in one pass.
//!
//! heat3d-r6-maps unpacks the archives to about 10 GB of files first. This keeps only what a level needs:
//! the small resources (wrappers, groups, materials, the map's entities) in memory, and for meshes only
//! where they are, so they can be decompressed again when a map is built. Nothing is written to disk.

use crate::forge::{self, Forge};
use anyhow::Result;
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const MESH: u32 = 0xABEB2DFB;
pub const WRAPPER: u32 = 0x7DFEB735;
pub const GROUP: u32 = 0xADBF7FFE;
pub const ENTITY: u32 = 0x3ADFCF6C;
/// An object made of whole entities, one after another: desks with their drawers, tables, cupboards, crates (Y11S4's id).
/// A quarter of a map's furniture is in these: about 440 on each.
pub const COMPOSITE: u32 = 0xBF72B398;
pub const WORLD: u32 = 0xB4F9751B;
pub const MATERIAL: u32 = 0x505A2021;
pub const TEXTURE: u32 = 0x87CE3D94;
pub const TEXTURE_MAP: u32 = 0x6072DD91;

/// Builds differ in the type ids of everything but meshes. The constants above are heat3d-r6-maps' (late 2026
/// builds); these are the same types in Y11S4, found by structure (an entity holds a 4x4 transform at +16, a wrapper
/// names one mesh, a group names several, the world's id is the replays' map id).
const ALIASES: [(u32, u32); 6] = [
    (0xE195240F, ENTITY),
    (0x9F29B3C5, WRAPPER),
    (0xA1FADE37, GROUP),
    (0x65C5B9B0, WORLD),
    (0xAAE211B3, MATERIAL),
    (0x170DC9ED, TEXTURE),
];

/// A resource's type, with the build-specific ids mapped to the constants above.
pub fn canon(kind: u32) -> u32 {
    ALIASES.iter().find(|a| a.0 == kind).map(|a| a.1).unwrap_or(kind)
}

/// Where a mesh is: archive, entry, and its bytes within the entry's data.
#[derive(Clone, Copy, Debug)]
pub struct Loc {
    pub archive: u16,
    pub entry: usize,
    pub offset: u32,
    pub size: u32,
}

#[derive(Default)]
pub struct MapArchive {
    pub entities: Vec<(u64, Vec<u8>)>,
    pub world: Option<u64>,
}

pub struct Library {
    pub archives: Vec<Forge>,
    pub kinds: HashMap<u64, u32>,
    pub small: HashMap<u64, Vec<u8>>,
    pub meshes: HashMap<u64, Loc>,
    pub maps: HashMap<String, MapArchive>, // archive key (pvp04_clubhouse) -> its entities
    pub inputs: HashMap<u64, crate::destruction::Input>, // destruction inputs, by the id replays name them with
    pub colors: HashMap<u64, crate::colors::Look>, // each material's average colour (colors.rs)
    pub pixels: crate::colors::Pixels, // where the materials' pictures are
}

/// The archives a level draws on, in name order: the map archives (all of them: maps share models), the mesh
/// banks and the shared archives.
pub fn select(game: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(game)? {
        let p = e?.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()).map(str::to_lowercase) else { continue };
        if !name.ends_with(".forge") {
            continue;
        }
        if map_key(&name).is_some() || is_mesh_bank(&name) || is_shared(&name) {
            out.push(p);
        }
    }
    out.sort();
    Ok(out)
}

/// `pvp04_clubhouse` for `datapc64_pvp04_clubhouse_mod.forge`; None for anything but a map archive.
pub fn map_key(name: &str) -> Option<String> {
    let n = name.to_lowercase();
    let rest = n.strip_prefix("datapc64_")?;
    if !rest.starts_with("pvp") || n.contains("_bnk_") || !n.ends_with(".forge") {
        return None;
    }
    let digits: String = rest[3..].chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let after = &rest[3 + digits.len()..];
    let word: String = after.strip_prefix('_')?.chars().take_while(|c| c.is_ascii_lowercase()).collect();
    if word.is_empty() { None } else { Some(format!("pvp{digits}_{word}")) }
}

fn is_mesh_bank(n: &str) -> bool {
    !n.contains("mtx") && n.ends_with("_mesh.forge") && n.contains("_bnk_")
}

fn is_shared(n: &str) -> bool {
    n == "datapc64.forge" || (n.starts_with("datapc64_ondemand") && n.ends_with(".forge"))
}

const KEEP_SMALL: [u32; 5] = [WRAPPER, GROUP, MATERIAL, TEXTURE, TEXTURE_MAP];

impl Library {
    /// Reads every selected archive once (in parallel), decompressing each entry to see what it holds.
    pub fn build(paths: &[PathBuf], progress: &(dyn Fn(&str) + Sync)) -> Result<Library> {
        let archives: Vec<Forge> = paths.iter().map(|p| Forge::open(p)).collect::<Result<_>>()?;
        struct Part {
            kinds: Vec<(u64, u32)>,
            small: Vec<(u64, Vec<u8>)>,
            meshes: Vec<(u64, Loc)>,
            inputs: Vec<(u64, crate::destruction::Input)>,
            map: Option<(String, MapArchive)>,
        }
        let done = Mutex::new(0usize);
        let parts: Vec<Part> = archives
            .par_iter()
            .enumerate()
            .map(|(ai, f)| {
                let name = f.path.file_name().unwrap().to_string_lossy().to_lowercase();
                let key = map_key(&name);
                let mut part = Part { kinds: vec![], small: vec![], meshes: vec![], inputs: vec![], map: None };
                let mut map = MapArchive::default();
                for e in f.entries() {
                    let Ok(body) = forge::unpack(&f.data, &e) else { continue };
                    let mut p = 0usize;
                    for &(rid, size) in &e.resources {
                        let r = &body[p..(p + size as usize).min(body.len())];
                        let kind = canon(forge::head(r).0);
                        if kind == MESH {
                            part.kinds.push((rid, kind));
                            part.meshes.push((rid, Loc { archive: ai as u16, entry: e.start, offset: p as u32, size }));
                        } else if KEEP_SMALL.contains(&kind) {
                            part.kinds.push((rid, kind));
                            part.small.push((rid, r.to_vec()));
                        } else if kind == crate::destruction::INPUT {
                            if let Some(i) = crate::destruction::read(r) {
                                part.inputs.push((rid, i));
                            }
                        } else if key.is_some() && kind == ENTITY {
                            map.entities.push((rid, r.to_vec()));
                        } else if key.is_some() && kind == COMPOSITE {
                            map.entities.extend(crate::level::parts_of(r));
                        } else if key.is_some() && kind == WORLD && map.world.is_none() {
                            map.world = Some(rid);
                        }
                        p += size as usize;
                    }
                }
                if let Some(k) = key {
                    part.map = Some((k, map));
                }
                let mut n = done.lock().unwrap();
                *n += 1;
                progress(&format!("read {name} ({}/{})", *n, archives.len()));
                part
            })
            .collect();
        let mut lib = Library { archives: vec![], kinds: HashMap::new(), small: HashMap::new(), meshes: HashMap::new(), maps: HashMap::new(), inputs: HashMap::new(), colors: HashMap::new(), pixels: HashMap::new() };
        // first archive (in name order) wins, as in heat3d-r6-maps
        for part in parts {
            for (id, k) in part.kinds {
                lib.kinds.entry(id).or_insert(k);
            }
            for (id, b) in part.small {
                lib.small.entry(id).or_insert(b);
            }
            for (id, l) in part.meshes {
                lib.meshes.entry(id).or_insert(l);
            }
            for (id, i) in part.inputs {
                lib.inputs.entry(id).or_insert(i);
            }
            if let Some((k, m)) = part.map {
                lib.maps.entry(k).or_insert(m);
            }
        }
        lib.archives = archives;
        // the materials' colours: a level without them is still a level
        if let Some(game) = paths.first().and_then(|p| p.parent()) {
            progress("reading the materials' colours");
            let mats = lib.ids_of(&[MATERIAL]);
            (lib.colors, lib.pixels) = crate::colors::read(&lib, game, &mats).unwrap_or_default();
        }
        Ok(lib)
    }

    pub fn kind(&self, id: u64) -> Option<u32> {
        self.kinds.get(&id).copied()
    }

    pub fn ids_of(&self, kinds: &[u32]) -> std::collections::HashSet<u64> {
        self.kinds.iter().filter(|(_, k)| kinds.contains(k)).map(|(id, _)| *id).collect()
    }

    /// The bodies of these meshes, decompressing each entry that holds any of them once.
    pub fn read_meshes(&self, ids: &[u64]) -> HashMap<u64, Vec<u8>> {
        let mut by_entry: HashMap<(u16, usize), Vec<(u64, Loc)>> = HashMap::new();
        for id in ids {
            if let Some(l) = self.meshes.get(id) {
                by_entry.entry((l.archive, l.entry)).or_default().push((*id, *l));
            }
        }
        let groups: Vec<_> = by_entry.into_iter().collect();
        groups
            .par_iter()
            .flat_map_iter(|((a, at), want)| {
                let f = &self.archives[*a as usize];
                let body = forge::read_entry(&f.data, *at).and_then(|e| forge::unpack(&f.data, &e)).unwrap_or_default();
                want.iter()
                    .filter_map(|(id, l)| body.get(l.offset as usize..(l.offset + l.size) as usize).map(|b| (*id, b.to_vec())))
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}
