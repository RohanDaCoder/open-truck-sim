# `ots play`

How the drivable build works, one section per part. Add a section when you add a part.
`ots play --help` lists the flags and keys.

## Sound

Written 2026-12-05. Code: `crates/wts-audio/src/session.rs`, `truck_sound.rs`, `truck_synth.rs`,
`measure.rs`. The hook in `crates/wts-app/src/play.rs` is four marked places ("sound hook").

### What you hear

| Sound | Source today | Follows |
|---|---|---|
| Engine | synthesized: firing-frequency overtones for 6 cylinders (3 firings per turn) | rpm sets the pitch; load fades from a soft loop to a bright one; a lumpy idle layer fades out by 1,100 rev/min |
| Turbo whine | synthesized | estimated boost (load times rpm), with a spool-up lag |
| Exhaust brake | synthesized | `engine_brake` in the state; the simulation does not have one yet, so it stays silent in play |
| Tires | synthesized band noise | speed, surface kind (only asphalt is sent yet) |
| Wind | synthesized low noise | speed squared |
| Gear change | real `gear_air_1..3` from `sound/truck/effects.bank`, else a synthesized clunk | the gear number changing |
| Air release | real `air_brake_1..7` from the same bank, else a synthesized hiss | the brake pedal coming up after 25% or more |
| Parking brake | real `handbrake_1` from the truck's own bank, else synthesized | the parking brake changing |
| Turn signal | real `blinker_on` and `blinker_off` from `sound/truck/interior_blinkers.bank`, else synthesized ticks | `[` and `]` |
| Horn | the first `*horn*` sample of the bank `sound/truck/default/horn_default.soundref` names, else two synthesized notes | H, while held |

- Real samples are read from the player's own install at run time, on a loader thread, and
  picked by sample name only. Nothing from the game is in the repo. The start-up line
  `sound: real samples: ...; synthesized instead: ...` says which were found.
- In the cab (camera key C) every loop is swapped for a low-passed, quieter copy over 0.12 s;
  the blinker gets louder and outside sounds quieter.
- Flags: `--mute`, `--volume X` (0 to 2), `--sound-wav FILE`. Keys: M mute, H horn, `[` and `]`
  turn signals. The four keys are read from the keyboard state inside `wts-audio` while the
  window is in front; they move to `wts-input` actions when it has them.
- The sound goes quiet (40 ms fade) while the window is not in front, and comes back with it.
  A scripted run does not pause.

### Why it does not stutter

- The audio thread is the sound card's own callback thread. It reads a wait-free command
  queue and mixes; it never waits for the game.
- The game thread sends each frame's pitch and level for 13 looping voices. When a frame takes
  a second (a dragged window, a sector load), the loops keep playing at their last values.
- No sound card, or a busy one: one line at start-up, and the game runs silent.
- One update of the truck's sound makes zero heap calls (test `truck_sound` in `wts-audio`).

### Checks without ears

```
ots play --script --hidden --mute --sound-wav out/play/sound.wav
```

- `--sound-wav` feeds the same states to a second, offline mixer and renders each frame's
  play time into memory (up to 130 s). At the end the file is written, read back and measured:
  peak, RMS, clipped samples, gaps (5 ms or more of silence while the engine turned), and the
  strongest low frequency against the firing frequency (rpm / 60 x 3) at five times.
  It prints `SOUND PASS` or `SOUND FAIL`. The file ignores mute, volume and focus.
- The same run prints `sound thread:` lines for the real device: callbacks, mean and worst
  callback time, the longest wait between callbacks, and two underrun counts. WASAPI does not
  report underruns, so they are counted as callbacks that took longer than their buffer plays
  (`overran`) and callbacks that started later than twice the previous buffer plus 5 ms (`late`).
- `--mute` keeps the device open and the audio thread mixing, so the timing is the same as
  with sound on.

### Measured 2026-12-05

`ots play --script --hidden --mute --sound-wav FILE`, Kenworth W900 at Barstow, 60 s, other
sessions using the PC at the same time. It printed `PLAY PASS` and `SOUND PASS`.

| | |
|---|---|
| WAV | 59.58 s at 48,000 Hz, stereo, 16-bit |
| Peak | 0.361 (-8.9 dBFS) |
| RMS | 0.098 (-20.2 dBFS) |
| Clipped samples | 0 |
| Gaps | 0 |
| Largest step between two samples | 0.233 |
| One-shots played | 22, all from real samples (0 synthesized) |
| Real samples found | air release 7, gear change 3, parking brake, turn signal, horn (24 ms on the loader thread) |
| Loops synthesized in | 39 ms at start-up |

| Time (s) | rev/min | moved in the window | firing Hz | heard Hz | error |
|---|---|---|---|---|---|
| 6.0 | 1,208 | 135 | 60.38 | 59.75 | 0.63 |
| 17.9 | 1,323 | 2 | 66.14 | 66.25 | 0.11 |
| 29.8 | 1,461 | 1 | 73.05 | 73.00 | 0.05 |
| 41.7 | 1,330 | 0 | 66.50 | 66.50 | 0.00 |
| 53.6 | 650 | 0 | 32.51 | 32.50 | 0.01 |

The audio thread during the same run (WASAPI shared mode, 48,000 Hz, 480 frames per callback):

| | |
|---|---|
| Callbacks | 6,722 (67.2 s, start-up included) |
| Callback time | mean 47.4 µs, worst 2,394.6 µs (a buffer plays for 10,000 µs) |
| Longest wait between callbacks | 21.96 ms |
| Underruns | 0 overran, 0 late, 0 device errors |
| Game frames | mean 10.50 ms, worst 675.74 ms |

- The worst game frame took 675.74 ms and no callback came late, which is the check that the
  audio thread does not depend on the frame loop.
- The WAV is 0.42 s shorter than the run: a frame counts for at most 0.25 s of sound.
- The synthesized test (`cargo test --release -p wts-audio --test truck_sound`): 0 heap calls
  in 4,800 updates; pitch error 0.00 Hz at all five times; peak 0.401, RMS 0.111.


### What is not done

- The synthesized engine is a stand-in. Nobody has judged it by ear against the game.
- Engine brake, retarder, surface kinds other than asphalt, rain and the air tank's pressure
  have a place in `TruckSoundState` and nothing in `ots play` sets them yet.
- The cab's low-pass is baked into copies of the loops, so its corner moves with the pitch.
  The mixer needs a filter per voice or per bus to do it properly.
- Sounds are not placed in 3D: everything plays centered.
- The real horn sample is looped whole; if it was not made to loop, the seam will click.

A second run after merging main the same day also printed `PLAY PASS` and `SOUND PASS`:
60.01 s, peak 0.345, RMS 0.095, 0 clipped, 0 gaps, pitch errors 0.68 (engine speed moving),
0.08, 0.05, 0.01 and 0.01 Hz; 6,720 callbacks, mean 45.0 µs, worst 575.0 µs, 0 underruns.
