# Play state save and load

`ots play --save <file>` and `--load <file>` serialize and restore the player's truck, optional trailer, drivetrain/engine resume state, clock, weather, active cargo job & destination, headlights, and camera view in JSON (typically under `run/`). Pressing `F6` during play triggers a non-blocking background quick-save (written to `--save <file>`, or `run/quicksave.json` when omitted); passing `--save <file>` also writes once cleanly on exit.

## Implementation

- Module: [`crates/wts-app/src/save.rs`](../crates/wts-app/src/save.rs) defines `SaveState` (`SAVE_VERSION = 2`, backwards-compatible with v1 files via `serde(default)`), `TruckSave`, `TrailerSave`, `ClockSave`, `JobSave`, `DestinationSave`, `SaveHook`, `snapshot`, `heading_from_orientation`, `load_file`, and `write_atomic` (temp-file + rename).
- Physics resume: [`crates/wts-drive/src/truck.rs`](../crates/wts-drive/src/truck.rs) defines `ResumeState`, `Truck::resume_state`, and `Truck::restore` (restoring orientation, linear & angular velocity, rolling wheel spin `omega = v_fwd / radius`, `gear`, `range` `D`/`N`/`R`, engine `rpm` and `stalled` state, clutch/gearbox shaft sync `w_c`/`w_cf`, `brake_temp`, and `steer`); [`crates/wts-drive/src/trailer.rs`](../crates/wts-drive/src/trailer.rs) initializes trailer wheel `omega` to rolling speed on coupled attach.
- Shared hooks: [`crates/wts-input/src/lib.rs`](../crates/wts-input/src/lib.rs) (`InputMapper::set_parking_brake`), [`crates/wts-app/src/hud.rs`](../crates/wts-app/src/hud.rs) (`F6 save` on line 4 of the top-left help strip), [`crates/wts-app/src/weather.rs`](../crates/wts-app/src/weather.rs) (`Weather::take_with_default`, `mode_name`), [`crates/wts-app/src/freight.rs`](../crates/wts-app/src/freight.rs) (`Args::from_save`, `Job::save_info`, `Job::restore_from_save`), [`crates/wts-app/src/daynight.rs`](../crates/wts-app/src/daynight.rs) (`set_clock`, `rate`), [`crates/wts-app/src/trailer_model.rs`](../crates/wts-app/src/trailer_model.rs) (`Hitch::set_saved`), and [`crates/wts-app/src/play.rs`](../crates/wts-app/src/play.rs) (`save hook`).
- Frame budget: steady frames allocate nothing and do zero disk I/O (`SimBox.resume` copies the `Copy` `ResumeState`); `F6` quick-saves spawn a detached `"play-save"` thread.

## Saved fields and limits

- Truck: `name`, `position`, `orientation`, `heading`, `velocity`, `angular_velocity`, `gear`, `range` (`"D"` | `"N"` | `"R"`), `rpm`, `engine_running`, `brake_temp`, `steer`, `parking_brake`, `odometer_m`. On load, `spawn.y` is adjusted only when missing terrain by more than 2 m; `ResumeState` is applied on initial spawn (and consumed once so pressing `R` resets cleanly to a fresh truck).
- Trailer: `cargo_kg`, `coupled`, `position`, `orientation`. Coupled saves re-attach behind the tractor with rolling wheel spin; uncoupled saves restore the parked world pose.
- Environment, job & view: `map`, `clock` (`hours`, `rate`), `weather` (`"clear"` | `"rain"`), `job` (`city`, `seed`, `offer`, `stage`, `driven_m`), `destination` (`name`, `city`, `company`, `position`), `headlights`, `view` (`"chase"` or `"interior"`). Loading a save with an active non-delivered job restores the job cargo/trailer and triggers an async route search from the saved truck position without overriding CLI `--job` or `--weather` if explicitly passed.
- Known limits: `--load` assumes the matching game/map is launched; AI traffic is not serialized.

## Verification

- Unit tests:
  - `cargo test --release -p wts-drive`: `5 passed; 0 failed` (including `truck::tests::resume_keeps_speed_gear_and_engine_state` verifying mid-drive speed, gear, running RPM, and `stalled` engine restore).
  - `cargo test --release -p wts-app save`: `4 passed; 0 failed` (`round_trip_with_coupled_and_uncoupled_trailer` v2 fields, `loads_v1_save_with_defaults`, `heading_matches_yaw_convention`, `rejects_missing_or_wrong_version_save`).
- `cargo check --workspace --all-targets`: clean (0 warnings in touched crates).
- Gate check (`just drive-check "--vsync"`): `PLAY PASS` (`60.0 s, 8624 frames`, `0` missing sectors, `0` missing models, `0` missing textures, `0` missing materials).
- End-to-end live save/load round-trip (`ots play`):
  - Run 1 (`--job 9 --weather rain --script --seconds 25 --save run/saves2-mid.json --hidden --mute --vsync`): drove `104 m` on flatbed job 9 (Bitumen to American Lines) in rain, wrote v2 `run/saves2-mid.json` (`14.5 mph`, `gear 9`, `1283 rpm`, `engine_running: true`, `weather: "rain"`, `job 9`, `destination: "American Lines"`).
  - Run 2 (`--load run/saves2-mid.json --script --seconds 5 --shots run/saves2-loaded --hidden --mute --vsync` with no `--job`, `--weather`, or `--trailer` flags): restored `weather: rain`, `job 9` flatbed trailer, spawned at exact saved pose `-95870.4, 26.9, 13218.2`, resumed at `t 0.1 s` at exact `14.5 mph`, `gear 9`, `1283 rpm`, re-routed from the mid-route lane (`0.1 ms`), accelerated smoothly to `23.6 mph`, `gear 11`, `1474 rpm` (`driven 41 m`, `145 m` total, `0` body contacts, `0` missing assets). Preview inspected: `A:/dev/wts-parity/gemini-saves2/loaded-chase-1280.jpg` (`F6 save` visible on HUD help strip, `18 mph` / `D11`, and `0h 37min 24.0 mi American Lines` on the route advisor).
