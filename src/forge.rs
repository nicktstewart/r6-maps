//! Siege's asset archives (`.forge`), read by walking their data, not their index.
//!
//! ```text
//! file    "scimitar\0", version:u32 (33 or 34), ... then entries, each on a 4 KB boundary
//! entry   a header block, then data blocks
//! block   magic 37 aa fb 57 99 fa 15 10, version:u16, compression:u8, flags:u32, chunks:u32,
//!         per chunk (uncompressed:u32, compressed:u32), then per chunk checksum:u32 and its bytes;
//!         a chunk whose two sizes are equal is stored as it is, others are Oodle (Leviathan)
//! header  the header block's data: count:u32, then per resource id:u64 and size:u32;
//!         the data blocks hold the resources one after the other
//! ```
//!
//! The layout follows Holdi601's heat3d-r6-maps (MIT), which worked it out from the game's files.

use anyhow::{Result, anyhow, bail};
use memmap2::Mmap;
use std::fs::File;
use std::path::{Path, PathBuf};

pub const MAGIC: &[u8] = b"scimitar\0";
pub const BLOCK: [u8; 8] = [0x37, 0xaa, 0xfb, 0x57, 0x99, 0xfa, 0x15, 0x10];
const PAGE: usize = 0x1000;
const MAX_CHUNKS: u32 = 1 << 18;

#[derive(Clone, Copy, Debug)]
pub struct Chunk {
    pub size: u32,
    pub packed: u32,
    pub start: usize,
}

impl Chunk {
    pub fn stored(&self) -> bool {
        self.size == self.packed
    }
}

#[derive(Clone, Debug)]
pub struct Block {
    pub end: usize,
    pub chunks: Vec<Chunk>,
}

impl Block {
    pub fn size(&self) -> u64 {
        self.chunks.iter().map(|c| c.size as u64).sum()
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub start: usize,
    pub end: usize,
    pub resources: Vec<(u64, u32)>,
    pub blocks: Vec<Block>,
}

impl Entry {
    pub fn size(&self) -> u64 {
        self.resources.iter().map(|r| r.1 as u64).sum()
    }
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    d.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}
pub fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    d.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()))
}
pub fn u64_at(d: &[u8], at: usize) -> Option<u64> {
    d.get(at..at + 8).map(|b| u64::from_le_bytes(b.try_into().unwrap()))
}
pub fn f32_at(d: &[u8], at: usize) -> Option<f32> {
    u32_at(d, at).map(f32::from_bits)
}

/// Oodle-decompress `src` into exactly `size` bytes.
pub fn decompress(src: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut out = vec![0u8; size];
    let got = oozextract::Extractor::new()
        .read_from_slice(src, &mut out)
        .map_err(|e| anyhow!("oodle: {e:?}"))?;
    if got != size {
        bail!("oodle gave {got} bytes for {size}");
    }
    Ok(out)
}

pub fn read_block(d: &[u8], at: usize) -> Result<Block> {
    if d.get(at..at + 8) != Some(&BLOCK[..]) {
        bail!("no block at {at:#x}");
    }
    let n = u32_at(d, at + 15).ok_or_else(|| anyhow!("short block"))?;
    let _ = u16_at(d, at + 8);
    if n == 0 || n > MAX_CHUNKS {
        bail!("block at {at:#x} claims {n} chunks");
    }
    let table = at + 19;
    if table + 8 * n as usize > d.len() {
        bail!("block at {at:#x} runs past the file");
    }
    let mut chunks = Vec::with_capacity(n as usize);
    let mut p = table + 8 * n as usize;
    for k in 0..n as usize {
        let size = u32_at(d, table + 8 * k).unwrap();
        let packed = u32_at(d, table + 8 * k + 4).unwrap();
        if size != 0 && packed > size + 64 {
            bail!("block at {at:#x}: chunk {k} is {packed} bytes for {size}");
        }
        chunks.push(Chunk { size, packed, start: p + 4 });
        p += 4 + packed as usize;
    }
    if p > d.len() {
        bail!("block at {at:#x} runs past the file");
    }
    Ok(Block { end: p, chunks })
}

pub fn chunk_bytes(d: &[u8], c: &Chunk) -> Result<Vec<u8>> {
    let src = d.get(c.start..c.start + c.packed as usize).ok_or_else(|| anyhow!("chunk past the file"))?;
    if c.stored() { Ok(src.to_vec()) } else { decompress(src, c.size as usize) }
}

pub fn read_entry(d: &[u8], at: usize) -> Result<Entry> {
    let head = read_block(d, at)?;
    let mut raw = Vec::new();
    for c in &head.chunks {
        raw.extend(chunk_bytes(d, c)?);
    }
    let count = u32_at(&raw, 0).ok_or_else(|| anyhow!("entry at {at:#x}: empty header"))? as usize;
    if count == 0 || count > (raw.len() - 4) / 12 {
        bail!("entry at {at:#x}: {count} resources in a {}-byte header", raw.len());
    }
    let resources: Vec<(u64, u32)> = (0..count)
        .map(|i| (u64_at(&raw, 4 + 12 * i).unwrap(), u32_at(&raw, 12 + 12 * i).unwrap()))
        .collect();
    let mut e = Entry { start: at, end: head.end, resources, blocks: Vec::new() };
    let want = e.size();
    let (mut have, mut p) = (0u64, head.end);
    while have < want {
        let b = read_block(d, p)?;
        have += b.size();
        p = b.end;
        e.blocks.push(b);
    }
    if have != want {
        bail!("entry at {at:#x}: {have} bytes of data for {want}");
    }
    e.end = p;
    Ok(e)
}

/// An entry's data: its resources one after the other.
pub fn unpack(d: &[u8], e: &Entry) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(e.size() as usize);
    for b in &e.blocks {
        for c in &b.chunks {
            out.extend(chunk_bytes(d, c)?);
        }
    }
    Ok(out)
}

/// (kind, id, payload start) of a resource: `n:u16, u16, n bytes, size:u32`, then `kind:u32, id:u64`.
pub fn head(body: &[u8]) -> (u32, u64, usize) {
    let Some(n) = u16_at(body, 0) else { return (0, 0, 0) };
    let at = 4 + n as usize + 4;
    match (u32_at(body, at), u64_at(body, at + 4)) {
        (Some(k), Some(id)) => (k, id, at),
        _ => (0, 0, 0),
    }
}

pub struct Forge {
    pub path: PathBuf,
    pub data: Mmap,
    pub version: u32,
}

impl Forge {
    pub fn open(path: &Path) -> Result<Forge> {
        let f = File::open(path)?;
        // SAFETY: read-only map of a file we do not modify; the game must not be patching it meanwhile.
        let data = unsafe { Mmap::map(&f)? };
        if data.get(..9) != Some(MAGIC) {
            bail!("{} is not a forge archive", path.display());
        }
        let version = u32_at(&data, 9).unwrap_or(0);
        Ok(Forge { path: path.to_path_buf(), data, version })
    }

    /// Every entry that holds one resource, by reading its header block only: `(id, its data block)`. Texture archives
    /// are such entries end to end, and their sizes carry a flag in the top bits, so `entries` cannot read them.
    pub fn each_single(&self, mut f: impl FnMut(u64, &Block)) {
        let d = &self.data[..];
        let mut at = PAGE;
        while at < d.len() {
            let next = (|| {
                let h = read_block(d, at).ok()?;
                if h.size() != 32 {
                    return None;
                }
                let raw = chunk_bytes(d, h.chunks.first()?).ok()?;
                let b = read_block(d, h.end).ok()?;
                if u32_at(&raw, 0)? == 1 {
                    f(u64_at(&raw, 4)?, &b);
                }
                Some(b.end.div_ceil(PAGE) * PAGE)
            })();
            at = next.unwrap_or(0).max(at + PAGE);
        }
    }

    /// Every entry, in file order, found by its header block on a 4 KB boundary.
    pub fn entries(&self) -> impl Iterator<Item = Entry> + '_ {
        let d = &self.data[..];
        let mut at = PAGE;
        std::iter::from_fn(move || {
            while at < d.len() {
                if d.get(at..at + 8) == Some(&BLOCK[..]) {
                    if let Ok(e) = read_entry(d, at) {
                        at = (at + PAGE).max(e.end.div_ceil(PAGE) * PAGE);
                        return Some(e);
                    }
                }
                at += PAGE;
            }
            None
        })
    }
}
