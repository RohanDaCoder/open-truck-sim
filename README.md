# Open Truck Sim: open-source engine for American Truck Simulator (ATS) and Euro Truck Simulator 2 (ETS2)

Open Truck Sim is a free, open-source truck simulator engine written in Rust. It plays the maps, trucks, models and textures from your own American Truck Simulator (ATS) and Euro Truck Simulator 2 (ETS2) installs on a new GPU-driven, fully multithreaded Vulkan renderer, the way OpenMW plays Morrowind.

> Not affiliated with, endorsed by or sponsored by SCS Software. Bring your own legal copy of ATS or ETS2. This repository contains no game files, and the engine reads them from your install.

![Open Truck Sim rendering a junction in Barstow, California from American Truck Simulator map data: road markings, traffic lights, desert plants and buildings](docs/media/engine-render-barstow.png)

*Barstow, California, drawn by Open Truck Sim from a stock ATS install. Known defects in this picture: traffic light lamps are unlit, two buildings are too pale, and plants are not in the game's exact spots.*

## What is Open Truck Sim?

- **A new engine for ATS and ETS2 content.** It reads the game's archives (HashFS `.scs`), map sectors, models, materials, textures and definitions straight from your install.
- **Built for frame rate.** Vulkan through `ash`, GPU culling, indirect draws, mesh shaders where the GPU supports them, and a work-stealing job system that keeps every CPU core busy.
- **Built for big maps.** 64-bit world positions with camera-relative rendering, sector streaming, and a cooked asset cache that re-converts only what changed after a game update.
- **Built to be changed.** One data bus is planned as the source for exact telemetry, a local API, an MCP server and mods that can replace whole systems.
- **A reimplementation, not a recompile or a decompile.** No SCS code is copied or translated. Only the file parsers depend on the game.

## Status

Milestone M1 (stream the whole ATS map) is in progress. Nothing here is playable yet.

Works today:
- Loading archives, sectors, models, materials and textures from an ATS install.
- Rendering a map area with roads, prefabs, terrain, vegetation, buildings, traffic lights, sun shadows and a cloud sky.
- Cooking every model, material and texture of the ATS base map into a GPU-ready cache.
- The job system, the sector streamer, the benchmark routes and Tracy profiling.
- A `wts` command line for listing archives, finding cities and roads, and taking headless screenshots and benchmarks.

Does not work yet:
- Flying or driving across the streamed map. The streaming pieces exist but are not wired into the app.
- Trucks, physics, traffic, sound, jobs, saves and any user interface.
- ETS2. The readers are shared, but only ATS is tested so far.
- Linux. Development is on Windows 11.

## Roadmap

| Milestone | Goal |
|---|---|
| M0 | One stock-map spot renders, checked side by side with the game (done) |
| M1 | Stream the whole ATS map with a free camera, faster than the game |
| M2 | Drive one truck with our own physics |
| M3 | Living world: day and night, sky, weather, lights, traffic, sound |
| M4 | The full game loop: jobs, trailers, economy, saves, UI, mod loading, two-player sessions |
| M5 | ATS, ETS2 and community maps merged into one world, variable map scale, editor, photo mode |

Each milestone has a check that does not rely on opinion. The full plan and the performance rules are in [docs/goal.md](docs/goal.md).

## Build and run

Requirements:
- Windows 11 and a recent stable Rust toolchain (edition 2024).
- The Vulkan SDK, for `glslc`.
- A GPU with Vulkan 1.3 support.
- Your own copy of American Truck Simulator.

```
cargo build --release -p wts-app
target/release/wts probe --game "C:/path/to/American Truck Simulator"
target/release/wts shot --game "C:/path/to/American Truck Simulator" --at x,y,z --look yaw,pitch --out out/shot.png
```

Run `wts` with no arguments to see all commands. Cities and coordinates come from `wts cities` and `wts near`.

## Questions

**Is this a mod for ATS or ETS2?**
No. It is a separate program that reads the game's files. It does not change your install or your saves.

**Do I need to own American Truck Simulator or Euro Truck Simulator 2?**
Yes. The engine ships no maps, trucks or other game content. It reads them from the copy you bought.

**Will my ATS and ETS2 map mods work?**
That is the goal for M5: stock maps and community map mods loaded into one world. It does not work yet.

**Is there multiplayer, telemetry or an API?**
They are planned and designed in from the start. See the owner's list in [docs/goal.md](docs/goal.md).

**Does it use code from the games?**
No. The project follows a clean-room rule, and file formats come from public sources such as the SCS modding wiki.

**Why are the crates and the binary called `wts`?**
The project was first called World Truck Sim. The crate names stayed.

## Contributing

The project follows a clean-room rule: no decompiled code, no pseudo-code from decompilers, and no addresses or byte patterns from the game executables. Read [AGENTS.md](AGENTS.md) and [CONTRIBUTING.md](CONTRIBUTING.md) before you send a change. Every tool in the repo is Rust.

## License

[GNU GPL version 3](LICENSE), with an extra permission for mods in [COPYRIGHT.md](COPYRIGHT.md). You may use, change and share it. If you release a changed version, you release its source under the same license, so improvements can be merged back here. Mods that only use the mod API can carry any license.

## Support

If you want to see this engine reach M5, you can support its development.

[![Support on Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20Open%20Truck%20Sim-FF5E5B?logo=ko-fi&logoColor=white)](https://ko-fi.com/finalpantasy)
[![Follow on X](https://img.shields.io/badge/X-Follow-000000?logo=x&logoColor=white)](https://x.com/final_pantasy)

American Truck Simulator, Euro Truck Simulator 2 and all game content are trademarks and property of SCS Software.
