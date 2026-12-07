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

## Step 2: stock recording (not started)

`rw-runner` has no audio capture. It starts the game muted three ways (`s_init_master_mute`, master volume 0, and the
Windows mute for the process), by owner rule of 2026-12-04, so there is nothing to record. Until that is settled the
only stock reference is what `docs/sound-levels.md` used: the bank events rendered by our own reader.

## Added on 2026-12-06

Reverse beeper, trailer couple (clunk and cables) and uncouple, from `effects.bank` by sample name
(`truck_synth.rs`, `RealSamples`). The game thread now also gives the sound whether a trailer is coupled.

Checked: `ots play --job 9 --script --hidden --mute --vsync --sound-wav FILE` at Barstow ended Delivered, PLAY PASS
and SOUND PASS; the log lists all four new samples as found, 60 one-shots from real samples, none synthesized.

Not checked: the run backs in and uncouples after the 130 s the WAV keeps, so the beeper and the uncouple clunk are
not in the recording, and the one-shot count does not say which sounds played. Nobody listened. The levels are
ours (peak 0.5 like the other one-shots, 0.35 to 0.45 of that inside the cab), not read from the events' volumes
and distances. The job started with the trailer already coupled, so the couple sound did not occur in this run.
