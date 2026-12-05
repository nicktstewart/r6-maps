//! The game's destruction inputs: one resource per thing that cuts the level (a bullet, a pellet, a grenade,
//! a charge, a player walking through a barricade). Replays name the input of every cut by this resource's
//! id (the `source` of r6-dissect's cuts), so the viewer can size each cut as the game does.
//!
//! Layout. The resource is a tagged structure: each property is `[u16 index] f8 fb 00 00 00 00 [u32 tag]`
//! then its value. All little-endian; found by comparing the game's 153 inputs whose effect in game is known:
//!
//! - tag `d3f9d1fb`: u32 the input's shape type (0 rifle bullet, 2 shotgun, 5 Exothermic, 6 impact grenade, ...),
//!   then u32 a class (2 bullets and pellets, 1 explosives and charges, 0 the rest).
//! - tag `bff5e982` (the float -1.92 as bytes): three f32, the strength it breaks with.
//! - tag `0adcdea8`, the shape: f32 x, y, z the shape's offset from the cut's position (Exothermic: 0.5 m down,
//!   1.08 m into the wall), two u8, then two shapes as two half sizes x, y, z and two radii (for a box, the
//!   radius of the sphere around it). The first is the cut; the second is the same or smaller (an outer zone,
//!   not used yet). 8 bytes on, two u8, then f32 how far around the hit fragments break off (bullets only).
//!   The axes are the cut's rotation (r6-dissect `cuts.rotation`): for charges z points out of the wall, y up.
//! - tag `e1aeba84`, how the hole breaks: u32 a flag, f32 the most chunks and the fewest (8 and 4 for
//!   bullets, 20 and 8 for the impact grenade), f32 an unknown, f32 the smallest and largest chunk size in metres
//!   (bullets 0.05 to 0.25, charges 0.2 to 0.4), then the debris. The game breaks walls procedurally when it
//!   plays, so no hole shapes are stored.

pub const INPUT: u32 = 0x95216C40;

#[derive(Debug, Clone, serde::Serialize)]
pub struct Input {
    #[serde(rename = "type")]
    pub kind: u8,
    pub strength: [f64; 3],
    /// a box's half sizes along the cut's axes; spheres have none
    #[serde(rename = "box", skip_serializing_if = "Option::is_none")]
    pub half: Option<[f64; 3]>,
    #[serde(skip_serializing_if = "is_origin")]
    pub offset: [f64; 3],
    pub radius: f64,
    #[serde(rename = "outerBox", skip_serializing_if = "Option::is_none")]
    pub outer_half: Option<[f64; 3]>,
    #[serde(rename = "outerRadius", skip_serializing_if = "is_zero")]
    pub outer_radius: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub fragments: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub chunks: f64,
    #[serde(rename = "minChunks", skip_serializing_if = "is_zero")]
    pub min_chunks: f64,
    /// the smallest and largest chunk, in metres
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pieces: Option<[f64; 2]>,
}

fn is_origin(v: &[f64; 3]) -> bool {
    v.iter().all(|x| *x == 0.0)
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn find(b: &[u8], pat: &[u8]) -> Option<usize> {
    b.windows(pat.len()).position(|w| w == pat)
}

fn f32_at(b: &[u8], at: usize) -> Option<f32> {
    let v = f32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?);
    v.is_finite().then_some(v)
}

fn round(v: f32) -> f64 {
    (v as f64 * 10000.0).round() / 10000.0
}

/// Reads one input resource (kind `INPUT`), or `None` when it does not have the layout above.
pub fn read(r: &[u8]) -> Option<Input> {
    let t = find(r, &[0xFB, 0xD1, 0xF9, 0xD3])?;
    let m = find(r, &[0x82, 0xE9, 0xF5, 0xBF])?;
    let kind = *r.get(t + 4)?;
    let v3 = |at: usize| -> Option<[f64; 3]> { Some([f32_at(r, at)?, f32_at(r, at + 4)?, f32_at(r, at + 8)?].map(round)) };
    let strength = v3(m + 4)?;
    let offset = v3(m + 28)?;
    let (half, outer_half) = (v3(m + 42)?, v3(m + 54)?);
    let (radius, outer_radius) = (round(f32_at(r, m + 66)?), round(f32_at(r, m + 70)?));
    let fragments = round(f32_at(r, m + 84)?);
    let ok = |v: f64| (0.0..50.0).contains(&v);
    if !ok(radius) || !ok(outer_radius) || half.iter().chain(&outer_half).any(|h| !ok(*h)) || offset.iter().any(|o| o.abs() > 50.0)
        || !(0.0..5.0).contains(&fragments) {
        return None;
    }
    let count = |c: Option<f32>| c.map(round).filter(|c| (1.0..=100.0).contains(c) && c.fract() == 0.0).unwrap_or(0.0);
    let e = find(&r[m..], &[0x84, 0xBA, 0xAE, 0xE1]).map(|e| m + e);
    let (chunks, min_chunks, pieces) = match e {
        Some(e) => {
            let p = [f32_at(r, e + 20), f32_at(r, e + 24)];
            let pieces = match p {
                [Some(a), Some(b)] if b > 0.0 && (0.0..5.0).contains(&a) && b < 5.0 => Some([round(a), round(b)]),
                _ => None,
            };
            (count(f32_at(r, e + 8)), count(f32_at(r, e + 12)), pieces)
        }
        None => (count(f32_at(r, m + 152)), 0.0, None),
    };
    let some = |h: [f64; 3]| h.iter().any(|x| *x > 0.0).then_some(h);
    Some(Input { kind, strength, half: some(half), offset, radius, outer_half: some(outer_half), outer_radius, fragments, chunks, min_chunks, pieces })
}
