# Notice

## Credit

The archive layout (`.forge` blocks and entries) and the level layout follow
[heat3d-r6-maps](https://github.com/Holdi601/3DHeat-Ext-R6), part of
[3DHeat-Ext-R6](https://github.com/Holdi601/3DHeat-Ext-R6) by Holdi601 (MIT). That project worked the
layouts out from the game's files. The layouts covered:

- `.forge` blocks and entries;
- the mesh, wrapper, group and entity resources;
- the world matrix, in the replays' frame;
- the ground, structure and breakable split, and the ground-plate test.

This crate is a Rust rewrite for the r6replay desktop app; no code is copied. It differs in four ways:

- It decompresses in memory and writes no unpacked cache.
- It uses an open-source decompressor, so you do not need a separate Oodle library.
- It writes ordinary Y-up glTF, which is not mirrored.
- It lists each breakable object's bounds for checking floor plans.

Oodle decompression: [oozextract](https://github.com/lvlvllvlvllvlvl/oozextract) (MIT), a Rust port of
[ooz](https://github.com/powzix/ooz), an independent open-source implementation of the Kraken, Mermaid,
Selkie and Leviathan formats.

## What it reads and writes

- **Reads:** the `.forge` archives of your own Rainbow Six Siege installation (Ubisoft Connect or Steam), read-only. The installation is found from the Ubisoft Connect install record and Steam's library list, both read-only.
- **Writes:** a `.glb` and a `.json` per map, in the folder you choose, on your machine.
- **Never:** it does not start the game or touch its process, memory, anti-cheat or network. It downloads nothing and sends nothing anywhere.

## Game data

No Ubisoft asset, code or library is part of this repository or its releases. The levels you build hold
Ubisoft's geometry: keep them on your machine for your own use. Do not share, publish or redistribute them,
and do not use them to train AI models.

Rainbow Six Siege is a trademark of Ubisoft. This project is not affiliated with or endorsed by Ubisoft.
Rights holders can open an issue and we will respond promptly.
