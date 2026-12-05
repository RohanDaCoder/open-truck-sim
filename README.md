# World Truck Sim: source-available truck simulator engine for ATS and ETS2 content

World Truck Sim is a GPU-driven, fully multithreaded truck-driving game engine written in Rust. It plays the maps, models and textures from your own American Truck Simulator (ATS) and Euro Truck Simulator 2 (ETS2) installs, the way OpenMW plays Morrowind.

Keywords: source-available truck simulator, game engine, Vulkan, GPU-driven rendering, American Truck Simulator, ATS, Euro Truck Simulator 2, ETS2, map mod, real-world map, procedural, Rust.

> Not affiliated with, endorsed by or sponsored by SCS Software. Bring your own legal copy of ATS or ETS2. This repository contains no game files, and the engine reads them from your install.

![A screenshot of American Truck Simulator next to the same spot rendered by World Truck Sim](docs/media/game-vs-engine.png)

*Left: American Truck Simulator, screenshot for comparison. Right: World Truck Sim at the same spot and camera. The engine draws roads, ground, trees and buildings from the game's own sector files. It is early: the sky is flat and ground gaps remain.*

## What it does

- Reads the game's archives (HashFS), map sectors, models, materials, textures and definitions straight from your install.
- Builds roads, prefabs, terrain and vegetation around a spot the way the game builds them.
- Renders through Vulkan with GPU culling, indirect draws and mesh shaders where the GPU supports them.
- Runs work on every core with a work-stealing job system. The main thread only schedules.
- Converts game assets into its own GPU-ready cache and re-converts only what changed after a game update.
- Records per-frame timings with built-in Tracy zones, so a benchmark route can fail on a slowdown.

It is a reimplementation, not a recompile or a decompile. No SCS code is copied or translated, and only the file parsers depend on the game.

## Screenshots

![World Truck Sim render of a junction, a road overpass and a few buildings in desert scenery](docs/media/engine-render-junction.png)

*A junction rendered by the engine. White patches on the ground are known gaps where ground geometry is still missing.*

## Status

Early work on milestone M0. Nothing here is playable.

Works today:
- Archive, sector, model, material and texture loading.
- A single-spot render with roads, prefabs, terrain, trees and buildings.
- The job system, the asset cooker, the Vulkan base and Tracy zones.
- A `wts` command line for listing archives, finding cities and roads, and taking headless screenshots and benchmarks.

Does not work yet:
- Sky, lighting, shadows, water and many ground surfaces. Some terrain shows as white holes.
- Driving, trucks, physics, traffic, sound, jobs and any user interface.
- A build that works on a fresh clone. Three crates are still borrowed from the sibling [Roadwright](https://github.com/finalpantasy/roadwright) project by relative path, and are being copied in.

## Features

- Vulkan through `ash`, with no abstraction layer in the hot path.
- Bindless textures and buffers, meshlets and mesh-shader draws.
- Design goal: 64-bit world positions with camera-relative 32-bit rendering, so precision holds far from the origin.
- Cooked asset cache, aiming at automatic levels of detail and BC7 textures.
- Tracy profiling and an in-process frame recorder.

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

Run `wts` with no arguments to see all commands. Cities and coordinates come from `wts cities` and `wts near`. Until the Roadwright crates are copied in, clone Roadwright next to this repository so the relative paths resolve.

## Roadmap

| Milestone | Goal |
|---|---|
| M0 | One stock-map spot renders, checked side by side with the game |
| M1 | Stream the whole ATS map with a free camera, faster than the game |
| M2 | Drive one truck with our own physics |
| M3 | Living world: day and night, sky, weather, lights, traffic, sound |
| M4 | The full game loop: jobs, trailers, economy, saves, UI |
| M5 | Past SCS: ATS, ETS2 and community maps merged, variable scale, editor, photo mode |

Each milestone has a check that does not rely on opinion. The full plan and the performance rules are in [docs/goal.md](docs/goal.md).

## Contributing

The project follows a clean-room rule: no decompiled code, no pseudo-code from decompilers, and no addresses or byte patterns from the game executables. File formats come from public sources. Read [AGENTS.md](AGENTS.md) before you send a change. Every tool in the repo is Rust.

## License

License: [PolyForm Noncommercial 1.0.0](LICENSE). You may use, change and share it for noncommercial purposes, as long as you keep the Required Notice that links back to this repo. Selling it, or anything built from it, is reserved for the author.

## Support

If you want to see this engine reach M5, you can support its development.

[![Support on Ko-fi](https://img.shields.io/badge/Ko--fi-Support%20World%20Truck%20Sim-FF5E5B?logo=ko-fi&logoColor=white)](https://ko-fi.com/finalpantasy)
[![Follow on X](https://img.shields.io/badge/X-Follow-000000?logo=x&logoColor=white)](https://x.com/final_pantasy)

All game content and both game trademarks belong to SCS Software.
