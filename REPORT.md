# Report: Sound levels (`gemini/sound`)

- **Branch**: `gemini/sound`
- **Docs**: `docs/sound-levels.md`, `docs/research/README.md`, `docs/process.md`

## Defects and gaps (first)

1. **No live unmuted stock recording**: `AGENTS.md` requires ATS launches through `rw-runner`, which forces muted audio (`s_master_volume=0`, `s_init_master_mute=1`, Windows per-process mute), and no unmuted stock WAV exists on disk. Levels were compared against the authored ATS FMOD banks (`kenworth_w900.bank`, `tires.bank`, `noise.bank`, `master.bank` + `def/game_data.sii` `interior_sound_volume=0.25`); `--stock-30 <wav>` and `--stock-60 <wav>` in `crates/wts-audio/examples/level_compare.rs` remain unrun until an unmuted recording exists.
2. **`--sound events` fails 2 of 5 pitch windows**: over a 60 s Barstow drive (`ots play --sound events --sound-wav`), `EventTruck` hit `0` clipped samples (`peak 0.980`, `RMS -13.3 dBFS`), `0` gaps, `0` underruns, and `PLAY PASS`, but failed `SOUND PASS` at `17.9 s` (`66.01 vs 63.25 Hz`) and `41.8 s` (`66.45 vs 60.75 Hz`) from the open FMOD auto-pitch question in `docs/audio-bank-format.md`. Default remains `synth`.
3. **Engine spectral tilt**: `SynthTruck` matches broadband engine RMS within `-1.2 .. +0.2 dB` (after fixing the `-8.9 .. -10.2 dB` deficit) but rolls off faster above 500 Hz (`-30.9 / -39.0 dB` vs bank `-24.7 / -25.4 dB` at 30 mph exterior).
4. **Listening check & rain/skid modulation**: not listened to on speakers (`--mute`), and wet-road `tires.bank` / `aero_wnd` gusts were not tested.

## What works

- **`master.bank` bus inspection (`crates/wts-audio/src/fev.rs`)**: added `Bank::bus_by_name`, `Bank::bus_chain_db`, `Bank::bus_gains` (`bus_chain_sums_parent_volumes` test passes). Confirmed `bus:/outside/exterior/{truck_engine,truck_exhaust,truck_turbo,truck_noise}` and `bus:/cabin/interior` all carry `+0.0 dB` chain; `def/game_data.sii` supplies `interior_sound_volume=0.25` (`-12.04 dB`).
- **FMOD event truck & async CLI toggle (`crates/wts-audio/src/truck_events.rs`, `session.rs`)**: `EventTruck` plays `engine`, `exhaust`, `turbo`, `tires/{asphalt,gravel,grass,rumble}`, `aero_noise`, and shared `OneShots` with zero per-frame allocations; `--sound synth|events` starts immediately on `SynthTruck` and hot-swaps via `SwitchTruck` once `"sound-load"` finishes decoding (`171 ms` in the Barstow run, zero main-thread blocking).
- **Calibrated `SynthTruck` levels (`crates/wts-audio/src/truck_synth.rs`)**:
  - 30 mph exterior (Synth vs Bank): engine `-11.5` vs `-11.7 dBFS` (`+0.2 dB`, was `-8.9 dB`), tire `-36.0` vs `-35.9` (`-0.1 dB`), wind `-37.4` vs `-37.5` (`+0.0 dB`, was `-11.2 dB`), mix `-11.4` vs `-11.7` (`+0.2 dB`, was `-8.8 dB`).
  - 30 mph cab: engine `-22.5` vs `-23.5` (`+1.0 dB`), tire `-48.3` vs `-48.0` (`-0.3 dB`), wind `-49.8` vs `-49.5` (`-0.3 dB`, was `-7.1 dB`), mix `-22.5` vs `-23.5` (`+1.0 dB`).
  - 60 mph exterior: engine `-10.3` vs `-9.1` (`-1.1 dB`, was `-10.2 dB`), tire `-33.0` vs `-33.0` (`+0.0 dB`), wind `-32.0` vs `-32.0` (`+0.0 dB`, was `-4.6 dB`), mix `-10.2` vs `-9.2` (`-1.0 dB`, was `-9.9 dB`).
  - 60 mph cab: engine `-21.4` vs `-20.1` (`-1.2 dB`), tire `-45.2` vs `-45.2` (`-0.1 dB`), wind `-44.4` vs `-44.4` (`+0.1 dB`), mix `-21.3` vs `-20.1` (`-1.2 dB`).
- **Verification**:
  - `cargo test --release -p wts-audio`: 26 passed across `lib` (3), `fev_fixture` (9), `mixer_math` (10), `no_alloc` (1), `queue` (2), `truck_sound` (1), plus 1 doctest; 0 failed.
  - `cargo check --workspace --all-targets`: clean (0 errors).
  - `just drive-check "--sound-wav A:/dev/wts-parity/gemini-sound/after-play-synth.wav"`: `SOUND PASS` (`-11.7 dBFS` RMS, peak `0.847`, `0` clipped, `0` gaps, 5/5 pitch ok) and `PLAY PASS` (`frame time mean 2.02 ms`, `median 1.94`, `0` missing).

## What was not checked

- Live stock ATS WAV recordings at 30 / 60 mph (`--stock-30`, `--stock-60`).
- ETS2 sound banks (`ets2`) or wet/gravel/grass/rumble steady comparisons in `level_compare`.
- Perceptible hardware speaker audition (all runs used `--mute`).

## Output WAVs (outside the repo)

- `A:/dev/wts-parity/gemini-sound/before-{30mph,60mph}-{ext,cab}-{synth,events}.wav`
- `A:/dev/wts-parity/gemini-sound/after-{30mph,60mph}-{ext,cab}-{synth,events}.wav`
- `A:/dev/wts-parity/gemini-sound/after-play-synth.wav`
- `A:/dev/wts-parity/gemini-sound/after-play-events.wav`
