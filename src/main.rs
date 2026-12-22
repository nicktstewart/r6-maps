//! `r6-maps`: build Rainbow Six Siege maps from your own installation.
//!
//! ```text
//! r6-maps installs                         the installations found (Ubisoft Connect, Steam)
//! r6-maps list [--game <folder>]           the maps in an installation
//! r6-maps build <Map>... | --all [--game <folder>] --out <folder> [--full]
//! ```
//!
//! The levels stay on your machine. They hold Ubisoft's geometry: do not share or publish them.

use anyhow::{Result, bail};
use r6_maps::{export, index, install};
use std::path::PathBuf;

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn game(args: &[String]) -> Result<PathBuf> {
    if let Some(g) = arg(args, "--game") {
        let p = PathBuf::from(g);
        if !install::is_game(&p) {
            bail!("{} holds no .forge archives", p.display());
        }
        return Ok(p);
    }
    match install::find().into_iter().next() {
        Some(i) => Ok(i.path),
        None => bail!("Rainbow Six Siege was not found; name its folder with --game <folder>"),
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("installs") => {
            for i in install::find() {
                println!("{:<8} {}", i.source, i.path.display());
            }
        }
        Some("probe") => {
            // resource kinds in one archive: `r6-maps probe <file.forge>`
            let p = PathBuf::from(args.get(1).ok_or_else(|| anyhow::anyhow!("probe <file.forge>"))?);
            let f = r6_maps::forge::Forge::open(&p)?;
            let mut kinds: std::collections::HashMap<u32, (usize, usize)> = Default::default();
            let (mut entries, mut failed) = (0, 0);
            for e in f.entries() {
                entries += 1;
                let Ok(body) = r6_maps::forge::unpack(&f.data, &e) else { failed += 1; continue };
                let mut o = 0usize;
                for &(_, size) in &e.resources {
                    let r = &body[o..(o + size as usize).min(body.len())];
                    let k = kinds.entry(r6_maps::forge::head(r).0).or_default();
                    k.0 += 1;
                    k.1 += size as usize;
                    o += size as usize;
                }
            }
            if let Ok(n) = std::env::var("R6MAPS_DUMP") {
                // first bytes of the resources of one kind (hex), or of every kind's first resource
                let want = u32::from_str_radix(&n, 16).ok();
                let mut shown: std::collections::HashMap<u32, usize> = Default::default();
                for e in f.entries() {
                    let Ok(body) = r6_maps::forge::unpack(&f.data, &e) else { continue };
                    let mut o = 0usize;
                    for &(rid, size) in &e.resources {
                        let r = &body[o..(o + size as usize).min(body.len())];
                        o += size as usize;
                        let k = r6_maps::forge::head(r).0;
                        if want.is_some_and(|w| w != k) { continue; }
                        let c = shown.entry(k).or_default();
                        if *c >= if want.is_some() { 4 } else { 1 } { continue; }
                        *c += 1;
                        let hex: String = r.iter().take(160).map(|b| format!("{b:02x}")).collect::<Vec<_>>().chunks(16).map(|c| c.join(" ")).collect::<Vec<_>>().join(" | ");
                        println!("kind {k:08x} id {rid:016x} size {size}
  {hex}");
                    }
                }
                return Ok(());
            }
            if let Ok(src) = std::env::var("R6MAPS_REFS") {
                // which kinds the resources of kind <src> name by id (any 8-byte-aligned-or-not u64 after the head)
                let src = u32::from_str_radix(&src, 16)?;
                let mut kind_of: std::collections::HashMap<u64, u32> = Default::default();
                let mut bodies: Vec<Vec<u8>> = Vec::new();
                for e in f.entries() {
                    let Ok(body) = r6_maps::forge::unpack(&f.data, &e) else { continue };
                    let mut o = 0usize;
                    for &(rid, size) in &e.resources {
                        let r = &body[o..(o + size as usize).min(body.len())];
                        o += size as usize;
                        let (k, _, at) = r6_maps::forge::head(r);
                        kind_of.insert(rid, k);
                        if k == src { bodies.push(r[at..].to_vec()); }
                    }
                }
                let mut hist: std::collections::HashMap<(u32, usize), usize> = Default::default();
                for b in &bodies {
                    let mut seen = std::collections::HashSet::new();
                    for s in 12..b.len().saturating_sub(8) {
                        let v = u64::from_le_bytes(b[s..s + 8].try_into().unwrap());
                        if let Some(&k) = kind_of.get(&v) {
                            if seen.insert(v) { *hist.entry((k, s.min(200))).or_default() += 1; }
                        }
                    }
                }
                let mut v: Vec<_> = hist.into_iter().collect();
                v.sort_by_key(|x| std::cmp::Reverse(x.1));
                println!("{} resources of {src:08x}", bodies.len());
                for ((k, s), n) in v.iter().take(25) {
                    println!("  names {k:08x} at +{s}{}: {n}", if *s == 200 { "+" } else { "" });
                }
                return Ok(());
            }
            if std::env::var("R6MAPS_MATRIX").is_ok() {
                // per kind: how many resources hold a 4x4 transform (last row or column 0,0,0,1), and where
                let mut hits: std::collections::HashMap<(u32, usize), usize> = Default::default();
                for e in f.entries() {
                    let Ok(body) = r6_maps::forge::unpack(&f.data, &e) else { continue };
                    let mut o = 0usize;
                    for &(_, size) in &e.resources {
                        let r = &body[o..(o + size as usize).min(body.len())];
                        o += size as usize;
                        let (k, _, at) = r6_maps::forge::head(r);
                        for off in (0..96).step_by(4) {
                            let s = at + off;
                            if s + 64 > r.len() { break; }
                            let m: Vec<f32> = (0..16).map(|i| f32::from_le_bytes(r[s + 4 * i..s + 4 * i + 4].try_into().unwrap())).collect();
                            let col = m[3] == 0.0 && m[7] == 0.0 && m[11] == 0.0 && m[15] == 1.0;
                            let row = m[12] == 0.0 && m[13] == 0.0 && m[14] == 0.0 && m[15] == 1.0;
                            let unit = (0..3).all(|c| { let l = m[c * 4] * m[c * 4] + m[c * 4 + 1] * m[c * 4 + 1] + m[c * 4 + 2] * m[c * 4 + 2]; l > 0.0001 && l < 10000.0 });
                            if (col || row) && unit && m.iter().all(|v| v.is_finite()) {
                                *hits.entry((k, off)).or_default() += 1;
                                break;
                            }
                        }
                    }
                }
                let mut v: Vec<_> = hits.into_iter().collect();
                v.sort_by_key(|x| std::cmp::Reverse(x.1));
                for ((k, off), n) in v.iter().take(20) {
                    println!("{k:08x} matrix at +{off}: {n}");
                }
                return Ok(());
            }
            if std::env::var("R6MAPS_KNOWN").is_ok() {
                let known = [(0xABEB2DFBu32, "mesh"), (0x7DFEB735, "wrapper"), (0xADBF7FFE, "group"), (0x3ADFCF6C, "entity"), (0xB4F9751B, "world"), (0x505A2021, "material"), (0x87CE3D94, "texture")];
                let line: Vec<String> = known.iter().filter_map(|(k, n)| kinds.get(k).map(|c| format!("{n} {}", c.0))).collect();
                println!("{}: {}", p.file_name().unwrap().to_string_lossy(), line.join(", "));
                return Ok(());
            }
            let mut v: Vec<_> = kinds.into_iter().collect();
            v.sort_by_key(|x| std::cmp::Reverse(x.1.0));
            println!("version {} entries {entries} unreadable {failed}", f.version);
            for (k, (n, b)) in v.iter().take(25) {
                println!("{k:08x} {n:>8} {:>10} KB", b / 1024);
            }
        }
        Some("survey") => {
            // which kinds name mesh ids (wrapper candidates), and which name those (group candidates)
            use rayon::prelude::*;
            let g = game(&args)?;
            let paths = index::select(&g)?;
            let lib = index::Library::build(&paths, &|_| {})?;
            let meshes: std::collections::HashSet<u64> = lib.meshes.keys().copied().collect();
            eprintln!("{} meshes", meshes.len());
            let scan = |want: &std::collections::HashSet<u64>| -> (Vec<((String, u32), usize)>, std::collections::HashMap<u32, std::collections::HashSet<u64>>) {
                let per: Vec<_> = lib.archives.par_iter().map(|f| {
                    let class = if index::map_key(&f.path.file_name().unwrap().to_string_lossy()).is_some() { "map" } else { "shared" }.to_string();
                    let mut h: std::collections::HashMap<(String, u32), usize> = Default::default();
                    let mut ids: std::collections::HashMap<u32, std::collections::HashSet<u64>> = Default::default();
                    for e in f.entries() {
                        let Ok(body) = r6_maps::forge::unpack(&f.data, &e) else { continue };
                        let mut o = 0usize;
                        for &(rid, size) in &e.resources {
                            let r = &body[o..(o + size as usize).min(body.len())];
                            o += size as usize;
                            if r.len() > 8192 { continue; }
                            let (k, _, at) = r6_maps::forge::head(r);
                            if k == index::MESH { continue; }
                            let hit = (at + 12..r.len().saturating_sub(8)).any(|s| want.contains(&u64::from_le_bytes(r[s..s + 8].try_into().unwrap())));
                            if hit { *h.entry((class.clone(), k)).or_default() += 1; ids.entry(k).or_default().insert(rid); }
                        }
                    }
                    (h, ids)
                }).collect();
                let mut h: std::collections::HashMap<(String, u32), usize> = Default::default();
                let mut ids: std::collections::HashMap<u32, std::collections::HashSet<u64>> = Default::default();
                for (a, b) in per { for (k, n) in a { *h.entry(k).or_default() += n; } for (k, s) in b { ids.entry(k).or_default().extend(s); } }
                let mut v: Vec<_> = h.into_iter().collect();
                v.sort_by_key(|x| std::cmp::Reverse(x.1));
                (v, ids)
            };
            let (v, ids) = scan(&meshes);
            println!("kinds naming meshes:");
            for ((c, k), n) in v.iter().take(12) { println!("  {c:<6} {k:08x} {n}"); }
            let top = v.first().map(|x| x.0.1).unwrap_or(0);
            let (v2, _) = scan(&ids[&top]);
            println!("kinds naming {top:08x}:");
            for ((c, k), n) in v2.iter().take(12) { println!("  {c:<6} {k:08x} {n}"); }
        }
        Some("find") => {
            // research: resources by id (decimal or 0x hex) in every archive of the install, with their first
            // bytes, and the resources that name them: `r6-maps find <id>...`
            use rayon::prelude::*;
            let g = game(&args)?;
            let want: std::collections::HashSet<u64> = args[1..].iter().filter(|a| !a.starts_with("--") && !std::path::Path::new(a).exists())
                .filter_map(|a| a.strip_prefix("0x").map(|h| u64::from_str_radix(h, 16).ok()).unwrap_or_else(|| a.parse().ok())).collect();
            let mut paths: Vec<PathBuf> = std::fs::read_dir(&g)?.filter_map(|e| e.ok()).map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("forge"))).collect();
            paths.sort();
            let limit: usize = std::env::var("R6MAPS_BYTES").ok().and_then(|v| v.parse().ok()).unwrap_or(256);
            let lines: Vec<String> = paths.par_iter().flat_map(|p| {
                let mut out = vec![];
                let Ok(f) = r6_maps::forge::Forge::open(p) else { return out };
                let name = p.file_name().unwrap().to_string_lossy().to_string();
                for e in f.entries() {
                    let Ok(body) = r6_maps::forge::unpack(&f.data, &e) else { continue };
                    let mut o = 0usize;
                    for &(rid, size) in &e.resources {
                        let r = &body[o..(o + size as usize).min(body.len())];
                        o += size as usize;
                        let (k, _, at) = r6_maps::forge::head(r);
                        if want.contains(&rid) {
                            let hex: String = r.iter().take(limit).map(|b| format!("{b:02x}")).collect::<Vec<_>>().chunks(16).map(|c| c.join(" ")).collect::<Vec<_>>().join("\n    ");
                            out.push(format!("{rid} kind {k:08x} size {size} in {name}\n    {hex}"));
                        } else if r.len() < 65536 {
                            for s in at..r.len().saturating_sub(8) {
                                let v = u64::from_le_bytes(r[s..s + 8].try_into().unwrap());
                                if want.contains(&v) {
                                    out.push(format!("  named by {rid} kind {k:08x} size {size} at +{s} in {name}: {v}"));
                                    break;
                                }
                            }
                        }
                    }
                }
                out
            }).collect();
            for l in lines.iter().take(400) {
                println!("{l}");
            }
        }
        Some("list") => {
            let g = game(&args)?;
            let mut keys: Vec<_> = index::select(&g)?.iter().filter_map(|p| index::map_key(&p.file_name()?.to_string_lossy())).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                println!("{:<22} {k}", export::map_name(&k));
            }
        }
        Some("build") => {
            let g = game(&args)?;
            let out = PathBuf::from(arg(&args, "--out").ok_or_else(|| anyhow::anyhow!("--out <folder> is needed"))?);
            let all = args.iter().any(|a| a == "--all");
            let full = args.iter().any(|a| a == "--full");
            let mut skip = false;
            let wanted: Vec<String> = args[1..]
                .iter()
                .filter(|a| {
                    if skip {
                        skip = false;
                        return false;
                    }
                    if *a == "--game" || *a == "--out" {
                        skip = true;
                        return false;
                    }
                    !a.starts_with("--")
                })
                .map(|a| a.to_lowercase().replace([' ', '-', '_'], ""))
                .collect();
            if !all && wanted.is_empty() {
                bail!("name the maps to build, or --all (see `r6-maps list`)");
            }
            eprintln!("game: {}", g.display());
            let t0 = std::time::Instant::now();
            let paths = index::select(&g)?;
            let lib = index::Library::build(&paths, &|m| eprintln!("  {m}"))?;
            eprintln!(
                "read {} archives in {:.0} s: {} meshes, {} other resources, {} maps",
                paths.len(),
                t0.elapsed().as_secs_f64(),
                lib.meshes.len(),
                lib.small.len(),
                lib.maps.len()
            );
            let mut keys: Vec<_> = lib.maps.keys().cloned().collect();
            keys.sort();
            for k in keys {
                let flat = export::map_name(&k).to_lowercase().replace([' ', '-', '_'], "");
                let short = k.split('_').nth(1).unwrap_or("").to_string();
                if !all && !wanted.iter().any(|w| *w == flat || *w == short || *w == k.replace('_', "")) {
                    continue;
                }
                match export::build(&lib, &k, &out, !full) {
                    Ok(info) => eprintln!(
                        "built {}: {} placements, {} ground and {} structure triangles, {} breakables, {:.0} MB in {} s",
                        info["map"].as_str().unwrap_or(&k),
                        info["placements"],
                        info["groundTriangles"],
                        info["structureTriangles"],
                        info["breakables"].as_array().map(|a| a.len()).unwrap_or(0),
                        info["bytes"].as_f64().unwrap_or(0.0) / 1e6,
                        info["seconds"]
                    ),
                    Err(e) => eprintln!("FAILED {k}: {e:#}"),
                }
            }
        }
        Some("gadgets") => {
            let g = game(&args)?;
            let out = PathBuf::from(arg(&args, "--out").ok_or_else(|| anyhow::anyhow!("--out <folder> is needed"))?);
            let lib = index::Library::build(&index::select(&g)?, &|m| eprintln!("  {m}"))?;
            println!("{}", r6_maps::gadgets::build(&lib, &g, &out)?);
        }
        _ => {
            println!("r6-maps installs | list [--game <folder>] | build <Map>... | --all [--game <folder>] --out <folder> [--full] | gadgets [--game <folder>] --out <folder>");
        }
    }
    Ok(())
}
