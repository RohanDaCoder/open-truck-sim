# Job Report: Weather (`gemini/weather`)

- **Branch:** `gemini/weather` (merged main at `34b9caa`)
- **Worktree:** `A:/dev/worktree/world-truck-sim/gemini-weather`

## What works
- `ots play --weather rain` (and `ots parity --weather rain`) reads `def/climate/default/bad.sii`, `def/game_data.sii` (`rain_cube_strength`, `rain_planar_strength`, `rain_specular_strength`), and `material/environment/rain.tobj` at start-up from the player's install.
- Selects daytime rain variant 8 (`rain_intensity` 0.61, `rain_max_wetness` 0.70 scaled to 0.81), dims directional sun shadows (`shadow_strength` 0.12), switches sky to overcast clouds without a sharp sun disc, darkens upward-facing road/ground/vehicle surfaces with subtle wet sheen, specular highlights, and Fresnel sky reflection, and draws 2,048 world-wrapped falling rain streaks around the camera (`rain.vert`/`rain.frag`).
- Zero per-frame heap allocation; clear default (`--weather clear` or omitted) leaves the clear-weather pass and shaders unchanged.
- Post-merge verification (`merged main at 34b9caa`):
  - `cargo check --workspace --all-targets`: clean (0 errors; 1 pre-existing warning in untouched `wts-lab-ideas`).
  - `cargo test --release -p wts-render`: 16 passed, 0 failed.
  - `just drive-check "--vsync"` (clear default): `PLAY PASS` (`60.0 s, 8579 frames`, `0` missing sectors/models/textures/materials).
- Pre-merge rain checks:
  - `ots play --spot barstow --weather rain --script --hidden --mute`: `PLAY PASS` (day: mean 4.72 ms, GPU 3.355 ms; night 22:00 `--headlights`: mean 5.97 ms, GPU 4.470 ms).
  - `ots parity --only barstow --weather rain --ours-only` against stock `g_set_weather 1 f`: mean dE 18.0, road dE 8.5, terrain dE 11.0, edges missing 7%, +0.82 stops.

## What does not work / Defects by position
1. `A:/dev/wts-parity/gemini-weather/stock/barstow.side.jpg` (x=0.50..1.00, y=0.00..0.15): overcast sky uses procedural value noise with horizontal cloud bands instead of `bad.sii` skybox textures (`sky dE` 16.9).
2. `A:/dev/wts-parity/gemini-weather/stock/barstow.side.jpg` (x=0.78..0.99, y=0.05..0.16; `buildings dE` 20.1): variant 8 brightness leaves bright buildings and gravel +0.82 stops brighter than stock rain.
3. `A:/dev/wts-parity/gemini-weather/stock/barstow.side.jpg` (x=0.50..1.00) & `day-rain-after/chase.jpg`: rain streaks are visible at night over dark wet asphalt (`night-rain-after/chase.jpg` x=0.25..0.45, y=0.60..0.90) and faintly by day, but remain sparser/fainter than stock's streaks over the cab and road (`barstow.game.jpg` x=0.35..0.60, y=0.35..0.65).
4. `A:/dev/wts-parity/gemini-weather/day-rain-after/interior.jpg` (x=0.30..0.95, y=0.10..0.60): no windshield rain droplets (`blobs_rain.mat`) or animated wipers (`wiper_model` skipped by `truck_model.rs`).
5. Unrelated baseline defects visible in frame: black tree-crown cutout holes (`barstow.side.jpg` x=0.50..0.53, y=0.03..0.12) and overexposed white shed under night street lamp (`night-rain-after/chase.jpg` x=0.54..0.64, y=0.34..0.44).

## What was not checked
- Quiet-PC exclusive-GPU frame-time delta (back-to-back 15 s fixed-step pair ran on a shared GPU: clear 4.770 ms vs rain 3.415 ms, dominated by GPU sharing variance).
- Rain in ETS2 or outside Barstow, and wet-road tire friction (physics is owned by another worker).

## Picture paths (outside the repo)
- `A:/dev/wts-parity/gemini-weather/stock/barstow.game.png` / `.jpg`
- `A:/dev/wts-parity/gemini-weather/stock/barstow.side.png` / `.jpg`
- `A:/dev/wts-parity/gemini-weather/day-rain-after/chase.png` / `.jpg`
- `A:/dev/wts-parity/gemini-weather/day-rain-after/interior.png` / `.jpg`
- `A:/dev/wts-parity/gemini-weather/day-rain-after/chase-brake.png`
- `A:/dev/wts-parity/gemini-weather/night-rain-after/chase.png` / `.jpg`
- `A:/dev/wts-parity/gemini-weather/night-rain-after/interior.png` / `.jpg`
- `A:/dev/wts-parity/gemini-weather/night-rain-after/chase-brake.png`
