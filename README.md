# r6-maps

r6-maps builds Rainbow Six Siege map levels from **your own installation**, for the 3D view of the r6replay
desktop app and of the [r6-dissect](https://github.com/nicktstewart/r6-dissect) viewer.

- It reads the game's `.forge` archives read-only and writes a `.glb` (the level) and a `.json` (the
  breakable walls, hatches and objects, with their bounds) per map.
- It finds the game installed through Ubisoft Connect or Steam.
- It needs no Oodle DLL and writes no unpacked cache: one to two minutes to read the install, then about 6 s per map.

**The levels you build are Ubisoft's geometry. Keep them on your machine. Do not share, publish or
redistribute them.** This repository and its releases contain no game data. See [NOTICE.md](NOTICE.md).

## Use

```powershell
cargo build --release
```

```powershell
.\target\release\r6-maps.exe installs
```

```powershell
.\target\release\r6-maps.exe list
```

```powershell
.\target\release\r6-maps.exe build Border Clubhouse --out "$env:LOCALAPPDATA\r6replay\levels"
```

| Command                                                   | What it does                                                    |
| --------------------------------------------------------- | --------------------------------------------------------------- |
| `installs`                                                | The installations found (Ubisoft Connect, Steam).               |
| `list [--game <folder>]`                                  | The maps in an installation.                                    |
| `build <Map>... \| --all [--game <folder>] --out <folder>` | Build levels. `--full` writes every placement at full detail.   |
| `gadgets [--game <folder>] --out <folder>`                | `Gadgets.glb`: the models of what operators place and throw.    |
| `probe <file.forge>`                                      | Resource types in one archive (for a new game build, see below). |
| `survey [--game <folder>]`                                | Which types name meshes, and which name those.                   |
| `find <id>... [--game <folder>]`                          | Where resources with these ids are, their first bytes (`R6MAPS_BYTES`), and what names them. |

A map is named by its display name (`Border`, `"Calypso Casino"`) or its archive key (`pvp13_border`).

## Output

`<Map>.glb` is ordinary Y-up glTF, built for viewing:

- **Merged.** Everything is merged into 40 m squares, one node per part and square (about 100 to 150 nodes a map,
  instead of tens of thousands).
- **Detail by distance.** Detail drops with distance from the building, which is where the breakable walls and
  hatches are, plus 15 m around them:

| Distance from the building | Clustered to | Left out if smaller than |
| -------------------------- | ------------ | ------------------------ |
| inside                     | 2 cm         | 40 cm (clutter)          |
| up to 35 m                 | 1 m          | 1 m                      |
| up to 120 m                | 2 m          | 3 m                      |
| farther                    | 5 m          | 8 m                      |

From format 18 these cells are finer outside the building where it costs little: a piece at least 6 m large is clustered
to the finest cells, from 5 cm up, that leave it at most 2 triangles for each square metre it lies on, and a piece under
60 cm high (kerbs, steps, paving) to 25 cm. On cells of a metre lawns, kerbs and roads that meet edge to edge came
apart, and dark gaps and stepped outlines showed between them. Overlays whose picture is a mask (one pure colour that
the shader tints) are left out; one lay neon green over Coastline's car park.

- **The game's own surfaces.** Every material used on the map brings its picture, 256 pixels a side, and every object the
  paint the game puts on that material (most walls share a few grey pictures and get their colour from paint). The
  pictures are one block of BC1 data, all of them level by level (256 to 1 pixels), in the buffer view that
  `asset.extras.r6maps.pictures` names (`view`, `count`, `size`, `levels`). Each vertex has `_TEX`: u and v as half
  floats, the picture's layer (65535: none) and the paint in 5, 6 and 5 bits (sRGB; 0.73 leaves a picture as it is, so
  the colour is picture x paint x 2 in linear light). `COLOR_0` is the average colour under that paint, for viewers
  without the pictures and for everything over 35 m from the building; its alpha fades cut-out pictures. Materials
  that lie over a surface (signs, cracks) or are flagged as cut out (leaves, litter, fences) have holes, see-through ones
  go with the windows, and grime is left out (`decalTriangles` in the `.json`). A part whose material has no picture at
  all is not drawn. A holder lists its materials in the order of its
  model's parts; the number each part carries is another order in a fifth of the models. Models come with stand-in materials ("OVERRIDE ME PAPER") that each object swaps for its own;
  r6-maps wears the object's. See `src/skins.rs` and `src/colors.rs`.
- **Compact.** Positions are 16-bit (`KHR_mesh_quantization`, scaled by each node), indices too, so a merged mesh of
  more than 65,535 vertices is several nodes of the same name. A level is about 80 to 130 MB.

Border goes from 6.1M to 3.1M triangles. `--full` writes the old form instead: every
placement is its own node at full detail, and breakables carry their `entity` and `mesh` ids in `extras`.

Node names start with the part:

| Node name                                | Part                                                  |
| ---------------------------------------- | ----------------------------------------------------- |
| `ground`, `structure`                    | Faces split by their normal: walkable or not.         |
| `plate boards ground` | Flat surfaces the game makes as it plays: breakable floors, carpets, ceilings. |
| `sheet structure` | Upright ones: low walls beside stairs, skirting, plaster past its panel of studs. |
| `decor ground`, `decor structure` | Posters, signs and boards stuck flat on a soft wall: thin upright fixed parts at least 30 cm wide inside its bounds. They are not breakable and would hide its holes. |
| `breakable:<shape>` (followed by ` ground` or ` structure`) | Breakables by shape: `wall`, `railing`, `hatch`, `floor`, `window`, `decor`, `stairs`, `object`. |

A breakable's shape comes from its bounds and its pieces:

- a wall is at least 1.5 m across and 2 m tall; a `railing` (banister) is one whose pieces' feet climb steadily
  along it, or a thin waist-high object over 1.2 m long made of 6 or more balusters;
- a `hatch` is the game's one hatch object, 2.17 m square and 0.44 m deep; a `floor` is flat, over 2.4 m across, and
  lies flush with the floor around it (within 15 cm of its top, just outside at least two of its edges). Smaller flat
  breakables are objects: rugs, table tops, display cases;
- glass is a pane under 8 cm thick, upright or flat with nothing right under it (like a skylight); a flat pane
  lying on something is a rug (an object);
- `decor` is an upright pane hung on a wall's face: a static part covers it from 0 to 12 cm behind, and no part
  holds it inside its own thickness, as a wall holds a window (paintings, posters, mirrors, screens);
- `stairs` are objects over 1.5 m long and high whose pieces climb along them;
- the rest are objects.

Floors, carpets, ceilings and low walls that break have no mesh: the game makes them as it plays from a flat pattern
of triangles, with its picture and paint, that the archives do hold (`src/plaster.rs`). From format 16 r6-maps draws
those patterns themselves; before, it guessed the boards from the joists under them and missed many. The untextured
plates under floors are not drawn. `asset.extras.r6maps.sheets` lists the patterns' ids, which replays name when they
are cut, with the way each faces.

From format 17 signs, cracks, paint and moss that only lie over a surface are left out, for a simpler look. An upright one
with nothing behind it is a part of its object and is drawn in one solid colour. One shader mixes two pictures for outdoor ground and worn
walls, and also for stains: a part with another surface right behind it is a stain and is left out. Level overlays whose
picture the game does not flag as cut out are the ground itself where nothing lies under them (Oregon's yard).

Other untextured parts are left out of the level (`skippedUntextured` in the `.json`): they are boxes in windows and
doorways, such as blockers and sound or light volumes, that the game does not draw either and that would cover
the openings. Hulls the game does not draw are left out too (`skippedHulls`): huge shapes of big faces that
reach far over the building and stand steep faces in its rooms. Fortress places one 140 m hull 59 times around
the fort; no other map has one.

About a quarter of a map's furniture is placed as objects made of whole entities (kind `BF72B398`: a desk, its drawers
and what stands on it). From format 17 r6-maps places their parts too. What every game mode adds stands in a level at
once: Secure Area's containers are left out, and `asset.extras.r6maps.bombs` lists where the bombs stand (x, y, z and
heading in radians), two for each site.

From format 19 every gas pipe and fire extinguisher (one model of each on all maps) is a part of its own,
`breakable:object:<entity>`, with all its small pieces. Replays name the entity when it bursts (r6-dissect's `mapStates`,
state 0), so a viewer can take the part away then. A pipe's lowest 30 cm, which stay, are ordinary furniture.

`Gadgets.glb` has one node for each model, in colours without pictures, in the object's own frame. Its
`asset.extras.items` gives the node of each item id, which is the `asset` a replay names; `00000000` is the bomb.

Trees and tall hedges (2.5 m and over) are named `foliage` (`trees` in the `.json` counts them): a floor plan leaves
their canopies out, and the 3D view draws them as before. The game names no trees, so r6-maps tells them by shape:
leaves are at least 100 small separate cards, most of them turned away from every axis, filling one blob at least
1.5 m every way. Built things line up with the axes, and scattered debris, decals, wall ivy and mats of grass do not
fill a blob. 17 maps have trees by this rule; Villa's cypresses and umbrella pines and Clubhouse's oaks among them.

The game makes the plaster of soft walls and the boards of breakable floors procedurally, so the level holds only
their studs and joists. The bounds of every wall, floor and glass panel are in the glTF's
`asset.extras.r6maps.panels` (`entity`, `shape`, `min`, `max`, in the replays' frame), so a viewer can draw their
faces; `objects` lists the ids of breakable furniture and decor.

A soft wall's plaster is often taller than its panel of studs (3.5 to 4 m over 3 m, up to the ceiling). From format 14
a wall panel also has `plaster` (its lowest and highest point) and `faces` (the ids of its plaster faces, which replays
name as the objects that shots cut); see `src/plaster.rs`.

From format 15 wall, floor and hatch panels have `sides`: what their two faces wear (`layer`, `paint`, `color`, `repeats`
per metre), a wall's towards the lower and the higher coordinate, a floor's below and above; null where unknown.

`asset.extras.r6maps.inputs` holds the game's destruction inputs by id: what a bullet, pellet, grenade or charge
breaks with (`strength` on three axes), its size (`radius`, or a `box` of half sizes with an `offset` from the cut,
both along the cut's axes), a second, outer shape that is not understood yet (`outerBox`, `outerRadius`), for
bullets how far around the hit fragments break (`fragments`), and how the hole breaks: the most and fewest chunks
(`chunks`, `minChunks`) and their smallest and largest size in metres (`pieces`). Replays name the input of every
cut by this id (r6-dissect's `cuts`), so the r6replay viewer sizes each cut as the game does. The layout is in
`src/destruction.rs`.

`asset.extras.r6maps.format` (now 19) changes when the output changes in a way that needs a rebuild.

To return to the replays' frame (metres, Z up), rotate by +90ﾂｰ about X: the viewer does this.

`<Map>.json` lists the map, its archive, its world id (the replays' map id), counts, and for each breakable its
entity, group, shape, piece count and bounds (`min`, `max` in the replays' frame).

## As a library

The r6replay desktop app uses the crate directly:

```rust
let game = r6_maps::install::find().into_iter().next().expect("no install").path;
let paths = r6_maps::index::select(&game)?;
let lib = r6_maps::index::Library::build(&paths, &|msg| eprintln!("{msg}"))?;
let info = r6_maps::export::build(&lib, "pvp13_border", out_dir, true)?;
```

## When a game update breaks it

Builds differ in the type ids of every resource type except meshes. If `build` reports 0 placements, find the
new ids by the files' structure:

1. `R6MAPS_MATRIX=1 r6-maps probe <map archive>`: the type with a transform at +16 in thousands of resources is
   the **entity**.
2. `r6-maps survey`: the type that names the most meshes is the **wrapper**. The other type that names meshes,
   and that entities name, is the **group**.
3. `R6MAPS_REFS=<wrapper> r6-maps probe <map archive>`: the type that wrappers name is the **material**, and
   `R6MAPS_REFS=<material>` gives the **texture**.
4. The **world** is the type of the resource whose id equals a replay's map id (r6-dissect's `map.id`).

Add the new ids to `ALIASES` in `src/index.rs`. [docs/heat3d-review.md](docs/heat3d-review.md) explains how
the levels are read.

## Credit

The file layouts follow [3DHeat-Ext-R6](https://github.com/Holdi601/3DHeat-Ext-R6) by Holdi601 (MIT).
[docs/heat3d-review.md](docs/heat3d-review.md) is our review of it. Decompression uses
[oozextract](https://github.com/lvlvllvlvllvlvl/oozextract) (MIT). Details in [NOTICE.md](NOTICE.md).

## License

[GNU AGPL v3 or later](LICENSE), from version 0.3 on; earlier versions were released under MIT. Rainbow Six Siege is a trademark of Ubisoft. This project is not affiliated with or endorsed by Ubisoft.
