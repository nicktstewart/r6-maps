//! Rainbow Six Siege maps from your own installation, as 3D levels for the r6replay desktop app.
//!
//! Reads the game's `.forge` archives read-only (Ubisoft Connect or Steam install), decompresses them in
//! memory, and writes one `.glb` and `.json` per map on your machine. No game data is included in this crate
//! and nothing is uploaded. The archive and mesh layouts follow Holdi601's heat3d-r6-maps (MIT); see
//! NOTICE.md.

pub mod colors;
pub mod destruction;
pub mod export;
pub mod forge;
pub mod gadgets;
pub mod glb;
pub mod index;
pub mod install;
pub mod level;
pub mod plaster;
pub mod skins;
