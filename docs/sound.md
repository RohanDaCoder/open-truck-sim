# Sound on the Barstow job: stock against ours

Worker `sound-parity`, 2026-12-06. The owner's slice (`docs/slice.md`) is a Barstow job driven by hand. This page lists
what a driver hears in stock on that job, where the game stores it, and whether `ots play` plays it.

Background: `docs/audio.md` (formats, events, the mixer), `docs/audio-bank-format.md` (event data),
`docs/sound-levels.md` (the level calibration against rendered bank events).

## Step 1: what plays (read from the code on 2026-12-06, not listened to)

"Stock source" is the event the game's own files name (`.soundref` files and bank event lists, `docs/audio.md`
section 2). "Ours" is the default `ots play` (`--sound synth`: synthesized loops, real one-shot samples from the
player's banks). `--sound events` plays the engine, exhaust, turbo, tire and wind events from the bank data and is
opt-in until its pitch check passes.

| Sound | Stock source | Ours today | State |
|---|---|---|---|
| Engine start | the truck bank sample `start` (event `engine/engine`, `engine/play` 0 to 1) | real sample when the crank begins (E); the loudest point, where the engine catches, is at 1.0 to 1.1 s of its 4.2 s (`play_sound --envelope 100`); added 12-06, not heard | plays |
| Engine stop | the truck bank sample `stop` | real sample when the engine switches off; added 12-06, not heard | plays |
| Engine idle and load | `engine/engine` and `engine/exhaust`, by `engine/rpm` and `engine/load` | synthesized loops by rpm and load; pitch checked against rpm in every scripted sound run | plays, not the truck's samples |
| Turbo | `engine/turbo` by `turbo` | synthesized, boost estimated from load and rpm (the physics has no turbo) | plays, estimated |
| Engine brake | `engine/engine` by `engine/brake` | nothing: the state field is never set, and there is no engine brake key | missing |
| Retarder | `retarder` by `retarder` | nothing | missing |
| Gear change | `air_gear` (`effects.bank`, samples `gear_air_1..3`) | real samples, on every change of the gear number | plays |
| Air brake release | `air_brake` (`effects.bank`, samples `air_brake_1..7`) | real samples when the brake pedal is let go, louder after a harder press | plays |
| Air dryer purge | `air_cutoff` by `air_pressure` | nothing: air pressure is not simulated (`air_pressure` stays 1) | missing |
| Parking brake | the truck bank's interior stick sample (`handbrake_1` on the W900) | real sample on set and release | plays |
| Tires by speed | `tires.bank`: `asphalt`, `rumble`, `gravel`, `grass` by `<event>/speed`, `skid_speed`, `wetness` | synthesized noise by speed; the surface is never set, so always asphalt; no skid, no wet road | plays, one surface |
| Wind by speed | `noise_aero` by `aero_speed`, `aero_wnd` | synthesized by speed | plays |
| Rain on the cab | `noise_rain` by `rain_int` | nothing, though rain is drawn | missing |
| Indicator tick | `interior_blinkers.bank`: `blinker_on`, `blinker_off` | real samples, on `[` and `]`. No lamps, no stalk, no self-cancel; the keys are read only by the sound | plays, sound only |
| Indicator stalk | the truck bank's `blinker_stick_*` samples | nothing | missing |
| Wipers | `interior_wipers.bank`: `interior/wipers_up`, `interior/wipers_down` (samples `wiper_up`, `wiper_down`), stalk click `interior/stick_wipers` | both strokes as real samples, the out stroke when the sweep leaves its park and the back stroke at the outer edge (added 12-07, not heard; a scripted run with P, E, E went from 22 to 60 real one-shots); the stalk click and the `rain_int` level are not done | plays |
| Horn | `horn_default.soundref` | real sample while H is held (couple and uncouple moved to T) | plays |
| Air horn | `air_horn_default.bank`, event `horn_air/default`, samples `ahorn_w900_start`, `_loop`, `_stop` | N (stock `airhorn=keyboard.n`): the start, the looped note while held, the stop tail; added 12-07, not heard; N held 2 s in a scripted run: 12 to 14 real one-shots (start and stop tail) | plays |
| Reverse beeper | `effects/reverse` (`effects.bank`, sample `reverse`, looped) | real sample, looped while reverse is selected | plays (added 12-06) |
| Trailer couple | `effects/hook_attach` (sample `clunk`), `effects/trailer_cables` (sample `trailer_cables_connecting`) | both real samples when the trailer couples | plays (added 12-06) |
| Trailer uncouple | `effects/hook_detach` (sample `clunk_off`) | real sample when the trailer uncouples | plays (added 12-06) |
| Lift axle | `lift_axle` | nothing; no lift axle | not on this job |
| Cab against outside view | the `cabin_out` parameter and the `cabin` and `outside` buses; windows by `wnd_left`, `wnd_right` | cab copies of the loops with the low-pass baked in, switched by the camera; no windows | plays, coarse |
| Lights, wiper and other switches | interior stick and switch samples in the truck bank | nothing | missing |
| Other traffic | traffic banks, placed in 3D | nothing | missing |
| World ambience | `sound/world/ambients/` banks | nothing | missing |
| Job and interface sounds | the `ui` bus | nothing | missing |

Counted: 27 rows; 13 play in some form, 13 are missing, 1 does not occur on this job. The stock sources for traffic and interface sounds were not looked up in the files yet.

What the game thread gives the sound each frame (`play.rs`, sound hook 4): rpm, throttle, load, speed, gear, shifting,
brake, parking brake, cab or outside. It does not give: engine on or off, engine brake, turbo, air pressure, surface,
indicators, horn, wipers, rain, reverse, coupling. Indicators and horn come from keys the sound session reads itself.

## Step 2: stock recording and comparison (worker sound3, 2026-12-07)

How it was recorded: Roadwright's `rw-capture` branch (process loopback to a silent virtual output, speakers stay at 0)
merged with `ots-control` in a private branch (`sound3-capture`, `A:/dev/roadwright`, not landed), a fresh home under
`run/`, ATS 1.62 at the owner's autosave (a Western Star 49X with a flatbed of tires in a Nevada yard, NOT the W900 that
`ots` plays), whole-run capture (`RW_CAPTURE_AUDIO`), controls by name through `rw-run game press/hold`, press times in
unix ms, capture start in `<wav>.start`. Ours: `ots play --job 9 --hidden --mute --vsync --sound-wav` with `OTS_KEYS` on the
same timeline. Compared with `wav_events` (levels, onset, dominant Hz, four bands), `wav_timeline`, `bank_levels`
(`crates/wts-audio/examples/`).

What the captures gave and did not give:

- Engine idle in the cab (cam 1), stock and ours agree on loudness and disagree on spectrum (table below).
- Engine off and starter: stock plays a 3 s run-down and a 4.5 s start in the cab; ours matches the length (see table).
- Horn, air horn, wipers, indicators, parking brake, couple: NOT captured. With the engine running they are hidden under
  the idle (rms rise 0 to 0.3 dB in the windows), and with the engine off the SDK `horn` and `airhorn` presses and the
  window keys `h` and `n` gave only a 100 ms click (peak -2.4 dBFS), not a horn. In one run the capture stopped
  delivering frames after the `n` key (nothing recorded for the last 65 s). So those rows are bank-data levels only.
- Clock: the capture runs about 1.5 s ahead of the press log (the engine stop edge, assumed instant). Stock onsets are
  good to about 0.3 s after that shift; the table gives onsets from the engine edges only.

| Sound | Stock (capture, cab) | Ours before | Ours now | Bank data (event render) |
|---|---|---|---|---|
| Engine idle, cab: rms dBFS | -25.4 | -25.6 | -25.6 (unchanged) | n/a |
| Engine idle, cab: peak dBFS | -13.3 | -22.3 | unchanged | |
| Engine idle, cab: dominant Hz | 122 (64 also present) | 64 | unchanged | |
| Engine idle, cab: bands <120 / 120-500 / 500-2k / >2k Hz, dB | -30 / -32 / -36 / -36 | -26 / -39 / -50 / -60 | unchanged | `--sound events`: -36 / -45 / -49 / -52 |
| Engine stop: level falls to silence | about 3 s (-29 to -97 dB) | about 3.5 s | same | |
| Engine start, cab: rms over the first 4 s, peak | -39 dB, -27 dB | -- | start sample peak -22.1 dBFS now (computed: bank -10.1 outside, x0.25) | -10.1 dBFS outside |
| Horn, outside / cab peak dBFS | not captured | -17.0 cab, outside about -11 | -5.3 / -17.3 | -5.3 |
| Air horn, outside / cab peak | not captured | -14.7 cab | -0.7 / -12.8 | -0.2 |
| Turn signal tick, cab peak | not captured | -15.1 | -11.9 | -12.0 |
| Parking brake, cab peak | not captured | -12.1 | -9.0 | -9.0 |
| Trailer couple, cab peak | not captured | -22.2 | -19.1 | -6.9 outside, -18.9 cab |
| Horn onset | not captured | 10 ms | 10 ms | event starts at 0 ms |

"Ours before" is the 12-06 build (every one-shot normalized to 0.5 peak times a guessed factor).

### Levels from the bank data (what changed)

Each one-shot is now normalized to the peak the game's own event renders to (`bank_levels`: the event's volume and sample
choice, our mixer), and outside-bus sounds are 0.25 in the cab (`interior_sound_volume`, which the idle-in-cab match above
supports: stock -25.4 against ours -25.6 with that factor). Cabin-bus events (`interior/...`: wipers, turn signal,
parking brake) stay at 1.0 in the cab. Constants and their sources: `peak` in `truck_synth.rs`. Checked: scripted run,
ours reads within 0.5 dB of the bank render for horn, air horn, tick, parking brake and couple (`wav_events`).

Assumptions the data does not settle: which bus each event is on (outside versus cabin, guessed from the path:
`interior/` is cabin), and the distance roll-off (events carry min..max distances, e.g. hook_attach 4..100 m; ours plays
them at the source level with no distance). The wipers, tick and parking brake outside-the-cab factors (0.08, 0.05,
0.3) are still ours.

### RE questions (need a stock rule that the data does not give)

1. What gates the stock horn and air horn (engine on, air pressure, ignition)? The SDK `horn` press played no horn with the engine off.
2. Which bus does each event route to (`IBSB` input bus GUIDs are read but not mapped to bus names), and how does the game apply `cabin_out` to outside events in the cab?
3. 3D: where are the sources (hook, horn, exhaust, wipers) relative to the listener, and which roll-off curve applies between min and max distance?
4. `air_gear` and `air_gear_2` render silent in our reader: which parameter or timeline rule plays them (gear change type, range shift)?
5. Air brake: how does stock choose between `air_brake`, `_2`, `_3` and set the level (pedal travel, air pressure)?
6. Reverse beeper: the `reverse` event renders 0.4 s audible and -20 dBFS; what is the cadence and level the game sets (it loops the sample)?
7. Engine layers: stock idle in the cab has 20 to 24 dB more content above 500 Hz than our synth, and `--sound events` is 9 dB quiet overall. Which layers (exhaust, turbo, interior rattle, ambience) fill that, and with which parameters at idle?
8. Stalk clicks (`stick_blinker`, `stick_wipers`) and the lights switch: which actions trigger them?

Runner notes (Roadwright, not landed): process-loopback capture delivers no frames while the game is silent, so a long
silence shortens the file; use the press log and the engine edges to line it up.

## Added on 2026-12-06

Reverse beeper, trailer couple (clunk and cables) and uncouple, from `effects.bank` by sample name
(`truck_synth.rs`, `RealSamples`). The game thread now also gives the sound whether a trailer is coupled.

Checked: `ots play --job 9 --script --hidden --mute --vsync --sound-wav FILE` at Barstow ended Delivered, PLAY PASS
and SOUND PASS; the log lists all four new samples as found, 60 one-shots from real samples, none synthesized.

Not checked: the run backs in and uncouples after the 130 s the WAV keeps, so the beeper and the uncouple clunk are
not in the recording, and the one-shot count does not say which sounds played. Nobody listened. The levels are
ours (peak 0.5 like the other one-shots, 0.35 to 0.45 of that inside the cab), not read from the events' volumes
and distances. The job started with the trailer already coupled, so the couple sound did not occur in this run.
