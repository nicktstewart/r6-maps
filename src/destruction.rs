//! The game's destruction inputs: one resource per thing that cuts the level (a bullet, a pellet, a grenade,
//! a charge, a player walking through a barricade). Replays name the input of every cut by this resource's
//! id (the `source` of r6-dissect's cuts), so the viewer can size each cut as the game does.
//!
//! Layout, found by comparing inputs whose effect in game is known (all little-endian, after a name and a
//! few ids of varying length):
//!
//! - `d3f9d1fb` then a u8: the input's shape type (0 rifle bullet, 2 shotgun, 6 impact grenade, ...).
//! - `bff5e982` (the float -1.92), then three f32: the strength it breaks with on each axis.
//! - 38 bytes on, six f32: a box's half sizes (-x, +x, -y, +y, -z, +z), zero for spheres.
//! - then two f32: the radius (for a box, the radius of the sphere around it).
//! - 18 bytes on, one f32: how far around the hit fragments break off (bullets only).
//! - 152 bytes after the -1.92, one f32: most likely the number of chunks the hole breaks into (8 to 16 for
//!   bullets, 20 for the impact grenade). The game breaks walls procedurally, so no hole shapes are stored.

pub const INPUT: u32 = 0x95216C40;

#[derive(Debug, Clone, serde::Serialize)]
pub struct Input {
    #[serde(rename = "type")]
    pub kind: u8,
    pub strength: [f64; 3],
    #[serde(rename = "box", skip_serializing_if = "Option::is_none")]
    pub half: Option<[f64; 6]>,
    pub radius: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub fragments: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub chunks: f64,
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
    let strength = [f32_at(r, m + 4)?, f32_at(r, m + 8)?, f32_at(r, m + 12)?].map(round);
    let mut half = [0f64; 6];
    for (i, h) in half.iter_mut().enumerate() {
        *h = round(f32_at(r, m + 42 + 4 * i)?);
    }
    let radius = round(f32_at(r, m + 66)?);
    let fragments = round(f32_at(r, m + 84)?);
    let chunks = f32_at(r, m + 152).map(round).filter(|c| (1.0..=100.0).contains(c) && c.fract() == 0.0).unwrap_or(0.0);
    if !(0.0..50.0).contains(&radius) || half.iter().any(|h| !(0.0..50.0).contains(h)) || !(0.0..5.0).contains(&fragments) {
        return None;
    }
    Some(Input { kind, strength, half: half.iter().any(|h| *h > 0.0).then_some(half), radius, fragments, chunks })
}
