//! One map as a level: `<out>/<Map>.glb` and `<out>/<Map>.json`.
//!
//! The .glb is ordinary glTF (Y up): the replays' `(x, y, z)` is written as `(x, z, -y)`, a rotation, so
//! nothing is mirrored. Nodes are named for what they are:
//!
//! - `ground` (faces pointing up: floors, stairs, roofs) and `structure` (walls and everything else);
//! - `plate boards` for the flat surfaces the game makes when it plays: breakable floors, carpets and ceilings; `sheet`
//!   for the others (low walls beside stairs, skirting, plaster past its panel of studs), see plaster.rs;
//! - `decal` for what is painted or stuck on a surface: signs, cracks, moss. Only where something lies behind it;
//! - `decor` for posters, signs and boards stuck flat on a soft wall: thin upright fixed parts inside its bounds;
//! - `foliage` for trees and tall hedges (2.5 m and over), so a floor plan can leave out their canopies;
//! - `breakable:<shape>`, each with the entity's id in `extras.entity` (the level-object id the replays use):
//!   `wall` (soft walls), `railing` (banisters), `hatch`, `floor` (larger breakable floors), `window` (glass),
//!   `decor` (paintings, posters, mirrors and screens hung on walls), `stairs` (breakable stair treads) and
//!   `object` (furniture, props, barricades); `object:<entity>` is a gas pipe or fire extinguisher, a part of its own.
//!
//! The .json lists every breakable object with its bounds in the replays' frame: the facts the 2D floor
//! plans can be checked against without shipping any geometry.

use crate::colors::Rgb;
use crate::glb::Wear;
use crate::skins::{self, Skin, Skins};
use crate::glb::Writer;
use crate::index::{self, Library};
use crate::level::{self, Mat4, Placed};
use crate::plaster;
use anyhow::Result;
use serde_json::json;
use std::collections::HashMap;
use std::path::Path;

/// The level format version: levels written by an older one should be rebuilt (the viewer level changed in 0.2; 11 leaves out hulls; 12 names trees `foliage`; 13 has the materials' colours, and stores positions and indices in 16 bits; 14 has soft walls' plaster: its height and ids; 15 has the game's pictures; 16 draws the game's own floors, ceilings and low walls, and each object's own materials; 17 has the furniture the game stores in pieces, and leaves out decals; 18 keeps the edges of the ground outside the building; 19 has gas pipes and fire extinguishers whole, each a part of its own).
pub const FORMAT: u32 = 19;
/// What a surface without a known colour gets.
const PLAIN: Rgb = [150, 152, 156];
/// Objectives, by the models that draw them: a bomb (two for each of a map's sites) and Secure Area's container (one).
pub const BOMB: u64 = 0x43BDB880;
const CONTAINER: u64 = 0xD400732E;
/// The group of every hatch.
const HATCH: u64 = 0x7ae5c60;
/// What bursts in a round, the same two models on every map: gas pipes and fire extinguishers. Each is a part of its own,
/// `breakable:object:<entity>`, so that a viewer can take it away when the replay says it went.
const GAS_PIPE: u64 = 0x60F0FAC86A;
const EXTINGUISHER: u64 = 0x5FFF471C58;
/// What is left of a gas pipe: its pieces up to this height (metres).
const PIPE_STUB: f32 = 0.31;
/// The pieces leave a hole at 1.2 to 1.6 m, which a plain pipe inside them closes: how wide (radius) and how high it is.
const PIPE_CORE: (f32, f32) = (0.092, 1.9);
/// Overlays with less of their picture there than this are not drawn as one colour.
const DECAL_ALPHA: u8 = 150;
pub const PROP_TRIANGLES: usize = 1500;
pub const PROP_SIZE: f32 = 15.0;
pub const PROP_BUDGET: usize = 600;
pub const VOLUME: f64 = 20.0;
pub const GROUND: f32 = 0.7;
pub const REACH: f64 = 600.0;
/// glTF (Y up) from the replays' frame: (x, y, z) -> (x, z, -y).
const C: Mat4 = [[1., 0., 0., 0.], [0., 0., 1., 0.], [0., -1., 0., 0.], [0., 0., 0., 1.]];

/// Archive key -> the map's name as the replays give it.
pub fn map_name(key: &str) -> String {
    let n = match key {
        "pvp01_house" => "House",
        "pvp02_oregon" => "Oregon",
        "pvp04_clubhouse" => "Clubhouse",
        "pvp05_plane" => "Presidential Plane",
        "pvp06_yacht" => "Yacht",
        "pvp07_consulate" => "Consulate",
        "pvp08_bank" => "Bank",
        "pvp09_kanal" => "Kanal",
        "pvp10_chalet" => "Chalet",
        "pvp11_university" => "Bartlett University",
        "pvp12_russiancafe" => "Kafe Dostoyevsky",
        "pvp13_border" => "Border",
        "pvp14_favela" => "Favela",
        "pvp15_temple" => "Skyscraper",
        "pvp16_ibiza" => "Coastline",
        "pvp17_themepark" => "Theme Park",
        "pvp19_tower" => "Tower",
        "pvp20_italy" => "Villa",
        "pvp22_morocco" => "Fortress",
        "pvp23_australia" => "Outback",
        "pvp24_countryclub" => "Emerald Plains",
        "pvp25_nighthaven" => "Nighthaven Labs",
        "pvp26_viperstrike" => "Lair",
        "pvp27_stadiumalpha" => "Stadium Alpha",
        "pvp28_stadiumbeta" => "Stadium Bravo",
        "pvp29_privatecasino" => "Calypso Casino",
        _ => key,
    };
    n.to_string()
}

pub fn file_stem(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>().trim_matches('-').to_string()
}

fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut m = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            m[r][c] = (0..4).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    m
}

fn transpose(a: &Mat4) -> Mat4 {
    let mut m = [[0.0; 4]; 4];
    for r in 0..4 {
        for c in 0..4 {
            m[r][c] = a[c][r];
        }
    }
    m
}

/// Whether an upright pane hangs on a wall: a static part, thin through the pane, covers the pane's middle 80 %
/// and has a face 0 to 12 cm behind the pane, while no static part holds the pane inside its own thickness.
fn hung_on(lo: [f64; 3], hi: [f64; 3], parts: &[([f64; 3], [f64; 3])]) -> bool {
    let n = if hi[0] - lo[0] < hi[1] - lo[1] { 0 } else { 1 };
    let a = 1 - n;
    let (ma, mz) = ((hi[a] - lo[a]) * 0.1, (hi[2] - lo[2]) * 0.1);
    let covers = |plo: &[f64; 3], phi: &[f64; 3]| plo[a] <= lo[a] + ma && phi[a] >= hi[a] - ma && plo[2] <= lo[2] + mz && phi[2] >= hi[2] - mz;
    let mut backed = false;
    for (plo, phi) in parts {
        if !covers(plo, phi) || phi[n] - plo[n] > 0.8 {
            continue;
        }
        if plo[n] < lo[n] - 0.005 && phi[n] > hi[n] + 0.005 {
            return false; // set inside the wall: a window
        }
        let gap = (lo[n] - phi[n]).max(plo[n] - hi[n]);
        if (-0.03..=0.12).contains(&gap) {
            backed = true;
        }
    }
    backed
}

/// Whether a breakable's pieces climb along it: the lowest piece in each 25 cm slice across the panel rises by more
/// than 0.8 m, in step with the position (correlation above 0.9).
fn sloped(lo: [f64; 3], hi: [f64; 3], pieces: &[([f64; 3], [f64; 3])]) -> bool {
    let ax = if hi[0] - lo[0] >= hi[1] - lo[1] { 0 } else { 1 };
    let n = (((hi[ax] - lo[ax]) / 0.25).ceil() as usize).max(1);
    let mut feet = vec![f64::INFINITY; n];
    for (plo, phi) in pieces {
        let mid = (plo[ax] + phi[ax]) / 2.0;
        let k = (((mid - lo[ax]) / 0.25).max(0.0) as usize).min(n - 1);
        feet[k] = feet[k].min(plo[2]);
    }
    let pts: Vec<(f64, f64)> = feet.iter().enumerate().filter(|(_, z)| z.is_finite()).map(|(k, z)| (k as f64, *z)).collect();
    if pts.len() < 4 {
        return false;
    }
    let (zmin, zmax) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    let m = pts.len() as f64;
    let (mx, mz) = (pts.iter().map(|p| p.0).sum::<f64>() / m, pts.iter().map(|p| p.1).sum::<f64>() / m);
    let (sxz, sxx, szz) = pts.iter().fold((0.0, 0.0, 0.0), |a, p| (a.0 + (p.0 - mx) * (p.1 - mz), a.1 + (p.0 - mx).powi(2), a.2 + (p.1 - mz).powi(2)));
    zmax - zmin > 0.8 && sxx > 0.0 && szz > 0.0 && (sxz / (sxx * szz).sqrt()).abs() > 0.9
}

fn shape_of(lo: [f64; 3], hi: [f64; 3]) -> &'static str {
    let e = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    let (across, thin, high) = (e[0].max(e[1]), e[0].min(e[1]), e[2]);
    if across >= 1.5 && thin <= 0.5 && high >= 2.0 {
        "wall"
    } else if high <= 0.1 && thin >= 0.5 {
        "window" // a thin flat pane: skylights and other glass laid flat
    } else if high <= 0.5 && thin >= 0.8 {
        "floor" // hatches and breakable floors (their boards are procedural: only the joists are meshes)
    } else if thin <= 0.08 && across >= 0.4 && (0.3..=2.6).contains(&high) {
        "window" // a thin upright pane: glass
    } else {
        "object"
    }
}

/// What a surface shows whose picture has holes the game ignores: such a picture is a sheet of details (screws, vents,
/// labels) mixed over its paint, so only the colour.
fn sheet_colour(s: Skin, lib: &Library) -> Skin {
    if lib.colors.get(&s.material).is_some_and(|c| c.alpha < 200) { Skin { layer: skins::NONE, cutout: false, ..s } } else { Skin { cutout: false, ..s } }
}

/// Vertex clustering on a grid grown until the mesh has at most an eighth of its triangles (never under
/// PROP_BUDGET). Only detailed props come here; floors, walls and breakables keep their exact geometry.
fn simplify<const N: usize>(pos: &[[f32; 3]], tris: &[[u32; N]]) -> (Vec<[f32; 3]>, Vec<[u32; N]>) {
    let budget = PROP_BUDGET.max(tris.len() / 8);
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in pos {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let diag = ((0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f32>()).sqrt();
    let mut best = (pos.to_vec(), tris.to_vec());
    let mut cell = diag / 256.0;
    while cell > 0.0 && cell < diag / 6.0 {
        let Some(t) = cluster(pos, tris, lo, cell) else { break };
        let fits = t.1.len() <= budget;
        best = t;
        if fits {
            break;
        }
        cell *= 1.4;
    }
    best
}

/// Vertex clustering on a grid of `cell` (in the mesh's own units) from `lo`: every vertex moves to the mean of its
/// cell, and triangles that collapse go. None when nothing is left. A triangle's words after its three corners (the
/// part of the mesh it belongs to) are carried along.
pub(crate) fn cluster<const N: usize>(pos: &[[f32; 3]], tris: &[[u32; N]], lo: [f32; 3], cell: f32) -> Option<(Vec<[f32; 3]>, Vec<[u32; N]>)> {
    {
        let mut cells: HashMap<[i64; 3], usize> = HashMap::new();
        let mut sums: Vec<([f32; 3], f32)> = Vec::new();
        let inv: Vec<usize> = pos
            .iter()
            .map(|p| {
                let q = [0, 1, 2].map(|k| ((p[k] - lo[k]) / cell).floor() as i64);
                let i = *cells.entry(q).or_insert_with(|| {
                    sums.push(([0.0; 3], 0.0));
                    sums.len() - 1
                });
                for k in 0..3 {
                    sums[i].0[k] += p[k];
                }
                sums[i].1 += 1.0;
                i
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut t: Vec<[u32; N]> = Vec::new();
        for tri in tris {
            let a = [inv[tri[0] as usize], inv[tri[1] as usize], inv[tri[2] as usize]];
            if a[0] == a[1] || a[1] == a[2] || a[0] == a[2] {
                continue;
            }
            let mut k = a;
            k.sort();
            if seen.insert(k) {
                let mut n = *tri;
                for k in 0..3 {
                    n[k] = a[k] as u32;
                }
                t.push(n);
            }
        }
        if t.is_empty() {
            return None;
        }
        let mut remap = vec![u32::MAX; sums.len()];
        let mut p2 = Vec::new();
        for tri in t.iter_mut() {
            for v in tri.iter_mut().take(3) {
                let old = *v as usize;
                if remap[old] == u32::MAX {
                    remap[old] = p2.len() as u32;
                    let (s, n) = sums[old];
                    p2.push([s[0] / n, s[1] / n, s[2] / n]);
                }
                *v = remap[old];
            }
        }
        Some((p2, t))
    }
}

/// A mesh clustered no coarser than its triangles call for: on cells from `fine` up to `cell`, doubling until at most
/// `budget` triangles are left.
fn finest<const N: usize>(pos: &[[f32; 3]], tris: &[[u32; N]], lo: [f32; 3], cell: f32, fine: f32, budget: usize) -> Option<(Vec<[f32; 3]>, Vec<[u32; N]>)> {
    let mut c = fine;
    while c < cell {
        if let Some(t) = cluster(pos, tris, lo, c).filter(|t| t.1.len() <= budget) {
            return Some(t);
        }
        c *= 2.0;
    }
    cluster(pos, tris, lo, cell)
}

/// A mesh's triangles split into those facing up (ground) and the rest (structure), each with only its own vertices.
fn split<const N: usize>(pos: &[[f32; 3]], tris: &[[u32; N]], up: [f32; 3]) -> [(Vec<[f32; 3]>, Vec<[u32; N]>); 2] {
    let mut out: [(Vec<[f32; 3]>, Vec<[u32; N]>); 2] = Default::default();
    let mut remap = [vec![u32::MAX; pos.len()], vec![u32::MAX; pos.len()]];
    for q in tris {
        let t = [q[0], q[1], q[2]];
        let [a, b, c] = t.map(|i| pos[i as usize]);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let upness = if len > 0.0 { (n[0] * up[0] + n[1] * up[1] + n[2] * up[2]) / len } else { 0.0 };
        let k = if upness >= GROUND { 0 } else { 1 };
        let tri = t.map(|i| {
            let r = &mut remap[k][i as usize];
            if *r == u32::MAX {
                *r = out[k].0.len() as u32;
                out[k].0.push(pos[i as usize]);
            }
            *r
        });
        let mut n = *q;
        n[..3].copy_from_slice(&tri);
        out[k].1.push(n);
    }
    out
}

/// Detail tiers by distance (metres, across the ground) from the playable building: (reach, the cell size that
/// pieces are clustered to, the size under which a piece is left out). Tier 0 is the building itself.
/// In the building, 2 cm cells keep walls, floors and furniture edges as they are and only coarsen small curved detail; clutter
/// under 40 cm (bottles, cables, debris) goes.
const TIERS: [(f64, f32, f64); 4] = [(0.0, 0.02, 0.4), (35.0, 1.0, 1.0), (120.0, 2.0, 3.0), (f64::INFINITY, 5.0, 8.0)];
/// Outside the building, pieces at least this large (metres) keep finer cells than their tier's, from `FINE` up, as long
/// as they have at most `GROUND_DENSITY` triangles for each square metre they lie on. On cells of a metre edges move
/// inwards by up to that much: lawns and roads that meet edge to edge came apart (a dark gap round Coastline's car park)
/// and got stepped outlines. Most ground has few triangles, so with `KERB` this adds 3 % over all maps (0.2 to 9 % each).
const GROUND_SIZE: f64 = 6.0;
const FINE: f32 = 0.05;
const GROUND_DENSITY: f32 = 2.0;
/// Lower pieces than this are kerbs, steps and paving that close the gap between two of those, under a metre wide: they
/// need cells of `KERB` not to vanish.
const KERB_HEIGHT: f64 = 0.6;
const KERB: f32 = 0.25;
/// How far around the breakable walls and hatches the building's full detail reaches.
const CORE_MARGIN: f64 = 15.0;
/// A hull the game does not draw: its faces' median edge is at least this long (metres), it reaches this far over
/// the building's top, and its placements stand at least `HULL_FACES` steep faces in the building.
const HULL_EDGE: f64 = 8.0;
const HULL_OVER: f64 = 15.0;
const HULL_FACES: usize = 10;
/// Trees: at least this tall (bushes and hedges under it stay) and no wider than this.
const TREE_HEIGHT: f64 = 2.5;
const TREE_WIDTH: f64 = 30.0;
/// Merged meshes are cut into squares this wide, so the viewer can skip what is off screen.
const CHUNK: f64 = 40.0;

/// Whether a mesh is leaves: at least 100 separate pieces, most triangles in pieces of 8 or fewer (cards), most faces
/// turned away from every axis, and the cards filling one blob (half-metre cells, each card filling the cells its box
/// covers; the largest touching group holds 70 % of them), which scattered debris and rows of decals do not.
fn foliage(pos: &[[f32; 3]], tris: &[[u32; 3]]) -> bool {
    fn find(p: &mut [usize], x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        let mut y = x;
        while p[y] != r {
            let n = p[y];
            p[y] = r;
            y = n;
        }
        r
    }
    // pieces: triangles joined by shared corners (by position, as split vertices share none)
    let mut parent: Vec<usize> = (0..pos.len()).collect();
    let mut at: HashMap<[i32; 3], usize> = HashMap::new();
    for (i, v) in pos.iter().enumerate() {
        let j = *at.entry(v.map(|c| (c * 1000.0).round() as i32)).or_insert(i);
        let (a, b) = (find(&mut parent, i), find(&mut parent, j));
        parent[a] = b;
    }
    for t in tris {
        let a = find(&mut parent, t[0] as usize);
        for &o in &t[1..] {
            let b = find(&mut parent, o as usize);
            if a != b {
                parent[b] = a;
            }
        }
    }
    let mut size: HashMap<usize, usize> = HashMap::new();
    for t in tris {
        *size.entry(find(&mut parent, t[0] as usize)).or_default() += 1;
    }
    if size.len() < 100 {
        return false;
    }
    let cards: usize = size.values().filter(|&&n| n <= 8).sum();
    let off = tris
        .iter()
        .filter(|t| {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
            n.iter().all(|x| (x / l).abs() < 0.95)
        })
        .count();
    let n = tris.len() as f32;
    if (cards as f32) < 0.6 * n || (off as f32) < 0.6 * n {
        return false;
    }
    // one blob
    let mut cells: HashMap<[i32; 3], usize> = HashMap::new();
    for t in tris {
        let [a, b, c] = t.map(|i| pos[i as usize]);
        let lo = [0, 1, 2].map(|k| (a[k].min(b[k]).min(c[k]) / 0.5).floor() as i32);
        let hi = [0, 1, 2].map(|k| (a[k].max(b[k]).max(c[k]) / 0.5).floor() as i32);
        if (0..3).any(|k| hi[k] - lo[k] > 8) {
            continue;
        }
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let k = cells.len();
                    cells.entry([x, y, z]).or_insert(k);
                }
            }
        }
    }
    let mut cp: Vec<usize> = (0..cells.len()).collect();
    for (c, &i) in &cells {
        for d in [[1, 0, 0], [0, 1, 0], [0, 0, 1], [1, 1, 0], [1, -1, 0], [1, 0, 1], [1, 0, -1], [0, 1, 1], [0, 1, -1]] {
            if let Some(&j) = cells.get(&[c[0] + d[0], c[1] + d[1], c[2] + d[2]]) {
                let (a, b) = (find(&mut cp, i), find(&mut cp, j));
                cp[a] = b;
            }
        }
    }
    let mut groups: HashMap<usize, usize> = HashMap::new();
    for i in 0..cp.len() {
        *groups.entry(find(&mut cp, i)).or_default() += 1;
    }
    let biggest = groups.values().copied().max().unwrap_or(0);
    // and the blob has a body: at least a metre and a half every way, and a tenth of its box filled (rows of floating cards and
    // a flat mat of grass are not trees)
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for c in cells.keys() {
        for k in 0..3 {
            lo[k] = lo[k].min(c[k]);
            hi[k] = hi[k].max(c[k]);
        }
    }
    let sides = [0, 1, 2].map(|k| (hi[k] - lo[k] + 1) as f32);
    biggest as f32 >= 0.7 * cells.len() as f32 && sides.iter().all(|&n| n >= 3.0) && cells.len() as f32 >= 0.1 * sides.iter().product::<f32>()
}

type Chunk = (Vec<[f32; 3]>, Vec<Wear>, Vec<[u32; 3]>);

/// A corner of a triangle in the level's own frame (Y up), and its place on its picture in metres.
#[derive(Clone, Copy)]
struct Corner {
    at: [f32; 3],
    uv: [f32; 2],
    fade: f32,
}

/// What one mesh lays over the surfaces behind it.
struct Laid {
    square: (i64, i64),
    /// Its node's name.
    part: String,
    /// Overlays without holes: the surface itself where nothing is behind them, or else signs and dirt on it. (Not
    /// loose: two pictures mixed, drawn as a surface unless one is behind it already.)
    loose: bool,
    tris: Vec<([Corner; 3], Skin)>,
}

fn push(c: &mut Chunk, t: &[Corner; 3], skin: &Skin) {
    let b = c.0.len() as u32;
    for v in t {
        c.0.push(v.at);
        c.1.push(Wear::at(skin, v.uv.map(skins::half), v.fade as u8));
    }
    c.2.push([b, b + 1, b + 2]);
}

fn cross(t: &[Corner; 3]) -> [f32; 3] {
    let (u, v) = ([0, 1, 2].map(|k| t[1].at[k] - t[0].at[k]), [0, 1, 2].map(|k| t[2].at[k] - t[0].at[k]));
    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
}

fn area(t: &[Corner; 3]) -> f32 {
    cross(t).iter().map(|x| x * x).sum::<f32>().sqrt() / 2.0
}

fn normal(t: &[Corner; 3]) -> [f32; 3] {
    let n = cross(t);
    let l = n.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    n.map(|x| x / l)
}

/// Points over a triangle, a little in from its edges.
fn samples(t: &[Corner; 3]) -> [[f32; 3]; 7] {
    const W: [[f32; 3]; 7] = [[0.9, 0.05, 0.05], [0.05, 0.9, 0.05], [0.05, 0.05, 0.9], [0.48, 0.48, 0.04], [0.48, 0.04, 0.48], [0.04, 0.48, 0.48], [0.34, 0.33, 0.33]];
    W.map(|w| [0, 1, 2].map(|k| (0..3).map(|i| w[i] * t[i].at[k]).sum()))
}

/// The parts of a triangle to keep: cut in four until it is all in, all out, or its longest edge is under `least`
/// metres (then it stays).
fn split_until(t: [Corner; 3], least: f32, keep: &dyn Fn(&[Corner; 3]) -> bool, drop: &dyn Fn(&[Corner; 3]) -> bool) -> Vec<[Corner; 3]> {
    let long = (0..3).map(|k| (0..3).map(|c| (t[k].at[c] - t[(k + 1) % 3].at[c]).powi(2)).sum::<f32>().sqrt()).fold(0.0, f32::max);
    // (a large triangle's points are far apart: look closer before deciding)
    if long < 0.6 || long.is_nan() {
        if keep(&t) {
            return vec![t];
        }
        if drop(&t) {
            return vec![];
        }
        if long < least {
            return vec![t];
        }
    }
    let mid = |a: Corner, b: Corner| Corner { at: [0, 1, 2].map(|k| (a.at[k] + b.at[k]) / 2.0), uv: [0, 1].map(|k| (a.uv[k] + b.uv[k]) / 2.0), fade: (a.fade + b.fade) / 2.0 };
    let (p, q, r) = (mid(t[0], t[1]), mid(t[1], t[2]), mid(t[2], t[0]));
    let four: Vec<_> = [[t[0], p, r], [p, t[1], q], [r, q, t[2]], [p, q, r]].into_iter().map(|c| split_until(c, least, keep, drop)).collect();
    // nothing cut away: the triangle as it was
    if four.iter().all(|f| f.len() == 1) {
        return vec![t];
    }
    four.into_iter().flatten().collect()
}

/// The surfaces near what is laid over them, by half-metre cells.
struct Behind {
    tris: Vec<[[f32; 3]; 3]>,
    cells: HashMap<[i32; 3], Vec<u32>>,
}

impl Behind {
    const CELL: f32 = 0.5;
    const NEAR: f32 = 0.07;

    fn new<'a, 'b>(laid: impl Iterator<Item = &'b Laid>, chunks: impl Iterator<Item = &'a Chunk>, walls: &[([f64; 3], [f64; 3])]) -> Behind {
        let cell = |v: f32| (v / Self::CELL).floor() as i32;
        let mut b = Behind { tris: vec![], cells: HashMap::new() };
        for t in laid.flat_map(|l| l.tris.iter().map(|t| &t.0)) {
            for p in samples(t) {
                b.cells.entry(p.map(cell)).or_default();
            }
        }
        for c in chunks {
            for t in &c.2 {
                b.add(t.map(|i| c.0[i as usize]));
            }
        }
        // soft walls' plaster, which the viewer draws round each panel
        for (lo, hi) in walls {
            let k = if hi[0] - lo[0] < hi[1] - lo[1] { 0 } else { 1 };
            for side in [lo[k] - 0.01, hi[k] + 0.01] {
                let p = |a: f64, z: f64| { let (x, y) = if k == 0 { (side, a) } else { (a, side) }; [x as f32, z as f32, -y as f32] };
                let (a0, a1, z0, z1) = (lo[1 - k], hi[1 - k], lo[2], hi[2]);
                b.add([p(a0, z0), p(a1, z0), p(a1, z1)]);
                b.add([p(a0, z0), p(a1, z1), p(a0, z1)]);
            }
        }
        b
    }

    fn add(&mut self, t: [[f32; 3]; 3]) {
        let lo = [0, 1, 2].map(|k| ((t.iter().map(|c| c[k]).fold(f32::INFINITY, f32::min) - Self::NEAR) / Self::CELL).floor() as i32);
        let hi = [0, 1, 2].map(|k| ((t.iter().map(|c| c[k]).fold(f32::NEG_INFINITY, f32::max) + Self::NEAR) / Self::CELL).floor() as i32);
        let n = self.tris.len() as u32;
        let count: usize = (0..3).map(|k| (hi[k] - lo[k] + 1).max(0) as usize).product();
        let mut any = false;
        if count > self.cells.len() {
            for (c, l) in self.cells.iter_mut() {
                if (0..3).all(|k| c[k] >= lo[k] && c[k] <= hi[k]) {
                    l.push(n);
                    any = true;
                }
            }
        } else {
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        if let Some(l) = self.cells.get_mut(&[x, y, z]) {
                            l.push(n);
                            any = true;
                        }
                    }
                }
            }
        }
        if any {
            self.tris.push(t);
        }
    }

    /// Whether a surface facing along `n` lies within `NEAR` of `p`, straight behind or before it.
    fn any(&self, p: [f32; 3], n: [f32; 3]) -> bool {
        let Some(l) = self.cells.get(&p.map(|v| (v / Self::CELL).floor() as i32)) else { return false };
        l.iter().any(|&i| {
            let t = &self.tris[i as usize];
            let c = t.map(|at| Corner { at, uv: [0.0; 2], fade: 0.0 });
            let m = normal(&c);
            let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>();
            let along = dot(m, n);
            if along.abs() < 0.7 {
                return false;
            }
            let d = dot([0, 1, 2].map(|k| t[0][k] - p[k]), m) / along;
            if d.abs() > Self::NEAR {
                return false;
            }
            let q = [0, 1, 2].map(|k| p[k] + n[k] * d);
            // inside, or within 2 mm of an edge
            (0..3).all(|e| {
                let (a, b) = (t[e], t[(e + 1) % 3]);
                let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| q[k] - a[k]));
                let x = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                dot(x, m) >= -0.002 * dot(u, u).sqrt()
            })
        })
    }
}

struct Variant {
    ground: Option<usize>,
    structure: Option<usize>,
    counts: (usize, usize),
}

/// `light`: the viewer's level (merged into chunks, less detail away from the building). Without it every placement
/// is its own node at full detail, with its ids in `extras`.
pub fn build(lib: &Library, key: &str, out: &Path, light: bool) -> Result<serde_json::Value> {
    let simplify_props = light;
    let t0 = std::time::Instant::now();
    let name = map_name(key);
    let world = lib.maps.get(key).and_then(|m| m.world);
    // what each mode adds stands in every level at once: the containers of Secure Area are left out, and where the bombs
    // stand is written down (`bombs`: position and heading), as only one site's two are there in a round
    let mut bombs: Vec<[f64; 4]> = Vec::new();
    let placed: Vec<Placed> = level::placements(lib, key)
        .into_iter()
        .filter(|p| {
            if p.via == BOMB {
                let (m, r) = (&p.matrix, |v: f64| (v * 1000.0).round() / 1000.0);
                let at = [r(m[3][0]), r(m[3][1]), r(m[3][2]), r(m[0][1].atan2(m[0][0]))];
                if !bombs.contains(&at) {
                    bombs.push(at);
                }
            }
            p.via != BOMB && p.via != CONTAINER
        })
        .collect();
    let mut ids: Vec<u64> = placed.iter().map(|p| p.mesh).collect();
    ids.sort();
    ids.dedup();
    let bodies = lib.read_meshes(&ids);
    let mut meshes: HashMap<u64, (Vec<[f32; 3]>, Vec<[u32; 3]>, [f32; 3], [f32; 3])> = HashMap::new();
    let mut subs: HashMap<u64, Vec<(u32, u8)>> = HashMap::new();
    let mut uvs: HashMap<u64, Vec<[u16; 2]>> = HashMap::new();
    let mut fades: HashMap<u64, Vec<u8>> = HashMap::new();
    for (id, b) in &bodies {
        if let Some(s) = level::submeshes(b) {
            subs.insert(*id, s);
        }
        uvs.insert(*id, level::decode_uvs(b));
        fades.insert(*id, level::decode_fades(b));
        if let Ok((pos, tris)) = level::decode_mesh(b) {
            if tris.is_empty() {
                continue;
            }
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for p in &pos {
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
            meshes.insert(*id, (pos, tris, lo, hi));
        }
    }
    drop(bodies);

    // the map's middle: the median of where its pieces are placed
    let mut xs: Vec<f64> = placed.iter().map(|p| p.matrix[3][0]).collect();
    let mut ys: Vec<f64> = placed.iter().map(|p| p.matrix[3][1]).collect();
    xs.sort_by(f64::total_cmp);
    ys.sort_by(f64::total_cmp);
    let centre = [xs.get(xs.len() / 2).copied().unwrap_or(0.0), ys.get(ys.len() / 2).copied().unwrap_or(0.0)];

    let mats = lib.ids_of(&[index::MATERIAL]);
    let textures = lib.ids_of(&[index::TEXTURE]);
    let mut plain = HashMap::new();
    let mut counts: HashMap<&str, usize> = HashMap::new();

    // pass 1: what each placement is, and every breakable's bounds
    struct Item<'a> {
        p: &'a Placed,
        plate: bool,
        up: [f32; 3],
        light: bool,
        lo: [f64; 3],
        hi: [f64; 3],
    }
    let mut items = Vec::new();
    let mut breakables: HashMap<u64, ([f64; 3], [f64; 3], usize, u64)> = HashMap::new();
    for p in &placed {
        let Some((_, tris, lo, hi)) = meshes.get(&p.mesh) else {
            *counts.entry("skipped_broken").or_default() += 1;
            continue;
        };
        let mut wlo = [f64::INFINITY; 3];
        let mut whi = [f64::NEG_INFINITY; 3];
        for &x in &[lo[0], hi[0]] {
            for &y in &[lo[1], hi[1]] {
                for &z in &[lo[2], hi[2]] {
                    let v = [x as f64, y as f64, z as f64, 1.0];
                    for c in 0..3 {
                        let w: f64 = (0..4).map(|k| v[k] * p.matrix[k][c]).sum();
                        wlo[c] = wlo[c].min(w);
                        whi[c] = whi[c].max(w);
                    }
                }
            }
        }
        let far = (0..2).any(|k| (wlo[k] - centre[k]).abs() > REACH || (whi[k] - centre[k]).abs() > REACH)
            || (0..3).any(|k| whi[k] - wlo[k] > 2.0 * REACH);
        if far {
            *counts.entry("skipped_far").or_default() += 1;
            continue;
        }
        let plate = !p.group && (whi[0] - wlo[0]).max(whi[1] - wlo[1]) >= VOLUME && level::untextured(lib, p.via, &mats, &textures, &mut plain);
        // other untextured parts are not drawn by the game either: boxes in every window and doorway (blockers, and
        // sound or light volumes) that would cover them
        if !p.group && !plate && level::untextured(lib, p.via, &mats, &textures, &mut plain) {
            *counts.entry("skipped_untextured").or_default() += 1;
            continue;
        }
        let up = {
            let u = [p.matrix[0][2], p.matrix[1][2], p.matrix[2][2]];
            let n = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt().max(1e-12);
            [(u[0] / n) as f32, (u[1] / n) as f32, (u[2] / n) as f32]
        };
        let diag = ((0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f32>()).sqrt();
        let light = simplify_props && !p.group && tris.len() > PROP_TRIANGLES && diag < PROP_SIZE;
        if p.group {
            let b = breakables.entry(p.entity).or_insert((wlo, whi, 0, p.via));
            for k in 0..3 {
                b.0[k] = b.0[k].min(wlo[k]);
                b.1[k] = b.1[k].max(whi[k]);
            }
            b.2 += 1;
        }
        items.push(Item { p, plate, up, light, lo: wlo, hi: whi });
    }

    // hulls the game never draws: Fortress places one 140 m rock-like hull 59 times at random angles around the
    // fort, and its faces would stand as giant planes through the rooms. A hull is made of big faces (median edge
    // `HULL_EDGE`), reaches well over the building's top, and stands steep faces in its rooms; terrain, cliffs,
    // roofs and floors are not all of these
    let (mut blo, mut bhi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for b in breakables.values() {
        for k in 0..3 {
            blo[k] = blo[k].min(b.0[k]);
            bhi[k] = bhi[k].max(b.1[k]);
        }
    }
    let mut through: HashMap<u64, usize> = HashMap::new();
    for it in &items {
        if it.p.group || it.plate || it.hi[2] < bhi[2] + HULL_OVER {
            continue;
        }
        let (pos, tris, _, _) = &meshes[&it.p.mesh];
        let m = &it.p.matrix;
        let w = |v: [f32; 3]| [0, 1, 2].map(|c| (0..3).map(|k| v[k] as f64 * m[k][c]).sum::<f64>() + m[3][c]);
        let mut edges: Vec<f64> = Vec::with_capacity(tris.len());
        let mut steep = 0usize;
        for t in tris {
            let [a, b, c] = t.map(|i| w(pos[i as usize]));
            let d = |p: [f64; 3], q: [f64; 3]| ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
            edges.push(d(a, b).max(d(b, c)).max(d(c, a)));
            let g = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
            let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| c[k] - a[k]));
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            let up = n[2].abs() / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
            if up < 0.9 && g[0] > blo[0] && g[0] < bhi[0] && g[1] > blo[1] && g[1] < bhi[1] && g[2] > blo[2] + 1.0 && g[2] < bhi[2] {
                steep += 1;
            }
        }
        edges.sort_by(f64::total_cmp);
        if steep > 0 && edges[edges.len() / 2] >= HULL_EDGE {
            *through.entry(it.p.mesh).or_default() += steep;
        }
    }
    through.retain(|_, n| *n >= HULL_FACES);
    if std::env::var("R6MAPS_STATS").is_ok() {
        for (m, n) in &through {
            eprintln!("HULL {name} {m:x}: {n} steep faces in the building");
        }
    }
    let before = items.len();
    items.retain(|it| it.p.group || !through.contains_key(&it.p.mesh));
    *counts.entry("skipped_hulls").or_default() += before - items.len();

    // trees: their leaves are a cloud of small cards turned every way (built things line up with the axes), filling
    // one blob (scattered debris and decals do not). Tall ones are named `foliage`, so a floor plan can leave out their
    // canopies; bushes under `TREE_HEIGHT` stay what they were
    let mut leafy: HashMap<u64, bool> = HashMap::new();
    let mut trees = vec![false; items.len()];
    for (i, it) in items.iter().enumerate() {
        if it.p.group || it.plate || it.hi[2] - it.lo[2] < TREE_HEIGHT || (0..2).any(|k| it.hi[k] - it.lo[k] > TREE_WIDTH) {
            continue;
        }
        let (pos, tris, _, _) = &meshes[&it.p.mesh];
        trees[i] = *leafy.entry(it.p.mesh).or_insert_with(|| foliage(pos, tris));
    }
    if std::env::var("R6MAPS_STATS").is_ok() {
        for (m, yes) in &leafy {
            if *yes {
                eprintln!("TREE {name} {m:x}: {} placements", items.iter().zip(&trees).filter(|(it, t)| **t && it.p.mesh == *m).count());
            }
        }
    }
    *counts.entry("trees").or_default() += trees.iter().filter(|t| **t).count();

    // each breakable's shape. A thin flat pane is glass (a skylight) when nothing is right under it, and otherwise a
    // rug or mat lying on the floor
    let mut pieces: HashMap<u64, Vec<([f64; 3], [f64; 3])>> = HashMap::new();
    for it in items.iter().filter(|it| it.p.group) {
        pieces.entry(it.p.entity).or_default().push((it.lo, it.hi));
    }
    let statics: Vec<([f64; 3], [f64; 3])> = items.iter().filter(|it| !it.p.group).map(|it| (it.lo, it.hi)).collect();
    // the highest surface at (x, y) no higher than z, among the level's fixed parts and its breakable floors
    let surface = |x: f64, y: f64, z: f64| -> Option<f64> {
        let mut best: Option<f64> = None;
        for it in &items {
            if it.lo[0] > x || it.hi[0] < x || it.lo[1] > y || it.hi[1] < y || it.lo[2] > z {
                continue;
            }
            if it.p.group && breakables.get(&it.p.entity).map(|b| shape_of(b.0, b.1)) != Some("floor") {
                continue;
            }
            let Some((pos, tris, _, _)) = meshes.get(&it.p.mesh) else { continue };
            let m = &it.p.matrix;
            let at = |v: [f32; 3]| [0, 1, 2].map(|c| (0..3).map(|k| v[k] as f64 * m[k][c]).sum::<f64>() + m[3][c]);
            for tr in tris {
                let [a, b, c] = tr.map(|i| at(pos[i as usize]));
                let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
                if d.abs() < 1e-9 {
                    continue;
                }
                let l1 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / d;
                let l2 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / d;
                if l1 < 0.0 || l2 < 0.0 || l1 + l2 > 1.0 {
                    continue;
                }
                let h = l1 * a[2] + l2 * b[2] + (1.0 - l1 - l2) * c[2];
                if h <= z && best.map_or(true, |v| h > v) {
                    best = Some(h);
                }
            }
        }
        best
    };
    // a breakable floor lies flush with the floor around it: just outside at least two of its edges, the
    // floor is within 15 cm of its top. Breakable table tops, counters and ledges (Kafe: 1.6 m tops 0.8 m over the
    // floor) are not
    let flush = |lo: [f64; 3], hi: [f64; 3]| -> bool {
        let (cx, cy, top) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, hi[2]);
        [[lo[0] - 0.3, cy], [hi[0] + 0.3, cy], [cx, lo[1] - 0.3], [cx, hi[1] + 0.3]]
            .iter()
            .filter(|q| surface(q[0], q[1], top + 0.5).is_some_and(|h| (h - top).abs() <= 0.15))
            .count()
            >= 2
    };
    let shapes: HashMap<u64, &'static str> = breakables
        .iter()
        .map(|(e, (lo, hi, _, via))| {
            let mut shape = shape_of(*lo, *hi);
            if shape == "window" && hi[2] - lo[2] <= 0.1 {
                let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
                let resting = items.iter().any(|it| {
                    !it.p.group && it.hi[2] <= lo[2] + 0.05 && it.hi[2] >= lo[2] - 0.15
                        && (0..2).all(|k| it.lo[k] <= c[k] && it.hi[k] >= c[k])
                });
                if resting {
                    shape = "object";
                }
            }
            // a hatch: the game has one (`HATCH`), 2.17 m square and 0.44 m deep (132 of them on 26 maps; Border's and others stand
            // at an angle, so their bounds are wider). Other small flat breakables are not floors: rugs and mats lie
            // on one, and Coastline's display case (1.22 x 1.08 m) stands on one
            let d = [0, 1, 2].map(|k| hi[k] - lo[k]);
            let hatch = *via == HATCH || shape == "floor" && (0.4..0.5).contains(&d[2]) && d[0].min(d[1]) >= 2.1 && d[0].max(d[1]) <= 3.1 && (d[0] - d[1]).abs() < 0.3;
            if hatch {
                shape = "hatch";
            } else if shape == "floor" && d[0].max(d[1]) <= 2.4 {
                shape = "object";
            }
            if shape == "floor" && !flush(*lo, *hi) {
                shape = "object";
            }
            // a painting, poster, mirror or screen: an upright pane hung on a wall's face, not set in an opening.
            // Something solid ends within 12 cm behind it and covers it, and nothing it lies in runs through it.
            if shape == "window" && hi[2] - lo[2] > 0.1 && hung_on(*lo, *hi, &statics) {
                shape = "decor";
            }
            // a stair banister: a wall-sized panel whose balusters climb along it, so its pieces' feet rise
            // steadily from one end to the other (a wall with a window rises and falls again)
            if shape == "wall" && sloped(*lo, *hi, pieces.get(e).map(|v| v.as_slice()).unwrap_or(&[])) {
                shape = "railing";
            }
            // a level banister (along a landing or a gallery): a thin breakable object, waist high and over 1.2 m
            // long, made of many balusters
            let thin = (hi[0] - lo[0]).min(hi[1] - lo[1]);
            if shape == "object" && thin <= 0.3 && (hi[0] - lo[0]).max(hi[1] - lo[1]) >= 1.2 && (0.7..=1.4).contains(&(hi[2] - lo[2]))
                && pieces.get(e).map(|v| v.len()).unwrap_or(0) >= 6 {
                shape = "railing";
            }
            // stairs: a breakable object over 1.5 m long and high whose pieces climb along it
            if shape == "object" && (hi[0] - lo[0]).max(hi[1] - lo[1]) >= 1.5 && hi[2] - lo[2] >= 1.5
                && sloped(*lo, *hi, pieces.get(e).map(|v| v.as_slice()).unwrap_or(&[])) {
                shape = "stairs";
            }
            (*e, shape)
        })
        .collect();
    // posters, signs and boards stuck flat on a soft wall: thin upright fixed parts inside a wall panel's bounds
    // (with 15 cm either side). They are not breakable, so they would hide the wall's holes
    let walls: Vec<([f64; 3], [f64; 3])> = breakables.iter().filter(|(e, _)| shapes[*e] == "wall").map(|(_, b)| (b.0, b.1)).collect();
    let stuck: Vec<bool> = items
        .iter()
        .map(|it| {
            let e = [0, 1, 2].map(|k| it.hi[k] - it.lo[k]);
            // (at least 30 cm wide: the trim strips at a wall's ends stay)
            if it.p.group || it.plate || e[0].min(e[1]) > 0.08 || e[0].max(e[1]) < 0.3 || e[2] < 0.2 {
                return false;
            }
            walls.iter().any(|(lo, hi)| {
                let thin = if hi[0] - lo[0] < hi[1] - lo[1] { 0 } else { 1 };
                (0..3).all(|k| {
                    let pad = if k == thin { 0.15 } else { 0.05 };
                    it.lo[k] >= lo[k] - pad && it.hi[k] <= hi[k] + pad
                })
            })
        })
        .collect();
    if std::env::var("R6MAPS_STATS").is_ok() {
        eprintln!("STUCK {} on {} walls", stuck.iter().filter(|s| **s).count(), walls.len());
        if std::env::var("R6MAPS_STUCK").is_ok() {
            for (it, _) in items.iter().zip(&stuck).filter(|(_, s)| **s) {
                eprintln!("STUCKAT {:x} {:?}", it.p.mesh, [0, 1, 2].map(|k| ((it.hi[k] - it.lo[k]) * 100.0).round() / 100.0));
            }
        }
    }

    // what everything wears: the pictures of the materials placed in this map, and of its plaster and boards
    let faces = plaster::faces(lib, key);
    let sheets = plaster::sheets(lib, key);
    // each entity's paint, the materials it wears in place of its model's, and the ones its parts wear
    type Dress = (HashMap<u64, Rgb>, HashMap<u64, u64>, std::collections::HashSet<u64>);
    let dress: HashMap<u64, Dress> = lib.maps.get(key).map(|m| m.entities.iter().map(|(id, b)| (*id, (skins::paints(b), skins::swaps(b), skins::parts(b)))).filter(|(_, d)| !d.0.is_empty() || !d.1.is_empty() || !d.2.is_empty()).collect()).unwrap_or_default();
    // the material a part shows, and its paint; None: a part the game does not draw
    let dressed = |entity: u64, m: u64| -> Option<(u64, Option<Rgb>)> {
        let Some((paints, swaps, parts)) = dress.get(&entity) else { return Some((m, None)) };
        let to = swaps.get(&m).copied().unwrap_or(m);
        (parts.is_empty() || parts.contains(&to)).then(|| (to, paints.get(&to).or(paints.get(&m)).copied()))
    };
    let worn_by: HashMap<(u64, u64), Vec<u64>> = items.iter().map(|it| (it.p.via, it.p.mesh)).collect::<std::collections::HashSet<_>>().into_iter().map(|k| (k, level::materials(lib, k.0, k.1, &mats))).collect();
    let skins = Skins::new(lib, if light { worn_by.values().flatten().copied().chain(dress.values().flat_map(|d| d.1.values().copied())).flat_map(|m| [Some((m, false)), skins::loose(lib, m).then_some((m, true))]).flatten().chain(faces.iter().filter_map(|f| Some((f.material?.0, true)))).chain(sheets.iter().map(|s| (s.material, true))).collect::<Vec<_>>() } else { vec![] }.into_iter());
    let face_skin = |f: &plaster::Face| f.material.and_then(|(m, p)| skins.whole(m, p));
    // the floor over (x, y) whose boards lie at most `reach` from height z: the smallest outline there (a room's inside
    // a hall's bounds), or with `near` the closest one
    let level_faces = |z: f64, reach: f64| faces.iter().filter(move |f| f.hi[2] - f.lo[2] < 0.05 && (f.lo[2] - z).abs() < reach);
    let floor_at = |x: f64, y: f64, z: f64, reach: f64, near: bool| {
        level_faces(z, reach)
            .filter_map(|f| {
                let off = (f.lo[0] - x).max(x - f.hi[0]).max(0.0).hypot((f.lo[1] - y).max(y - f.hi[1]).max(0.0));
                // (a ceiling's outline can lie as close as the floor's over it: the nearer height first)
                (off == 0.0 || near && off < 3.0).then(|| (((f.lo[2] - z).abs() * 10.0).round(), off, (f.hi[0] - f.lo[0]) * (f.hi[1] - f.lo[1]), f))
            })
            .filter_map(|(dz, off, area, f)| Some((dz, off, area, face_skin(f)?)))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.total_cmp(&b.2)))
            .map(|f| f.3)
    };

    // pass 2: the level
    let mut w = Writer::default();
    let mut dropped = 0usize;
    let mut variants_len = 0usize;
    let (mut ground_tris, mut structure_tris) = (0usize, 0usize);
    if light {
        // the building: where the breakable walls and hatches are (their middle 90 %), and a margin around it
        let mut cx: Vec<f64> = breakables.values().map(|b| (b.0[0] + b.1[0]) / 2.0).collect();
        let mut cy: Vec<f64> = breakables.values().map(|b| (b.0[1] + b.1[1]) / 2.0).collect();
        cx.sort_by(f64::total_cmp);
        cy.sort_by(f64::total_cmp);
        let q = |v: &Vec<f64>, f: f64, c: f64| if v.is_empty() { c } else { v[((v.len() - 1) as f64 * f) as usize] };
        let core = [
            [q(&cx, 0.05, centre[0] - 40.0) - CORE_MARGIN, q(&cy, 0.05, centre[1] - 40.0) - CORE_MARGIN],
            [q(&cx, 0.95, centre[0] + 40.0) + CORE_MARGIN, q(&cy, 0.95, centre[1] + 40.0) + CORE_MARGIN],
        ];
        // a triangle: its corners, the part of the mesh it is in, and the mesh's vertices its corners came from
        type Part = (Vec<[f32; 3]>, Vec<[u32; 7]>);
        let mut kinds: HashMap<u64, skins::Kind> = HashMap::new();
        let mut looses: HashMap<u64, bool> = HashMap::new();
        let mut cored: std::collections::HashSet<u64> = Default::default();
        let mut unseen: HashMap<u64, (usize, f64)> = HashMap::new();
        let mut hidden = 0usize;
        let mut decals = 0usize;
        let mut laid: Vec<Laid> = Vec::new();
        let mut cache: HashMap<(u64, [i32; 3], bool, usize), [Part; 2]> = HashMap::new();
        let mut chunks: HashMap<(String, i64, i64), Chunk> = HashMap::new();
        for (i, it) in items.iter().enumerate() {
            let p = it.p;
            let dx = (core[0][0] - it.hi[0]).max(it.lo[0] - core[1][0]).max(0.0);
            let dy = (core[0][1] - it.hi[1]).max(it.lo[1] - core[1][1]).max(0.0);
            let d = (dx * dx + dy * dy).sqrt();
            let tier = if d <= 0.0 { 0 } else { TIERS.iter().position(|t| d <= t.0).unwrap_or(3) };
            let (_, cell, min_size) = TIERS[tier];
            let size = (0..3).map(|k| (it.hi[k] - it.lo[k]).powi(2)).sum::<f64>().sqrt();
            // (a gas pipe is stored as the 19 pieces it breaks into, of 5 to 70 cm: all are drawn)
            let bursts = matches!(p.via, EXTINGUISHER | GAS_PIPE);
            let min_size = if bursts && tier == 0 { 0.0 } else { min_size };
            // the untextured plates under floors: the game's own floors are drawn instead
            if size < min_size || it.plate {
                dropped += 1;
                continue;
            }
            let (pos, tris, lo, _) = &meshes[&p.mesh];
            let scale = (0..3).map(|r| (0..3).map(|c| p.matrix[r][c].powi(2)).sum::<f64>().sqrt()).fold(0.0, f64::max).max(1e-6) as f32;
            let vkey = (p.mesh, it.up.map(|v| (v * 1000.0).round() as i32), it.light, tier);
            let parts = cache.entry(vkey).or_insert_with(|| {
                // each triangle with the part of the mesh it is in: the parts' vertices come one after another
                let ends: Vec<u32> = subs.get(&p.mesh).map(|s| s.iter().scan(0, |n, x| { *n += x.0; Some(*n) }).collect()).unwrap_or_default();
                let tris: &Vec<[u32; 7]> = &tris.iter().map(|t| [t[0], t[1], t[2], ends.partition_point(|e| *e <= t[0]) as u32, t[0], t[1], t[2]]).collect();
                let (pos, tris) = if it.plate {
                    (pos.clone(), tris.clone())
                } else if tier > 0 && !trees[i] && !p.group && size >= GROUND_SIZE {
                    let area = ((it.hi[0] - it.lo[0]) * (it.hi[1] - it.lo[1])) as f32;
                    finest(pos, tris, *lo, cell / scale, FINE / scale, (area * GROUND_DENSITY) as usize).unwrap_or_default()
                } else if tier > 0 && !trees[i] && !p.group && it.hi[2] - it.lo[2] < KERB_HEIGHT {
                    cluster(pos, tris, *lo, cell.min(KERB) / scale).unwrap_or_default()
                } else {
                    cluster(pos, tris, *lo, cell / scale).unwrap_or_default()
                };
                let (pos, tris) = if it.light && tris.len() > PROP_BUDGET { simplify(&pos, &tris) } else { (pos, tris) };
                split(&pos, &tris, it.up)
            });
            let bursts = bursts && (p.via != GAS_PIPE || meshes[&p.mesh].3[2] > PIPE_STUB);
            let kind = if bursts {
                format!("breakable:object:{} ", p.entity)
            } else if p.group {
                format!("breakable:{} ", shapes[&p.entity])
            } else if stuck[i] {
                "decor ".to_string()
            } else if trees[i] {
                "foliage ".to_string()
            } else if it.plate {
                "plate ".to_string()
            } else {
                String::new()
            };
            // what each part of the mesh wears, and how it lies; None: not drawn
            let worn: Vec<Option<(Skin, skins::Kind)>> = {
                let ms = &worn_by[&(p.via, p.mesh)];
                let faded = fades[&p.mesh].iter().any(|f| *f < 255);
                let mut of = |part: usize| {
                    let (m, own) = dressed(p.entity, *ms.get(part)?)?;
                    let how = *kinds.entry(m).or_insert_with(|| skins::kind(lib, m));
                    if how == skins::Kind::Hidden || !trees[i] && (how == skins::Kind::Grime || faded && how == skins::Kind::Blend && tier > 0 && size < 4.0) {
                        decals += 1;
                        return None;
                    }
                    let glass = how == skins::Kind::Glass || kind.starts_with("breakable:window");
                    let s = skins.of(m, own); // (one colour for a picture too small to need drawing)
                    // what has no picture the game does not draw either: blockers, sound and light volumes
                    let Some(s) = s.or(glass.then_some(Skin { material: 0, layer: skins::NONE, paint: skins::NEUTRAL, rgb: PLAIN, repeats: [1.0; 2], cutout: false })) else {
                        hidden += 1;
                        let u = unseen.entry(m).or_default();
                        *u = (u.0 + 1, u.1.max(size));
                        return None;
                    };
                    // overlays too far away for their picture, whose average would be a solid patch
                    if !trees[i] && s.cutout && lib.colors[&m].alpha < DECAL_ALPHA && tier > 0 {
                        decals += 1;
                        return None;
                    }
                    // decals are left out (stains, tape, cracks, graffiti): a round reads better without them. One whose
                    // picture has no holes by the game's own flag may be the surface itself: its place tells, below
                    if how == skins::Kind::Decal && !trees[i] && lib.colors[&m].alpha <= 250 {
                        let loose = *looses.entry(m).or_insert_with(|| skins::loose(lib, m));
                        if !loose || p.group && tier > 0 {
                            decals += 1;
                            return None;
                        }
                        if tier > 0 || p.group {
                            return Some((sheet_colour(s, lib), skins::Kind::Surface));
                        }
                    }
                    // (a picture without holes covers its surface: trim, not a decal)
                    Some((s, if how == skins::Kind::Decal && lib.colors[&m].alpha > 250 { skins::Kind::Cutout } else if how == skins::Kind::Blend && (!faded || tier > 0 || trees[i]) { skins::Kind::Surface } else { how }))
                };
                match subs.get(&p.mesh) {
                    Some(s) => s.iter().map(|x| of(x.1 as usize)).collect(),
                    None => vec![of(0)],
                }
            };
            let (uv, fade) = (&uvs[&p.mesh], &fades[&p.mesh]);
            let m = mul(&C, &transpose(&p.matrix));
            if let (true, Some((skin, _))) = (bursts && p.via == GAS_PIPE && tier == 0, worn.first().copied().flatten()) {
                if cored.insert(p.entity) {
                    let square = ((((it.lo[0] + it.hi[0]) / 2.0) / CHUNK).floor() as i64, ((-(it.lo[1] + it.hi[1]) / 2.0) / CHUNK).floor() as i64);
                    let c = chunks.entry((format!("{kind}structure"), square.0, square.1)).or_default();
                    let at = |i: u32, z: f32| {
                        let a = i as f32 * std::f32::consts::PI / 6.0;
                        let v = [PIPE_CORE.0 * a.cos(), PIPE_CORE.0 * a.sin(), z];
                        [0, 1, 2].map(|r| (m[r][0] * v[0] as f64 + m[r][1] * v[1] as f64 + m[r][2] * v[2] as f64 + m[r][3]) as f32)
                    };
                    for i in 0..12 {
                        let b = c.0.len() as u32;
                        c.0.extend([at(i, PIPE_STUB), at(i + 1, PIPE_STUB), at(i + 1, PIPE_CORE.1), at(i, PIPE_CORE.1)]);
                        c.1.extend([Wear::at(&skin, [0; 2], 255); 4]);
                        c.2.extend([[b, b + 1, b + 2], [b, b + 2, b + 3]]);
                    }
                }
            }
            for (k, (vp, vt)) in parts.iter().enumerate() {
                if vt.is_empty() {
                    continue;
                }
                let world: Vec<[f32; 3]> = vp
                    .iter()
                    .map(|v| [0, 1, 2].map(|r| (m[r][0] * v[0] as f64 + m[r][1] * v[1] as f64 + m[r][2] * v[2] as f64 + m[r][3]) as f32))
                    .collect();
                let (sx, sz) = ((it.lo[0] + it.hi[0]) / 2.0, -(it.lo[1] + it.hi[1]) / 2.0);
                let face = if k == 0 { "ground" } else { "structure" };
                let square = ((sx / CHUNK).floor() as i64, (sz / CHUNK).floor() as i64);
                // glass goes with the windows, apart from the rest of its mesh
                let mut clear = (!kind.starts_with("breakable:window") && worn.iter().flatten().any(|w| w.1 == skins::Kind::Glass))
                    .then(|| chunks.remove(&(format!("breakable:window {face}"), square.0, square.1)).unwrap_or_default());
                let c = chunks.entry((format!("{kind}{face}"), square.0, square.1)).or_default();
                // a corner shared by two colours is written once for each
                let mut at: HashMap<(u32, Wear, bool), u32> = HashMap::with_capacity(world.len());
                let mut mixed: Vec<([Corner; 3], Skin)> = Vec::new();
                let mut level: Vec<([Corner; 3], Skin)> = Vec::new();
                for t in vt {
                    let Some((skin, how)) = worn.get(t[3] as usize).or(worn.first()).copied().flatten() else { continue };
                    // an overlay lying level, without holes: its place tells whether it is the ground
                    let mut flat = || tier == 0 && !trees[i] && !p.group && matches!(how, skins::Kind::Cutout | skins::Kind::Decal) && {
                        let m = worn_by[&(p.via, p.mesh)].get(subs.get(&p.mesh).and_then(|s| s.get(t[3] as usize)).map(|x| x.1 as usize).unwrap_or(0)).and_then(|m| dressed(p.entity, *m));
                        m.is_some_and(|m| *looses.entry(m.0).or_insert_with(|| skins::loose(lib, m.0)))
                    };
                    // (upright ones: crates and partitions dressed in a sheet of details, whose colour is all that shows)
                    let upright = how == skins::Kind::Decal && tier == 0 && !trees[i];
                    let flat = upright || flat() && normal(&[0, 1, 2].map(|j| Corner { at: world[t[j] as usize], uv: [0.0; 2], fade: 0.0 }))[1].abs() > 0.7;
                    if flat || how == skins::Kind::Blend {
                        let corner = |j: usize| {
                            let q = t[4 + j] as usize;
                            Corner { at: world[t[j] as usize], uv: uv.get(q).map(|u| u.map(skins::unhalf)).unwrap_or_default(), fade: fade.get(q).copied().unwrap_or(255) as f32 }
                        };
                        if flat {
                            level.push(([corner(0), corner(1), corner(2)], skin));
                            continue;
                        }
                        mixed.push(([corner(0), corner(1), corner(2)], skin));
                        continue;
                    }
                    let glass = how == skins::Kind::Glass && !kind.starts_with("breakable:window");
                    let c = if let (true, Some(g)) = (glass, clear.as_mut()) { g } else { &mut *c };
                    // overlays lie in the very plane of what is under them: 4 mm out of it
                    let off = if skin.cutout && tier == 0 {
                        let [a, b, d] = [0, 1, 2].map(|j| world[t[j] as usize]);
                        let (u, v) = ([0, 1, 2].map(|k| b[k] - a[k]), [0, 1, 2].map(|k| d[k] - a[k]));
                        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
                        n.map(|x| x / l * 0.004)
                    } else {
                        [0.0; 3]
                    };
                    let tri = [0, 1, 2].map(|j| {
                        // far from the building corners move by a metre and more, and leaves are cut out of their
                        // pictures: one colour there
                        let wear = match uv.get(t[4 + j] as usize) {
                            Some(q) if tier == 0 && !trees[i] => Wear::at(&skin, *q, fade.get(t[4 + j] as usize).copied().unwrap_or(255)),
                            _ => Wear::plain(skin.rgb),
                        };
                        *at.entry((t[j], wear, glass)).or_insert_with(|| {
                            let at = world[t[j] as usize];
                            c.0.push([0, 1, 2].map(|k| at[k] + off[k]));
                            c.1.push(wear);
                            c.0.len() as u32 - 1
                        })
                    });
                    c.2.push(tri);
                }
                if !mixed.is_empty() {
                    laid.push(Laid { square, part: format!("{kind}{face}"), loose: false, tris: mixed });
                }
                if !level.is_empty() {
                    laid.push(Laid { square, part: format!("{kind}{face}"), loose: true, tris: level });
                }
                if let Some(g) = clear {
                    chunks.insert((format!("breakable:window {face}"), square.0, square.1), g);
                }
                if std::env::var("R6MAPS_STATS").is_ok() {
                    eprintln!("STAT {tier} {} {} {:.1} {} {}", vt.len(), p.mesh, size, it.light, kind.trim());
                }
                if k == 0 {
                    ground_tris += vt.len()
                } else {
                    structure_tris += vt.len()
                }
            }
        }
        // the surfaces the game makes. Soft walls' plaster is drawn from its panel (`panels`), but for what reaches past it
        let mut tall: Vec<([f64; 3], [f64; 3])> = Vec::new();
        let covers: HashMap<u64, Vec<([f64; 3], [f64; 3])>> = {
            let mut m: HashMap<u64, Vec<_>> = HashMap::new();
            for (lo, hi) in &walls {
                let own = plaster::of_panel(&faces, *lo, *hi);
                let (z0, z1) = own.iter().fold((lo[2], hi[2]), |z, f| (z.0.min(f.lo[2]), z.1.max(f.hi[2])));
                tall.push(([lo[0], lo[1], z0], [hi[0], hi[1], z1]));
                for f in &own {
                    m.entry(f.entity).or_default().push(([lo[0], lo[1], z0], [hi[0], hi[1], z1]));
                }
            }
            m
        };
        let mut no_skin = 0usize;
        for s in &sheets {
            if shapes.get(&s.entity).is_some_and(|k| *k == "hatch") {
                continue;
            }
            let Some(skin) = skins.whole(s.material, s.paint).filter(|k| k.layer != skins::NONE && skins::kind(lib, s.material) != skins::Kind::Hidden) else { no_skin += 1; continue };
            let under = covers.get(&s.entity);
            let k = if s.hi[0] - s.lo[0] < s.hi[1] - s.lo[1] { 1 } else { 0 }; // along the wall
            let inside = |p: [f32; 3]| under.is_some_and(|v| v.iter().any(|(lo, hi)| {
                let (a, z) = (if k == 0 { p[0] } else { -p[2] } as f64, p[1] as f64);
                a > lo[k] - 0.02 && a < hi[k] + 0.02 && z > lo[2] - 0.02 && z < hi[2] + 0.02
            }));
            let name = if s.flat() { "plate boards ground" } else { "sheet structure" };
            for t in &s.tris {
                let tri = t.map(|i| Corner { at: { let p = s.pos[i as usize]; [p[0] as f32, p[2] as f32, -p[1] as f32] }, uv: s.uv[i as usize], fade: 255.0 });
                let mut left = vec![tri];
                if under.is_some() {
                    left = split_until(tri, 0.25, &|t| t.iter().all(|c| !inside(c.at)), &|t| t.iter().all(|c| inside(c.at)));
                }
                for t in left {
                    // the squares they lie in: a floor can be larger than one
                    let c = chunks.entry((name.to_string(), (t[0].at[0] as f64 / CHUNK).floor() as i64, (t[0].at[2] as f64 / CHUNK).floor() as i64)).or_default();
                    push(c, &t, &skin);
                    ground_tris += 1;
                }
            }
        }
        // what is laid over surfaces: only where one lies behind, as the game projects it. Its walls can have doors the
        // picture runs across
        // (`covered`: how much of a triangle has a surface at it)
        let mut mixed = laid;
        let covered = |b: &Behind, t: &[Corner; 3]| { let v = samples(t); v.iter().filter(|p| b.any(**p, normal(t))).count() as f32 / v.len() as f32 };
        let mut behind = Behind::new(mixed.iter(), chunks.iter().filter(|(k, _)| !k.0.starts_with("breakable:window") && !k.0.starts_with("foliage")).map(|(_, c)| c), &tall);
        // mixed surfaces, largest first: a stain lies on something, ground does not
        let whole = |l: &Laid| l.tris.iter().map(|(t, _)| area(t)).sum::<f32>();
        mixed.sort_by(|a, b| whole(b).total_cmp(&whole(a)));
        let (mut stains, mut grounds) = (0usize, 0usize);
        for l in &mixed {
            let parts: Vec<f32> = l.tris.iter().map(|(t, _)| covered(&behind, t)).collect();
            let on = l.tris.iter().zip(&parts).map(|((t, _), c)| area(t) * c).sum::<f32>() / whole(l).max(1e-6);
            // ground laid as an overlay: whole where it is the surface, its picture's shape where something is under it
            if l.loose {
                let decal = l.tris.first().is_some_and(|(_, k)| skins::kind(lib, k.material) == skins::Kind::Decal);
                let level = l.tris.iter().all(|(t, _)| normal(t)[1].abs() > 0.7);
                let ground = on < 0.5 && whole(l) > if level { 2.0 } else { 0.1 };
                grounds += ground as usize;
                for ((t, skin), cover) in l.tris.iter().zip(&parts) {
                    let solid = (ground && *cover < 1.0).then(|| skins.whole(skin.material, Some(skin.paint))).flatten().map(|k| sheet_colour(k, lib));
                    if let Some(s) = solid {
                        push(chunks.entry((l.part.clone(), l.square.0, l.square.1)).or_default(), &t.map(|v| Corner { fade: 255.0, ..v }), &s);
                        behind.add(t.map(|v| v.at));
                    } else if !decal {
                        let off = normal(t).map(|x| x * 0.004);
                        push(chunks.entry(("decal structure".into(), l.square.0, l.square.1)).or_default(), &t.map(|v| Corner { at: [0, 1, 2].map(|k| v.at[k] + off[k]), ..v }), skin);
                    }
                }
                continue;
            }
            if on > 0.8 {
                stains += 1;
                continue;
            }
            grounds += 1;
            let c = chunks.entry((l.part.clone(), l.square.0, l.square.1)).or_default();
            for ((t, skin), _) in l.tris.iter().zip(&parts).filter(|(_, c)| on < 0.2 || **c < 1.0) {
                push(c, &t.map(|v| Corner { fade: 255.0, ..v }), skin);
                behind.add(t.map(|v| v.at));
            }
        }
        if std::env::var("R6MAPS_STATS").is_ok() {
            eprintln!("SHEETS {name}: {} drawn, {no_skin} without a picture; {decals} decals left out; {grounds} mixed surfaces, {stains} stains left out", sheets.len());
            let mut u: Vec<_> = unseen.iter().collect();
            u.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
            for (m, (n, size)) in u.iter().take(30) {
                eprintln!("  UNSEEN {m:x} {n} parts up to {size:.1} m, textures {}", lib.small.get(m).map(|b| level::refs(b, &textures, 0).len()).unwrap_or(0));
            }
        }
        let mut keys: Vec<_> = chunks.keys().cloned().collect();
        keys.sort();
        for k in keys {
            let (pos, wears, tris) = &chunks[&k];
            w.skinned(&format!("{} #{},{}", k.0, k.1, k.2), pos, wears, tris);
        }
        variants_len = cache.len();
        *counts.entry("decals").or_default() += decals;
        *counts.entry("hidden").or_default() += hidden;
    }
    let mut variants: HashMap<(u64, [i32; 3], bool), Variant> = HashMap::new();
    for (i, it) in items.iter().enumerate().filter(|_| !light) {
        let p = it.p;
        let (pos, tris, _, _) = &meshes[&p.mesh];
        let vkey = (p.mesh, it.up.map(|v| (v * 1000.0).round() as i32), it.light);
        let v = variants.entry(vkey).or_insert_with(|| {
            let (pos, tris) = if it.light { simplify(pos, tris) } else { (pos.clone(), tris.clone()) };
            let (mut g, mut s) = (Vec::new(), Vec::new());
            for t in &tris {
                let [a, b, c] = t.map(|i| pos[i as usize]);
                let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                let upness = if len > 0.0 { (n[0] * it.up[0] + n[1] * it.up[1] + n[2] * it.up[2]) / len } else { 0.0 };
                if upness >= GROUND { g.push(*t) } else { s.push(*t) }
            }
            let acc = w.positions(&pos);
            let label = format!("{:x}", p.mesh);
            Variant {
                ground: (!g.is_empty()).then(|| w.mesh(&format!("{label} ground"), acc, &g)),
                structure: (!s.is_empty()).then(|| w.mesh(&format!("{label} structure"), acc, &s)),
                counts: (g.len(), s.len()),
            }
        });
        let node = mul(&C, &transpose(&p.matrix));
        let (kind, extras) = if p.group {
            (format!("breakable:{}", shapes[&p.entity]), Some(json!({"entity": p.entity.to_string(), "mesh": format!("{:x}", p.mesh)})))
        } else if stuck[i] {
            ("decor".to_string(), None)
        } else if trees[i] {
            ("foliage".to_string(), Some(json!({"mesh": format!("{:x}", p.mesh)})))
        } else if it.plate {
            ("plate".to_string(), Some(json!({"entity": p.entity.to_string()})))
        } else {
            (String::new(), None)
        };
        if let Some(g) = v.ground {
            let n = if kind.is_empty() { "ground".to_string() } else { format!("{kind} ground") };
            w.node(&n, g, &node, extras.clone());
            ground_tris += v.counts.0;
        }
        if let Some(s) = v.structure {
            let n = if kind.is_empty() { "structure".to_string() } else { format!("{kind} structure") };
            w.node(&n, s, &node, extras.clone());
            structure_tris += v.counts.1;
        }
    }
    let stem = file_stem(&name);
    std::fs::create_dir_all(out)?;
    let mut list: Vec<_> = breakables
        .iter()
        .map(|(e, (lo, hi, n, via))| {
            json!({"entity": e.to_string(), "group": format!("{via:x}"), "shape": shapes[e], "pieces": n,
                   "min": lo.map(|v| (v * 1000.0).round() / 1000.0), "max": hi.map(|v| (v * 1000.0).round() / 1000.0)})
        })
        .collect();
    list.sort_by_key(|b| b["entity"].as_str().unwrap_or("").parse::<u64>().unwrap_or(0));
    // the viewer sizes reinforcements to the wall panel they sit on, so the panels' bounds travel with the level
    // (with their ids, which replays use for the objects their cuts land on; furniture and decor ids are listed so
    // the viewer can leave their cuts out)
    // what the fixed floor just outside a hatch wears, for hatches whose own boards name nothing
    let beside = |lo: [f64; 3], hi: [f64; 3]| -> Option<Skin> {
        let (cx, cy) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
        [[lo[0] - 0.3, cy], [hi[0] + 0.3, cy], [cx, lo[1] - 0.3], [cx, hi[1] + 0.3]].iter().find_map(|q| {
            items.iter().filter(|it| !it.p.group && !it.plate && it.lo[0] < q[0] && it.hi[0] > q[0] && it.lo[1] < q[1] && it.hi[1] > q[1] && it.hi[2] > hi[2] - 0.15 && it.lo[2] < hi[2] + 0.15).find_map(|it| {
                let (pos, tris, _, _) = meshes.get(&it.p.mesh)?;
                let m = &it.p.matrix;
                let at = |v: [f32; 3]| [0, 1, 2].map(|c| (0..3).map(|k| v[k] as f64 * m[k][c]).sum::<f64>() + m[3][c]);
                let t = tris.iter().find(|t| {
                    let [a, b, c] = t.map(|i| at(pos[i as usize]));
                    let d = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
                    let (u, v) = (((b[1] - c[1]) * (q[0] - c[0]) + (c[0] - b[0]) * (q[1] - c[1])) / d, ((c[1] - a[1]) * (q[0] - c[0]) + (a[0] - c[0]) * (q[1] - c[1])) / d);
                    d.abs() > 1e-9 && u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (u * a[2] + v * b[2] + (1.0 - u - v) * c[2] - hi[2]).abs() < 0.12
                })?;
                let mut end = 0;
                let part = subs.get(&it.p.mesh).and_then(|s| s.iter().find(|x| { end += x.0; t[0] < end })).map(|x| x.1 as usize).unwrap_or(0);
                let material = *worn_by.get(&(it.p.via, it.p.mesh))?.get(part)?;
                let (material, paint) = dressed(it.p.entity, material)?;
                skins.of(material, paint).filter(|s| !s.cutout)
            })
        })
    };
    let skin_json = |s: Skin| json!({"layer": (s.layer != skins::NONE).then_some(s.layer), "paint": s.paint, "color": s.rgb, "repeats": s.repeats});
    let panels: Vec<_> = list.iter().filter(|b| b["shape"] != "object" && b["shape"] != "stairs").map(|b| {
        let mut p = json!({"entity": b["entity"], "shape": b["shape"], "min": b["min"], "max": b["max"]});
        // a soft wall's plaster: its faces' ids (the objects the replays' cuts name) and how far up and down it goes
        let at = |k: &str| [0, 1, 2].map(|i| b[k][i].as_f64().unwrap_or(0.0));
        let own = if b["shape"] == "wall" { plaster::of_panel(&faces, at("min"), at("max")) } else { vec![] };
        if !own.is_empty() {
            let r = |v: f64| (v * 1000.0).round() / 1000.0;
            p["faces"] = json!(own.iter().map(|f| f.entity.to_string()).collect::<Vec<_>>());
            p["plaster"] = json!([r(own.iter().map(|f| f.lo[2]).fold(f64::INFINITY, f64::min)), r(own.iter().map(|f| f.hi[2]).fold(f64::NEG_INFINITY, f64::max))]);
        }
        // what its two sides wear: a wall's towards the lower and the higher coordinate, a floor's below and above
        let (lo, hi) = (at("min"), at("max"));
        let sides: [Option<Skin>; 2] = if b["shape"] == "wall" {
            let k = if hi[0] - lo[0] < hi[1] - lo[1] { 0 } else { 1 };
            let mid = (lo[k] + hi[k]) / 2.0;
            [false, true].map(|up| own.iter().filter(|f| (f.lo[k] > mid) == up).find_map(|f| face_skin(f)))
        } else if b["shape"] == "hatch" || b["shape"] == "floor" {
            let mut s = [lo[2], hi[2]].map(|z| floor_at((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, z, ((hi[2] - lo[2]) / 2.0).max(0.12), false));
            s[1] = s[1].or_else(|| beside(lo, hi));
            s
        } else {
            [None, None]
        };
        if sides.iter().any(|s| s.is_some()) {
            p["sides"] = json!(sides.map(|s| s.map(skin_json)));
        }
        p
    }).collect();
    if std::env::var("R6MAPS_STATS").is_ok() {
        let walls = panels.iter().filter(|p| p["shape"] == "wall").count();
        let with: Vec<_> = panels.iter().filter(|p| p["faces"].is_array()).collect();
        let tall = with.iter().filter(|p| p["plaster"][1].as_f64() > p["max"][2].as_f64().map(|v| v + 0.05)).count();
        let used: std::collections::HashSet<&str> = with.iter().flat_map(|p| p["faces"].as_array().unwrap()).filter_map(|v| v.as_str()).collect();
        let upright = faces.iter().filter(|f| f.axis().is_some()).count();
        eprintln!("PLASTER {name}: {walls} walls, {} with plaster, {tall} taller than their panel; {} of {upright} upright faces used", with.len(), used.len());
    }
    let objects: Vec<_> = list.iter().filter(|b| b["shape"] == "object" || b["shape"] == "stairs").map(|b| b["entity"].clone()).collect();
    // and the game's destruction inputs, so the viewer can size each cut of the replay as the game does
    let mut inputs: Vec<_> = lib.inputs.iter().collect();
    inputs.sort_by_key(|(id, _)| **id);
    let inputs: serde_json::Map<String, serde_json::Value> = inputs.into_iter().map(|(id, i)| (id.to_string(), json!(i))).collect();
    let pictures = (skins.count() > 0).then(|| json!({"view": w.data(&skins.blob), "count": skins.count(), "size": skins::SIZE, "levels": skins::MIPS, "format": "bc1"}));
    if std::env::var("R6MAPS_STATS").is_ok() {
        let n = |k: &str| panels.iter().filter(|p| p["shape"] == k).count();
        let with = |k: &str, i: usize| panels.iter().filter(|p| p["shape"] == k && !p["sides"][i].is_null()).count();
        eprintln!("SKINS {name}: {} pictures; walls {} of {} and {}; hatches {} of {}; floors {} of {}; {} parts hidden", skins.count(), with("wall", 0), n("wall"), with("wall", 1), with("hatch", 1), n("hatch"), with("floor", 1), n("floor"), counts.get("hidden").copied().unwrap_or(0));
    }
    // the surfaces the game makes, by the ids replays name when they are cut: which way each faces, z up
    let made: Vec<_> = sheets.iter().filter(|s| (0..3).all(|k| s.hi[k] - s.lo[k] < 200.0)).map(|s| {
        let c = [0, 1, 2].map(|j| s.pos[s.tris[0][j] as usize]);
        let (u, v) = ([0, 1, 2].map(|k| c[1][k] - c[0][k]), [0, 1, 2].map(|k| c[2][k] - c[0][k]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = n.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
        json!({"entity": s.entity.to_string(), "normal": n.map(|x| (x / l * 1000.0).round() / 1000.0)})
    }).collect();
    let bytes = w.write(
        &out.join(format!("{stem}.glb")),
        json!({"r6maps": {"map": name, "worldId": world.map(|x| x.to_string()), "archive": key, "format": FORMAT, "pictures": pictures, "panels": panels, "sheets": made, "bombs": bombs, "objects": objects, "inputs": inputs}}),
    )?;
    let info = json!({
        "map": name, "archive": key, "worldId": world.map(|x| x.to_string()),
        "frame": "replay frame (metres, z up); the .glb is glTF Y-up: (x, y, z) written as (x, z, -y)",
        "converter": {"name": "r6-maps", "version": env!("CARGO_PKG_VERSION"), "format": FORMAT},
        "placements": items.len(), "uniqueMeshes": variants.len().max(variants_len), "droppedSmall": dropped, "nodes": if light { "merged chunks" } else { "one per placement" }, "groundTriangles": ground_tris, "structureTriangles": structure_tris,
        "skippedFar": counts.get("skipped_far").copied().unwrap_or(0), "skippedBroken": counts.get("skipped_broken").copied().unwrap_or(0), "skippedUntextured": counts.get("skipped_untextured").copied().unwrap_or(0), "skippedHulls": counts.get("skipped_hulls").copied().unwrap_or(0), "decalTriangles": counts.get("decals").copied().unwrap_or(0), "trees": counts.get("trees").copied().unwrap_or(0),
        "bytes": bytes, "seconds": (t0.elapsed().as_secs_f64() * 10.0).round() / 10.0,
        "breakables": list,
    });
    std::fs::write(out.join(format!("{stem}.json")), serde_json::to_string_pretty(&info)?)?;
    Ok(info)
}
