//! One colour per material: the average of its colour texture, for what is far away or has no picture of its own in
//! the level (skins.rs has the pictures).
//!
//! ```text
//! material  names textures; each texture resource holds at payload+12 its slot:u32 (0 colour, 1 normals, 2 gloss)
//!           and at +23 the id of a texture map
//! map       kind 0x6072DD91: +73 format:u32, +77 width, +81 height, +89 mip levels, +97 bytes of the small mips,
//!           +117 the id of the pixels of its smallest mips
//! pixels    in the `_textures0` archives: a 48-byte header after the kind, then the mips from large to small, then 73
//!           bytes more. The last block of the mips is the 1x1 one: the picture's average
//! ```

use crate::forge::{self, Chunk, Forge, u32_at, u64_at};
use crate::index::{self, Library};
use crate::level;
use crate::skins;
use anyhow::Result;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub type Rgb = [u8; 3];

/// A material's average colour, and how much of the picture is there (255: all of it; dirt, moss and leaves are mostly
/// holes). The game keeps other things in some pictures' alpha too, so a low value alone does not prove holes.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub rgb: Rgb,
    pub alpha: u8,
}

/// What follows a picture's data.
pub const FOOTER: usize = 73;

/// The texture archives with the smallest mips.
fn is_small_mips(n: &str) -> bool {
    n.ends_with("_textures0.forge") && !n.contains("mtx") && !n.contains("events") && !n.contains("gui")
}

pub fn rgb565(v: u16) -> [i32; 3] {
    let (r, g, b) = ((v >> 11) as i32, ((v >> 5) & 63) as i32, (v & 31) as i32);
    [(r << 3) | (r >> 2), (g << 2) | (g >> 4), (b << 3) | (b >> 2)]
}

/// The first texel of a BC1 block.
fn bc1(b: &[u8]) -> Rgb {
    let (c0, c1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let (a, z) = (rgb565(c0), rgb565(c1));
    let mix = |f: i32, g: i32, d: i32| [0, 1, 2].map(|k| ((a[k] * f + z[k] * g) / d) as u8);
    match b[4] & 3 {
        0 => mix(1, 0, 1),
        1 => mix(0, 1, 1),
        2 if c0 > c1 => mix(2, 1, 3),
        3 if c0 > c1 => mix(1, 2, 3),
        _ => mix(1, 1, 2),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Slot0 {
    pub pixels: u64,
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    pub bytes: u32,
}

/// The colour texture of a material: the first it names in slot 0 whose map is known.
pub fn slot0(lib: &Library, material: u64, textures: &HashSet<u64>) -> Option<Slot0> {
    let body = lib.small.get(&material)?;
    level::refs(body, textures, 0).into_iter().find_map(|t| {
        let b = lib.small.get(&t)?;
        let at = forge::head(b).2;
        if u32_at(b, at + 16)? != 0 {
            return None;
        }
        let m = lib.small.get(&u64_at(b, at + 23)?)?;
        let a = forge::head(m).2;
        Some(Slot0 { pixels: u64_at(m, a + 117)?, width: u32_at(m, a + 77)?, height: u32_at(m, a + 81)?, levels: u32_at(m, a + 89)?, bytes: u32_at(m, a + 97)? })
    })
}

/// Masks (pure red, green, blue or magenta, tinted by the shader) are not the colour a surface has.
fn is_mask(c: Rgb) -> bool {
    let (hi, lo) = (c.iter().max().unwrap(), c.iter().min().unwrap());
    *hi > 200 && *hi - *lo > 170
}

/// Overlays hold masks too, some a little darker (Coastline's car park: 12, 194, 61, a neon green patch on the asphalt).
fn is_overlay_mask(c: Rgb) -> bool {
    c.iter().max().unwrap() - c.iter().min().unwrap() > 170
}

/// Where a picture's data is: its archive and blocks.
pub type Pixels = HashMap<u64, (PathBuf, Vec<Chunk>)>;

/// The last `need` bytes of a picture's data (or all of it).
pub fn tail(lib: &Library, pixels: u64, need: usize) -> Option<Vec<u8>> {
    let (path, chunks) = lib.pixels.get(&pixels)?;
    let f = Forge::open(path).ok()?;
    let (mut n, mut from) = (0usize, chunks.len());
    while from > 0 && n < need {
        from -= 1;
        n += chunks[from].size as usize;
    }
    let mut out = Vec::with_capacity(n);
    for c in &chunks[from..] {
        out.extend(forge::chunk_bytes(&f.data, c).ok()?);
    }
    Some(out)
}

/// The average colour of each material, and where the pictures are.
pub fn read(lib: &Library, game: &Path, materials: &HashSet<u64>) -> Result<(HashMap<u64, Look>, Pixels)> {
    let textures = lib.ids_of(&[index::TEXTURE]);
    let of: HashMap<u64, Slot0> = materials.iter().filter_map(|m| Some((*m, slot0(lib, *m, &textures)?))).collect();
    let want: HashSet<u64> = of.values().map(|s| s.pixels).collect();
    let mut paths: Vec<_> = std::fs::read_dir(game)?.filter_map(|e| Some(e.ok()?.path())).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| is_small_mips(&n.to_lowercase()))).collect();
    paths.sort();
    let found: HashMap<u64, (Vec<u8>, (PathBuf, Vec<Chunk>))> = paths
        .par_iter()
        .flat_map_iter(|p| {
            let mut out = Vec::new();
            if let Ok(f) = Forge::open(p) {
                f.each_single(|id, blocks| {
                    if want.contains(&id) {
                        // only the end of the data: the last chunk (and the one before, when it is short)
                        let chunks: Vec<_> = blocks.chunks.iter().rev().take(2).collect();
                        let mut tail = Vec::new();
                        for c in chunks.into_iter().rev() {
                            tail.extend(forge::chunk_bytes(&f.data, c).unwrap_or_default());
                        }
                        let from = tail.len().saturating_sub(FOOTER + 16);
                        out.push((id, (tail.split_off(from), (p.clone(), blocks.chunks.clone()))));
                    }
                });
            }
            out
        })
        .collect();
    let looks = of.iter().filter_map(|(m, s)| Some((*m, decode(&found.get(&s.pixels)?.0, s.bytes % 16 == 0).filter(|c| !is_mask(c.rgb) && !(is_overlay_mask(c.rgb) && skins::kind(lib, *m) == skins::Kind::Decal))?))).collect();
    Ok((looks, found.into_iter().map(|(id, (_, at))| (id, at)).collect()))
}

/// The last 1x1 mip before the footer (chains of 8-byte blocks add up to an odd number of them, 16-byte ones cannot). The pictures are BC1 (8 bytes a block) or BC3 (16, its last 8 the colours, laid
/// out as BC1), so the last 8 bytes are its colours either way.
fn decode(tail: &[u8], bc3: bool) -> Option<Look> {
    let end = tail.len().checked_sub(FOOTER)?;
    let rgb = tail.get(end.checked_sub(8)?..end).map(bc1)?;
    let alpha = match tail.get(end.checked_sub(16)?..end - 8) {
        Some(a) if bc3 => {
            // the first texel's alpha: two ends and the steps between them
            let (x, y) = (a[0] as u32, a[1] as u32);
            match (a[2] & 7) as u32 {
                0 => x,
                1 => y,
                i if x > y => ((8 - i) * x + (i - 1) * y) / 7,
                6 => 0,
                7 => 255,
                i => ((6 - i) * x + (i - 1) * y) / 5,
            }
        }
        _ => 255,
    };
    Some(Look { rgb, alpha: alpha as u8 })
}
