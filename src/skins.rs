//! What surfaces wear: each material's own picture, how large it lies, and the paint an object puts on it.
//!
//! ```text
//! material  +380, +384 (from its payload) how often the picture repeats per unit of the mesh's texture coordinates
//!           (one unit is a metre), f32 each; +834 its own paint, RGBA f32
//! entity    u32 0xE75325AD, u64 material, then its paint on that material: RGBA f32, one for each layer (the first
//!           is the one the walls and floors show)
//!           u32 0xDA61FCA4, u64 material, u64 the one worn in its place
//!           u32 0x050002DF, u32, 20 bytes, u64 material: one for each part of a breakable entity
//! ```
//!
//! A material's shader (u64 at +16) says what its picture's alpha means: on walls and floors it is something else (how
//! layers mix, gloss), on everything laid over them it is where the picture is.
//!
//! Paint is sRGB, and 0.73 (half of full light) leaves the picture as it is: most walls share a few grey pictures and
//! get their colour from the paint alone. The pictures are the game's smaller copies (`_textures0`), 256 pixels a
//! side, as BC1 blocks, which graphics cards read without unpacking.

use crate::colors::{self, Rgb, Slot0};
use crate::forge::{self, f32_at, u32_at, u64_at};
use crate::index::{self, Library};
use rayon::prelude::*;
use std::collections::HashMap;

pub const SIZE: usize = 256;
/// Mip levels of a picture: 256 down to 1.
pub const MIPS: usize = 9;
/// The paint that leaves a picture as it is.
pub const NEUTRAL: Rgb = [186, 186, 186];
/// The layer of a surface with no picture: its vertex colour is all there is.
pub const NONE: u16 = u16::MAX;

/// Shaders of whole surfaces.
const SURFACES: [u64; 3] = [0x8b5ccb684, 0x3bd13b9e, 0x8b5ccb66b];
/// Shaders of grime: stains and dirt the game fades into the wall under them. Cut out at an edge they are only patches
/// of another colour (Fortress's outer walls), so they are left out.
const GRIME: [u64; 3] = [0x15552754dc, 0x62639341c1, 0x8b5ccb6a4];
/// Two pictures mixed by the vertices: outdoor ground and worn walls, but also stains that fade out over what is under
/// them. Only their place tells which (export.rs).
const BLEND: u64 = 0x14bccbdb;
/// Light falling through a window (Fortress), which would stand in the room as solid planes. Left out like grime.
const LIGHT: u64 = 0x1e972cca2d;
/// The metal mesh plaster is laid on, round windows, doors and corners: under the plaster in the game.
const LATH: u64 = 0x595f584;
const GLASS: u64 = 0x523ba2bf;
/// A photographer's colour chart, on a square the game places in most rooms and does not show (67 on Clubhouse).
const CHART: u64 = 0x61fc74d2;
/// Shaders of what is laid over a wall or floor: signs, paint, cracks, moss.
const DECALS: [u64; 9] = [0x3f79acc4, 0x11b168e48, 0x157bf45621, 0x178e220d, 0x8b5ccb6a1, 0x155526d8f7, 0x157bf5a064, 0x155527545b, 0x33271bc2a];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Surface,
    /// Drawn only where its picture is: signs, cracks, moss, leaves, fences.
    Cutout,
    /// The same, lying on a wall or floor.
    Decal,
    Glass,
    Grime,
    /// A surface, or a stain when one lies right behind it.
    Blend,
    /// Never drawn by the game.
    Hidden,
}

impl Kind {
    pub fn cut(self) -> bool {
        matches!(self, Kind::Cutout | Kind::Decal)
    }
}

pub fn kind(lib: &Library, material: u64) -> Kind {
    let Some(b) = lib.small.get(&material) else { return Kind::Surface };
    if b.windows(8).any(|w| w == CHART.to_le_bytes()) {
        return Kind::Hidden;
    }
    // after the shader: whether the picture's alpha cuts it out (+29), and whether it is see-through (+32)
    let at = forge::head(b).2 + 24;
    let flag = |o: usize| b.get(at + o).is_some_and(|v| *v == 1);
    match u64_at(b, forge::head(b).2 + 16) {
        _ if flag(32) => Kind::Glass,

        Some(LIGHT | LATH) => Kind::Hidden,
        Some(GLASS) => Kind::Glass,
        Some(BLEND) => Kind::Blend,
        Some(s) if GRIME.contains(&s) => Kind::Grime,
        Some(s) if DECALS.contains(&s) => Kind::Decal,
        Some(s) if !SURFACES.contains(&s) || flag(29) => Kind::Cutout,
        _ => Kind::Surface,
    }
}

/// Whether an overlay's picture has no holes by the game's own flag: it is faded or mixed by the vertices instead, and may
/// be the ground itself (Oregon's yard).
pub fn loose(lib: &Library, material: u64) -> bool {
    matches!(kind(lib, material), Kind::Cutout | Kind::Decal) && lib.small.get(&material).is_some_and(|b| b.get(forge::head(b).2 + 24 + 29) == Some(&0))
}

const PAINT: u32 = 0xE75325AD;
const SWAP: u32 = 0xDA61FCA4;
const PART: u32 = 0x050002DF;

fn tagged(entity: &[u8], tag: u32) -> impl Iterator<Item = usize> {
    let tag = tag.to_le_bytes();
    let mut o = 80;
    std::iter::from_fn(move || {
        let i = entity.get(o..)?.windows(4).position(|w| w == tag)?;
        o += i + 4;
        Some(o)
    })
}

/// The materials an entity wears in place of its model's. Models come with stand-ins ("OVERRIDE ME PAPER") for some.
pub fn swaps(entity: &[u8]) -> HashMap<u64, u64> {
    tagged(entity, SWAP).filter_map(|o| Some((u64_at(entity, o)?, u64_at(entity, o + 8)?))).collect()
}

/// The materials of a breakable entity's parts, after its swaps; empty for others. Its model may name more, which the
/// game does not draw.
pub fn parts(entity: &[u8]) -> std::collections::HashSet<u64> {
    tagged(entity, PART).filter_map(|o| u64_at(entity, o + 24)).filter(|m| *m != 0).collect()
}

fn rgba(b: &[u8], o: usize) -> Option<Rgb> {
    let v = [0, 1, 2, 3].map(|k| f32_at(b, o + 4 * k).unwrap_or(f32::NAN));
    // the game allows a little over 1
    (v.iter().all(|x| (0.0..=4.0).contains(x)) && v[3] == 1.0).then(|| [0, 1, 2].map(|k| (v[k].min(1.0) * 255.0).round() as u8))
}

/// The paint an entity puts on each of its materials.
pub fn paints(entity: &[u8]) -> HashMap<u64, Rgb> {
    let tag = PAINT.to_le_bytes();
    let mut out = HashMap::new();
    let mut o = 0;
    while let Some(i) = entity.get(o..).and_then(|s| s.windows(4).position(|w| w == tag)) {
        let at = o + i;
        if let (Some(m), Some(c)) = (u64_at(entity, at + 4), rgba(entity, at + 12)) {
            out.entry(m).or_insert(c);
        }
        o = at + 4;
    }
    out
}

/// A material's own paint.
pub fn own_paint(lib: &Library, material: u64) -> Rgb {
    lib.small.get(&material).and_then(|b| rgba(b, forge::head(b).2 + 834)).unwrap_or(NEUTRAL)
}

/// How often a material's picture repeats per metre.
pub fn repeats(lib: &Library, material: u64) -> [f32; 2] {
    let ok = |v: Option<f32>| v.filter(|x| x.is_finite() && (0.01..=64.0).contains(&x.abs())).unwrap_or(1.0);
    lib.small.get(&material).map(|b| { let at = forge::head(b).2; [ok(f32_at(b, at + 380)), ok(f32_at(b, at + 384))] }).unwrap_or([1.0; 2])
}

pub fn linear(c: u8) -> f32 {
    (c as f32 / 255.0).powf(2.2)
}

/// A picture's average colour under a paint.
pub fn painted(rgb: Rgb, paint: Rgb) -> Rgb {
    [0, 1, 2].map(|k| ((linear(rgb[k]) * linear(paint[k]) * 2.0).min(1.0).powf(1.0 / 2.2) * 255.0).round() as u8)
}

/// Five, six and five bits of a paint.
pub fn packed(c: Rgb) -> u16 {
    let q = |v: u8, n: u32| (v as u32 * n + 127) / 255;
    (q(c[0], 31) << 11 | q(c[1], 63) << 5 | q(c[2], 31)) as u16
}

pub fn half(v: f32) -> u16 {
    let b = v.to_bits();
    let (s, e, m) = ((b >> 16 & 0x8000) as u16, (b >> 23 & 0xff) as i32 - 112, b >> 13 & 0x3ff);
    if e <= 0 {
        s // (under 0.00006: nothing)
    } else if e >= 31 {
        s | 0x7bff
    } else {
        // rounded up where the rest is over a half; a carry runs into the exponent, as it should
        s | ((((e as u32) << 10 | m) + (b >> 12 & 1)).min(0x7bff)) as u16
    }
}

pub fn unhalf(h: u16) -> f32 {
    let (s, e, m) = (if h & 0x8000 != 0 { -1.0 } else { 1.0 }, (h >> 10 & 31) as i32, (h & 0x3ff) as f32);
    match e {
        0 => s * m * 2f32.powi(-24),
        31 => 0.0,
        _ => s * (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

/// The pictures as one block of data: every picture's 256-pixel level, then every one's 128-pixel level, and so on.
/// Pictures that cannot be read are left out of the map (a picture's pixels, and whether its holes count -> its
/// layer).
pub fn pictures(lib: &Library, want: &[(u64, bool)], slots: &HashMap<u64, Slot0>) -> (HashMap<(u64, bool), u16>, Vec<u8>) {
    let done: Vec<((u64, bool), Vec<Vec<u8>>)> = want
        .par_iter()
        .filter_map(|p| Some((*p, picture(&colors::tail(lib, p.0, NEED)?, slots.get(&p.0)?, p.1)?)))
        .collect();
    let mut blob = Vec::with_capacity(done.len() * 43_704);
    for level in 0..MIPS {
        for (_, mips) in &done {
            blob.extend_from_slice(&mips[level]);
        }
    }
    (done.iter().enumerate().map(|(i, (p, _))| (*p, i as u16)).collect(), blob)
}

/// Enough of the end of a picture's data for its levels up to 512 pixels, 16 bytes a block.
const NEED: usize = 512 * 512 * 4 / 3 + 4096;

fn level_bytes(w: usize, h: usize, block: usize) -> usize {
    w.div_ceil(4).max(1) * h.div_ceil(4).max(1) * block
}

fn picture(tail: &[u8], s: &Slot0, cutout: bool) -> Option<Vec<Vec<u8>>> {
    let end = tail.len().checked_sub(colors::FOOTER)?;
    // which levels are there, and in which form: their bytes must add up
    let (mut w, mut h) = (s.width as usize, s.height as usize);
    if w == 0 || h == 0 || w > 1 << 14 || h > 1 << 14 {
        return None;
    }
    let chain = |w: usize, h: usize, n: usize| (0..n).map(|k| ((w >> k).max(1), (h >> k).max(1))).collect::<Vec<_>>();
    let sum = |c: &[(usize, usize)], b: usize| c.iter().map(|&(w, h)| level_bytes(w, h, b)).sum::<usize>();
    let mut n = s.levels.clamp(1, 15) as usize;
    let (levels, block) = loop {
        let c = chain(w, h, n);
        if let Some(b) = [8, 16].into_iter().find(|&b| sum(&c, b) == s.bytes as usize) {
            break (c, b);
        }
        if n == 1 || (w < 4 && h < 4) {
            return None;
        }
        (w, h, n) = ((w / 2).max(1), (h / 2).max(1), n - 1);
    };
    let holes = cutout && block == 16; // BC1 pictures have none
    let from = |k: usize| end.checked_sub(sum(&levels[k..], block));
    // square pictures large enough: their own blocks, as they are
    if let Some(k) = levels.iter().position(|&l| l == (SIZE, SIZE)).filter(|k| !holes && levels.len() - k == MIPS) {
        let mut at = from(k)?;
        return (0..MIPS)
            .map(|i| {
                let n = level_bytes(SIZE >> i, SIZE >> i, block);
                let b = tail.get(at..at + n)?;
                at += n;
                Some(if block == 8 { b.chunks_exact(8).flat_map(solid).collect() } else { b.chunks_exact(16).flat_map(|c| four_colours(&c[8..])).collect() })
            })
            .collect();
    }
    // others are drawn onto a square: from the smallest level that is at least as large
    let k = levels.iter().rposition(|&(w, h)| w.min(h) >= SIZE).or_else(|| levels.iter().position(|&(w, h)| w.max(h) <= 512)).unwrap_or(0);
    let (w, h) = levels[k];
    let at = from(k)?;
    let px = unpack(tail.get(at..at + level_bytes(w, h, block))?, w, h, block);
    let mut img: Vec<[f32; 4]> = (0..SIZE * SIZE)
        .map(|i| {
            let (x, y) = (i % SIZE, i / SIZE);
            let span = |v: usize, n: usize| { let a = v * n / SIZE; (a, ((v + 1) * n / SIZE).max(a + 1)) };
            let ((x0, x1), (y0, y1)) = (span(x, w), span(y, h));
            // (colours weighed by how much is there, so holes' own colour does not bleed into the edges)
            let mut c = [0f32; 4];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let v = px[yy * w + xx];
                    let a = if holes { v[3] as f32 / 255.0 } else { 1.0 };
                    for q in 0..3 {
                        c[q] += v[q] as f32 * a;
                    }
                    c[3] += a;
                }
            }
            c.map(|v| v / ((x1 - x0) * (y1 - y0)) as f32)
        })
        .collect();
    let mut out = Vec::new();
    let mut n = SIZE;
    loop {
        out.push(pack(&img, n));
        if n == 1 {
            break;
        }
        let m = n / 2;
        img = (0..m * m)
            .map(|i| {
                let (x, y) = (i % m * 2, i / m * 2);
                [0, 1, 2, 3].map(|q| (img[y * n + x][q] + img[y * n + x + 1][q] + img[(y + 1) * n + x][q] + img[(y + 1) * n + x + 1][q]) / 4.0)
            })
            .collect();
        n = m;
    }
    Some(out)
}

/// The colour half of a BC3 block as a BC1 block: BC3 always means four colours, BC1 only when the first is larger.
fn four_colours(b: &[u8]) -> [u8; 8] {
    let (c0, c1) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]));
    let bits = u32_at(b, 4).unwrap_or(0);
    let (c0, c1, bits) = if c0 > c1 { (c0, c1, bits) } else if c0 < c1 { (c1, c0, bits ^ 0x5555_5555) } else { (c0, c1, 0) };
    let mut o = [0; 8];
    o[..2].copy_from_slice(&c0.to_le_bytes());
    o[2..4].copy_from_slice(&c1.to_le_bytes());
    o[4..].copy_from_slice(&bits.to_le_bytes());
    o
}

/// A BC1 block without holes: a picture's third colour is black there in the game, and would be a hole here.
fn solid(b: &[u8]) -> [u8; 8] {
    let mut o: [u8; 8] = b.try_into().unwrap();
    if u16::from_le_bytes([b[0], b[1]]) <= u16::from_le_bytes([b[2], b[3]]) {
        let bits = u32_at(b, 4).unwrap_or(0);
        let third = bits & bits >> 1 & 0x5555_5555; // where the index is 3: take 2, between the two ends
        o[4..].copy_from_slice(&(bits & !third).to_le_bytes());
    }
    o
}

/// The 16 alphas of a BC3 block.
fn alphas(a: &[u8]) -> [u8; 16] {
    let (x, y) = (a[0] as u32, a[1] as u32);
    let bits = (0..6).fold(0u64, |n, i| n | (a[2 + i] as u64) << (8 * i));
    std::array::from_fn(|t| match (bits >> (3 * t) & 7) as u32 {
        0 => x,
        1 => y,
        i if x > y => ((8 - i) * x + (i - 1) * y) / 7,
        6 => 0,
        7 => 255,
        i => ((6 - i) * x + (i - 1) * y) / 5,
    } as u8)
}

fn unpack(b: &[u8], w: usize, h: usize, block: usize) -> Vec<[u8; 4]> {
    let (bw, mut out) = (w.div_ceil(4), vec![[0u8; 4]; w * h]);
    for (i, c) in b.chunks_exact(block).enumerate() {
        let alpha = if block == 16 { alphas(c) } else { [255; 16] };
        let c = &c[block - 8..];
        let (c0, c1) = (u16::from_le_bytes([c[0], c[1]]), u16::from_le_bytes([c[2], c[3]]));
        let (a, z) = (colors::rgb565(c0), colors::rgb565(c1));
        let mix = |f: i32, g: i32, d: i32| [0, 1, 2].map(|k| ((a[k] * f + z[k] * g) / d) as u8);
        let four = block == 16 || c0 > c1;
        let pal = [mix(1, 0, 1), mix(0, 1, 1), if four { mix(2, 1, 3) } else { mix(1, 1, 2) }, if four { mix(1, 2, 3) } else { mix(1, 1, 2) }];
        let bits = u32_at(c, 4).unwrap_or(0);
        for t in 0..16 {
            let (x, y) = (i % bw * 4 + t % 4, i / bw * 4 + t / 4);
            if x < w && y < h {
                let p = pal[(bits >> (2 * t) & 3) as usize];
                out[y * w + x] = [p[0], p[1], p[2], alpha[t]];
            }
        }
    }
    out
}

/// BC1 blocks of a square picture (colours weighed by their fourth part, how much is there): each block's two ends are
/// its darkest and lightest pixels, and pixels less than half there are holes.
fn pack(img: &[[f32; 4]], n: usize) -> Vec<u8> {
    let bw = n.div_ceil(4);
    let mut out = Vec::with_capacity(bw * bw * 8);
    for by in 0..bw {
        for bx in 0..bw {
            let raw: [[f32; 4]; 16] = std::array::from_fn(|t| img[(by * 4 + t / 4).min(n - 1) * n + (bx * 4 + t % 4).min(n - 1)]);
            let px = raw.map(|c| [0, 1, 2].map(|k| c[k] / c[3].max(1e-3)));
            let there = raw.map(|c| c[3] >= 0.5);
            let holes = !there.iter().all(|t| *t);
            let lum = |c: &[f32; 3]| c[0] * 0.3 + c[1] * 0.6 + c[2] * 0.1;
            let hi = px.iter().zip(&there).filter(|x| *x.1).map(|x| *x.0).max_by(|a, b| lum(a).total_cmp(&lum(b))).unwrap_or_default();
            let lo = px.iter().zip(&there).filter(|x| *x.1).map(|x| *x.0).min_by(|a, b| lum(a).total_cmp(&lum(b))).unwrap_or_default();
            let q = |c: [f32; 3]| ((c[0] / 255.0 * 31.0).round() as u16) << 11 | ((c[1] / 255.0 * 63.0).round() as u16) << 5 | (c[2] / 255.0 * 31.0).round() as u16;
            let (mut c0, mut c1) = (q(hi), q(lo));
            if (c0 < c1) != holes {
                (c0, c1) = (c1, c0);
            }
            let (a, z) = (colors::rgb565(c0).map(|v| v as f32), colors::rgb565(c1).map(|v| v as f32));
            let d = [0, 1, 2].map(|k| z[k] - a[k]);
            let l = d.iter().map(|v| v * v).sum::<f32>();
            let mut bits = 0u32;
            if holes {
                // first end no larger than the second: three colours, and index 3 a hole
                for (t, p) in px.iter().enumerate() {
                    let f = if l > 0.0 { (0..3).map(|k| (p[k] - a[k]) * d[k]).sum::<f32>() / l } else { 0.0 };
                    bits |= if there[t] { [0, 2, 1][(f * 2.0).round().clamp(0.0, 2.0) as usize] } else { 3 } << (2 * t);
                }
            } else if c0 > c1 && l > 0.0 {
                for (t, p) in px.iter().enumerate() {
                    let f = (0..3).map(|k| (p[k] - a[k]) * d[k]).sum::<f32>() / l;
                    bits |= [0, 2, 3, 1][(f * 3.0).round().clamp(0.0, 3.0) as usize] << (2 * t);
                }
            }
            out.extend_from_slice(&c0.to_le_bytes());
            out.extend_from_slice(&c1.to_le_bytes());
            out.extend_from_slice(&bits.to_le_bytes());
        }
    }
    out
}

/// What a surface wears: its picture's layer (`NONE` without one), its paint, its average colour under that paint,
/// and how often the picture repeats per metre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skin {
    pub material: u64,
    pub layer: u16,
    pub paint: Rgb,
    pub rgb: Rgb,
    pub repeats: [f32; 2],
    pub cutout: bool,
}

/// The skins of one map's materials.
pub struct Skins<'a> {
    lib: &'a Library,
    slots: HashMap<u64, Slot0>, // material -> its picture
    layers: HashMap<(u64, bool), u16>, // picture, and whether its holes count -> layer
    pub blob: Vec<u8>,
}

impl<'a> Skins<'a> {
    /// `materials`: each with whether it is worn by a whole surface whatever its shader (the game's own floors and plaster).
    pub fn new(lib: &'a Library, materials: impl Iterator<Item = (u64, bool)>) -> Skins<'a> {
        let textures = lib.ids_of(&[index::TEXTURE]);
        let mut ms: Vec<(u64, bool)> = materials.collect();
        ms.sort();
        ms.dedup();
        // masks and unreadable pictures are not in `colors`
        let slots: HashMap<u64, Slot0> = ms.iter().map(|m| m.0).filter(|m| lib.colors.contains_key(m)).filter_map(|m| Some((m, colors::slot0(lib, m, &textures)?))).collect();
        let by: HashMap<u64, Slot0> = slots.values().map(|s| (s.pixels, *s)).collect();
        let mut want: Vec<(u64, bool)> = ms.iter().filter_map(|(m, whole)| Some((slots.get(m)?.pixels, !whole && kind(lib, *m).cut()))).collect();
        want.sort();
        want.dedup();
        let (layers, blob) = pictures(lib, &want, &by);
        Skins { lib, slots, layers, blob }
    }

    pub fn count(&self) -> usize {
        self.layers.len()
    }

    pub fn of(&self, material: u64, paint: Option<Rgb>) -> Option<Skin> {
        self.worn(material, paint, false)
    }

    /// What a whole surface wears: its picture has no holes, whatever its shader.
    pub fn whole(&self, material: u64, paint: Option<Rgb>) -> Option<Skin> {
        self.worn(material, paint, true)
    }

    fn worn(&self, material: u64, paint: Option<Rgb>, whole: bool) -> Option<Skin> {
        let look = self.lib.colors.get(&material)?;
        let paint = paint.unwrap_or_else(|| own_paint(self.lib, material));
        let cutout = !whole && kind(self.lib, material).cut();
        let layer = self.slots.get(&material).and_then(|s| self.layers.get(&(s.pixels, cutout))).copied().unwrap_or(NONE);
        Some(Skin { material, layer, paint, rgb: painted(look.rgb, paint), repeats: repeats(self.lib, material), cutout })
    }
}
