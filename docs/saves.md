# Play state save and load

`ots play --save <file>` and `--load <file>` serialize and restore the player's truck, optional trailer, clock, headlights, and camera view in JSON (typically under `run/`). Pressing `F6` during play triggers a non-blocking background quick-save (written to `--save <file>`, or `run/quicksave.json` when omitted); passing `--save <file>` also writes once cleanly on exit.

## Implementation

- Module: [`crates/wts-app/src/save.rs`](../crates/wts-app/src/save.rs) defines `SaveState` (`version = 1`), `TruckSave`, `TrailerSave`, `ClockSave`, `SaveHook`, `snapshot`, `heading_from_orientation`, `load_file`, and `write_atomic` (temp-file + rename).
- Shared hooks: minimal hooks in [`crates/wts-app/src/play.rs`](../crates/wts-app/src/play.rs), [`crates/wts-app/src/daynight.rs`](../crates/wts-app/src/daynight.rs) (`set_clock`, `rate`), and [`crates/wts-app/src/trailer_model.rs`](../crates/wts-app/src/trailer_model.rs) (`Hitch::set_saved`).
- Frame budget: steady frames perform zero allocations and zero disk I/O; `F6` quick-saves spawn a detached `"play-save"` thread so the main loop never waits on the filesystem.

## Saved fields and limits

- Truck: `name`, `position`, `orientation`, `heading`, `velocity`, `gear`, `rpm`, `parking_brake`, `odometer_m`. On load, `spawn.y` is clamped up to at least the loaded road ground (`standing_height`), and heading + position initialize the physics body via `spawn_pose`.
- Trailer: `cargo_kg`, `coupled`, `position`, `orientation`. Coupled saves re-attach behind the restored tractor heading; uncoupled saves restore the parked world pose.
- Environment & view: `map`, `clock` (`hours`, `rate`), `headlights`, `view` (`"chase"` or `"interior"`).
- Known limits: on load, the physics body always starts stationary (`0 mph`, neutral) at the saved pose rather than inheriting linear momentum/gear; odometer, weather, route advisor destination, and AI traffic are not persisted across loads (`map` mismatch fails/warns only if mismatched — `--load` currently assumes the matching install/map is launched, and `F5` remains bound to mini-map zoom so quick-save uses `F6`).

## Verification

- Unit tests: `cargo test --release -p wts-app save` (3 passed: coupled/uncoupled round-trip, `heading_matches_yaw_convention`, and version/missing-file validation).
- Gate check: `just drive-check` (`PLAY PASS`).
- Live round-trip (`ots play`): Run 1 (`--spot barstow --script --seconds 40 --time 18:30 --time-rate 0.1 --trailer --cargo-kg 12000 --headlights --save run/test-save.json`) drove to `-95828.3, 23.8, 12463.3`, heading `-0.558, -0.830`, `Mon 6:30 pm`, lights on, coupled 12,000 kg trailer. Run 2 (`--load run/test-save.json --script --seconds 40 --save run/test-save2.json`) spawned at the exact saved pose (`0.3 m` from lane centre, `18:30`, coupled 12,000 kg trailer, headlights on) and drove on to `-95905.7, 23.7, 12401.9`.
