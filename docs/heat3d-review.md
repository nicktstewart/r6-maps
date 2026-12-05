# Review of 3DHeat-Ext-R6

r6-maps follows the file layouts that [3DHeat-Ext-R6](https://github.com/Holdi601/3DHeat-Ext-R6) by Holdi601
(MIT) worked out. Before we built on it, we read its whole source. This page records what it does, what we
checked, and how r6-maps differs.

- **Reviewed:** version 0.9.0, commit `24459c8` (2026-11-29 03:42 JST), about 12,400 lines of Python.
- **Result:** we found nothing malicious. It reads the game's files, writes its own outputs, and contacts
  only GitHub to check for updates. Two points carry some risk; see [Risks](#risks).

## How it builds a map

1. **Find the game.** It reads Steam's registry keys and `libraryfolders.vdf`, or you choose the folder.
2. **Pick archives.** It reads the map's own `datapc64_pvp<NN>_<map>*.forge` archives, the mesh banks
   (`*_bnk_*mesh.forge`), and the shared `datapc64.forge` and `datapc64_ondemand*.forge` archives.
3. **Unpack.** A `.forge` file starts with `scimitar\0` and a version number. Entries sit on 4 KB pages.
   Each entry has a header block, which lists `(id, size)` for every resource, then data blocks. Chunks are
   either stored as-is or compressed with Oodle. It loads Oodle from a DLL: you supply it, or the standalone
   build finds one in the game folder. It unpacks every resource to disk, about 10 GB.
4. **Read the level.**
   - Every resource starts with `n:u16, u16, n bytes, size:u32`, then `kind:u32, id:u64`.
   - A **mesh** stores 16-bit positions with a scale per vertex, and u16 triangles.
   - An **entity** holds a 4×4 world matrix in the replays' frame (metres, Z up). After the matrix, it names
     **wrappers** (one mesh each) or **groups** (several meshes: breakable objects).
   - The **world** resource's id is the replays' map id.
5. **Write the level.**
   - It splits faces into ground and structure by their normal.
   - It finds the wide, untextured ground plates.
   - It labels breakables as walls, floors or objects.
   - It drops anything more than 600 m from the map's centre.
   - It simplifies dense props.
   - It writes a `.glb` with the axes stored as (x, z, y), so the result is mirrored for an ordinary glTF viewer.

## What we checked

- **Network.** Only `update.py` and `app/update.py` connect anywhere. They check GitHub releases, and only these
  hosts are allowed: `api.github.com`, `github.com`, `objects.githubusercontent.com`,
  `release-assets.githubusercontent.com` and `codeload.github.com`. Release downloads are checked against
  `SHA256SUMS` and GitHub's own digest, and archives are extracted safely. Updates ask before installing.
  `HEAT3D_NO_UPDATE` turns them off.
- **Registry.** It only reads the registry: Steam's paths, its own uninstall key, and the theme. It never writes.
- **Native code.** It uses `ctypes` only for Oodle decompression, window and DPI settings, and the tray icon.
- **Processes.** It runs only its own commands, `git` or `pip` for updates, and the system's folder opener.
- **Files.** It deletes only its own temporary files and outputs. It does not touch the game's process, memory,
  anti-cheat or network.

## Risks

- **The source-copy updater** (`update.py`, `_replace_from_archive`) downloads a source zip from GitHub with no
  checksum. It checks `VERSION` and blocks path traversal, but the code is not signed. If someone took over the
  GitHub account, every source-copy user would run their code at the next update. Set `HEAT3D_NO_UPDATE`, or
  read each update before you install it.
- **Oodle runs in-process through `ctypes`** from a DLL that you supply. A tampered DLL runs with your
  permissions. Use only the library from your own game or SDK.

## How r6-maps differs

- **Rust, no code copied.** It uses the same layouts and the same splitting rules.
- **No unpack.** It indexes the archives in memory: 41 archives in about 20 s, then about 5 s per map.
  It writes no cache.
- **No DLL.** It decompresses with [oozextract](https://github.com/lvlvllvlvllvlvl/oozextract), an open-source
  Rust port of ooz.
- **Ubisoft Connect and Steam.** It finds both installs from the registry and the default folders.
- **Ordinary glTF.** It writes Y-up glTF that is not mirrored. The viewer turns it back to Z up.
- **Breakable bounds.** It writes a `.json` beside the level with each breakable's bounds, so floor plans can be
  checked against the real walls.
- **Type ids from more than one build.** 3DHeat's constants for every type except meshes do not match the Y11S4
  build (Y11S4_Alpha05). We found the Y11S4 ids by the files' structure: an entity holds a transform at +16, a
  wrapper names one mesh, a group names several meshes, and the world's id equals the replay's map id. Both sets
  are mapped in `src/index.rs`.

| Type     | 3DHeat 0.9.0 | Y11S4    |
| -------- | ------------ | -------- |
| entity   | 3adfcf6c     | e195240f |
| wrapper  | 7dfeb735     | 9f29b3c5 |
| group    | adbf7ffe     | a1fade37 |
| world    | b4f9751b     | 65c5b9b0 |
| material | 505a2021     | aae211b3 |
| texture  | 87ce3d94     | 170dc9ed |
| mesh     | abeb2dfb     | abeb2dfb |

**Check.** We built Border and loaded it with a Y11S4 ranked round. Of 174 player positions, 173 stand within
25 cm of the level's floor, most within 3 cm. With the X axis mirrored, none do.
