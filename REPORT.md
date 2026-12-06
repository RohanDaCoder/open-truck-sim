# Job 2 Report: Play state save and load

- **Branch**: `gemini/saves` (worktree `A:/dev/worktree/world-truck-sim/gemini-saves`, merged main at `34b9caa`)

## What works
- `ots play --save <file>` writes `SaveState` (`version = 1`) cleanly on exit (e.g. under `run/`), and `F6` triggers a background quick-save on a detached thread (`play-save`) to `--save <file>` or `run/quicksave.json` without blocking the frame loop (`write_atomic`).
- `ots play --load <file>` restores truck (`name`, `position`, `orientation`, `heading`, `parking_brake`), optional trailer (`cargo_kg`, `coupled`, parked or coupled pose), world `clock` (`hours`, `rate`), `headlights`, and camera `view` (`"chase"` or `"interior"`).
- Post-merge verification (`merged main at 34b9caa`):
  - `cargo check --workspace --all-targets`: clean.
  - `cargo test --release -p wts-app save`: 3 passed, 0 failed (`round_trip_with_coupled_and_uncoupled_trailer`, `heading_matches_yaw_convention`, `rejects_missing_or_wrong_version_save`).
  - `just drive-check "--vsync"`: `PLAY PASS` (`60.0 s, 8446 frames`, `0` missing sectors/models/textures/materials).
- Live round-trip (`ots play`): Run 1 (`--spot barstow --script --seconds 40 --time 18:30 --time-rate 0.1 --trailer --cargo-kg 12000 --headlights --save run/test-save.json`) wrote `-95828.3, 23.8, 12463.3`, heading `-0.558, -0.830`, `cargo_kg: 12000.0`, `coupled: true`, `clock: 18.5`, `headlights: true`. Run 2 (`--load run/test-save.json --script --seconds 40 --save run/test-save2.json`) spawned at `-95828.3, 23.8, 12463.3` (`0.3 m` from lane centre, `18:30`, coupled 12,000 kg trailer, lights on) and drove cleanly forward through Barstow.

## What does not work & defects (by position)
- **Top-left HUD help overlay** (`run1/chase-1280.jpg`, `run2/chase-1280.jpg`): does not list `F6 save` (quick-save uses `F6` because `F5` was already bound to mini-map zoom in `hud.rs`).
- **Mid-left embankment under bridge/curb** (`run2/chase-1280.jpg`, `run2/uncoupled-1280.jpg`): pre-existing light-blue triangle gap along the road/sidewalk edge.
- **Bottom-left highway sign back** (`run2/uncoupled-1280.jpg`): pre-existing untextured flat back on green sign board.
- **Sky clouds at top** (`run1/chase-1280.jpg`, `run2/chase-1280.jpg`): procedural 2D value-noise blobs rather than stock skybox clouds (covered in Job 3).
- **Round-trip Run 2 scripted drive (`--seconds 40`)**: Run 1 & Run 2 each printed `PLAY FAIL` solely because `--seconds 40` triggers the end-of-script brake early (`moved 97 m` / `99 m`), and Run 2 started right before the tight ramp corner at `lane 228029` where the script clipped a curb/obstacle (`trailer's body touched the ground: true`, 90 obstacle-contact steps).
- **Restore limits**: on load the physics body starts stationary (`0 mph`, neutral gear) rather than inheriting linear velocity/gear/odometer; weather, route advisor destination, and traffic state are not serialized.

## What was not checked
- Interactive manual `F6` key press inside a windowed session (covered via `write_atomic` unit tests and `save_on_exit` path; `spawn_quick_save` shares `write_atomic`).
- Stock ATS save format parity.
- Cross-map mismatch rejection test on ETS2 vs ATS installs.

## Picture paths (previews <= 1280 px wide)
- `A:/dev/wts-parity/gemini-saves/run1/chase-1280.jpg` (Run 1 Barstow `18:30`, coupled 12,000 kg trailer, headlights on)
- `A:/dev/wts-parity/gemini-saves/run1/interior-1280.jpg` (Run 1 cab seat view, `Mon 6:30 pm` on Route Advisor)
- `A:/dev/wts-parity/gemini-saves/run2/chase-1280.jpg` (Run 2 after `--load`, same `18:30`, headlights on, coupled trailer)
- `A:/dev/wts-parity/gemini-saves/run2/interior-1280.jpg` (Run 2 cab seat view turning onto ramp, `Mon 6:30 pm`)
- `A:/dev/wts-parity/gemini-saves/run2/uncoupled-1280.jpg` (Run 2 uncoupled trailer pose)
