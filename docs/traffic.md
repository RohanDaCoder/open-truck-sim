# Traffic lights and AI traffic (`ots play --traffic`)

Status 2026-12-05: first version. Traffic lights run their cycles and show the lit lamp. A pool of
the game's own AI cars and trucks follows lanes near the player. Nothing here has been measured
against the stock game yet; the section "No stock comparison" lists what that leaves open.

Code: `crates/wts-traffic` (data and simulation, no drawing), `crates/wts-app/src/traffic.rs`
(models, drawing, pictures), `crates/wts-render/src/movers.rs` (a second set of moving instances),
seven marked hook lines in `crates/wts-app/src/play.rs`.

## How to run

```
ots play --spot barstow --script --hidden --mute --traffic --shots DIR
wts-traffic signals --at X,Z [--radius M]     signals near a spot: program, head model, lenses, guarded lanes
wts-traffic vehicles                          the AI vehicle definitions
wts-traffic run --at X,Y,Z [--seconds S]      the simulation without a picture: counts and time per step
```

A scripted run with `--traffic` saves four more pictures when it finds vehicles standing in a row at
a red light: `traffic-red.png`, `traffic-red-head.png`, and the same two views once the row drives
(`traffic-green.png`, `traffic-green-head.png`). They use their own camera for three frames; the
truck's camera and streaming are not touched.

## What is read from the game

All of it is read from the player's install at run time. Format sources: SCS modding wiki (map
format, prefab descriptor, unit files), ConverterPIX and ts-map for the descriptor layout.

| Data | File | Used for |
|---|---|---|
| Signal positions, ids, four intervals, cycle delay, profile token | prefab descriptor (`.ppd`), semaphore records | where the heads are, fallback timing |
| Signal programs | `def/world/semaphore_profile*.sii` (`tr_semaphore_profile`: `interval[]`, `cycle[]`, `model[]`, `type[]`, `inherited`) | green, yellow, red, red-yellow seconds and the cycle offset |
| Which lane a signal guards | lane graph (`wts-nav`), `Edge::semaphore` | stop points |
| Head model and its lamp piece | `/model/sign/traffic_light/*.pmd`, material effect containing `lamp` | lens positions, direction and size |
| AI vehicles | `def/vehicle/traffic_storage_car.sii`, `traffic_storage_truck.*.sii`, the accessory files they name | chassis and wheel models, variant, look, paint colours, `max_speed` |
| `stop` rule | `def/world/traffic_rules.sii` | seconds to stand and standing speed at stop lines |
| Speed limits | lane graph (`speed_kph`, `truck_kph`) | cruise speed |

Two findings that correct earlier notes:

- The number a prefab lane carries for its signal is the signal's **id**, not its index in the
  descriptor's semaphore table. A lane at the Barstow T-junction names 9 in a table of 8.
- The sii reader drops array indices, so a count line such as `cycle: 20` shows up as an extra first
  value. `signals.rs` skips it; `WorldDefs::semaphore_pmd` does not (see follow-ups).

## Signals

- A signal's program is the profile's four intervals. If the profile gives none, the descriptor
  record's intervals are used.
- Phase: `(t + cycle) mod total`, with every junction starting at world time 0. This is the only sign
  for which the crossing directions of profile `base_left3` (Barstow, 68 s cycle) are never green
  together.
- The lit lamp is a disc in a glowing material (`MAT_LAMP`: drawn in its colour as it is, with no
  sun, shadow, fog or tone curve), placed 2 cm in front of the foremost point of the head's own lens.
- Lenses are found from the head model: connected groups of the lamp piece, taken as columns of
  three, coloured red, yellow, green from the top. Groups that are not a column of three are left
  dark and counted (`odd_groups`).
- Signals are read 2,500 m around the player. A background job reads a new set once the player is
  1,500 m from the centre of the current one.

## Vehicles

- Pool of 32 slots; 24 are kept on the road. A slot has one fixed model and paint colour: 8 car
  models spread over the car list, and every fifth slot one of 2 trucks (tractor only).
- Spawn on a lane of the drivable network 150 to 450 m from the player (40 m during the first two
  seconds so a run starts populated), never within 25 m of another vehicle. Taken out beyond 500 m,
  at a dead end, or after standing 150 s.
- Each vehicle plans six lane segments ahead and takes a random continuation at junctions. No lane
  changes, no overtaking, no reaction to a collision.
- Speed: the lane's limit (truck limit for trucks), the vehicle's `max_speed`, and a bend limit of
  2.0 m/s² sideways.
- Following: the Intelligent Driver Model with a 2.5 m standing gap, 1.5 s headway, 2.5 m/s²
  comfortable braking and 8 m/s² at most. The obstacle ahead is the nearest of: a vehicle on the
  planned path, a vehicle about to merge into it, the player's truck inside a 2.2 m corridor, a
  signal showing red or yellow (stop point 1 m before the guarded curve starts), a `stop` rule not
  yet served, and a dead end.
- Height comes from the lane's centre line, not from the ground mesh.

## Threads and memory

- The step runs as one job at a time (`traffic step`, frame-critical class), 30 steps per second,
  at most four steps per job. The frame hands the player's state over and reads the two latest
  pose sets under one short lock, then draws between them.
- No allocation per step or per frame in our code. Starting a job boxes its closure, as every job
  in `wts-jobs` does (30 per second).
- Tracy zones: `traffic job`, `traffic step`, `traffic candidates`, `traffic frame`, `traffic signals build`.

## Measured (Barstow, 60 s scripted run, 2026-12-05)

| What | Value |
|---|---|
| Result | `PLAY PASS` with and without `--traffic` |
| Vehicles | 24 at once (pool 32); 64 spawned, 40 taken out as far, 0 stuck |
| Most standing at a signal | 7 |
| Smallest bumper gap | 2.43 m; 0.21 m in a later run at 14 fps under load (no overlap; which pair it was is not known) |
| Step time | 1,799 steps, 39 µs mean per step; slowest job 231 µs (1,310 µs in an earlier run under load) |
| Headless, 180 s | 5,400 steps, 14.8 µs mean, 86.9 µs worst |
| Signals | 137 with 357 lenses in 2,500 m, read in 0.02 s |
| Start-up | 10 vehicle models, 22 meshes, 84 materials, 41 textures (12 MiB), read and cooked in 0.09 s |
| Truck without `--traffic` | same as before: top speed 21.7 mph, 169 m from the start |

Frame time with traffic was not measured. Two runs minutes apart gave 12.1 ms (no traffic) and
2.7 ms (traffic) because other workers were using the GPU; it needs a pair of runs with the GPU free.

## Visible defects (pictures of the 60 s run)

`traffic-red.png` and `traffic-green.png` (view along the queue):

1. Lower left and middle distance: large flat light-blue areas where ground is missing. They are in
   the world without traffic too.
2. Centre: the stopped truck and the left car stand with their noses on or just past the stop line.
   The stop point is taken from where the junction's curve starts, not from the painted line.
3. Centre right: a white Jeep stands across the nose of the blue truck while it turns right. Bodies
   are points on a path, so a turning car's tail swings through the lane behind it.
4. Centre: only two lanes with two vehicles each; a "row" is short because 24 vehicles are spread
   over 450 m.
5. The blue truck is a tractor without a trailer.
6. Far heads, centre and right: the lit lamps are a few pixels wide at 60 m and have no halo.

`traffic-red-head.png` and `traffic-green-head.png` (head close-up): the lit lamp is a flat,
evenly coloured disc; the stock lamp has a lens pattern and a bloom.

`chase.png`:

7. Left of the truck: the silver car's windows are flat black, with no see-through and no reflection.
8. Lower left corner: a beige car is cut by the camera; it drives through the space behind the
   player's truck with no reaction (no collisions).
9. Upper left head (left-turn signal): the red disc covers part of the arrow-shaped lens; arrow
   lenses are lit as full discs.
10. The player's truck crosses on red: the autopilot does not read signals.

Not seen in these pictures but known: vehicles appear and vanish in view (no fade, no check of the
camera's direction), wheels do not steer, no brake or turn lamps, no shadows were checked at night.

## No stock comparison

None of these has a stock measurement; all are our own choices:

- signal phase (which sign the `cycle` offset takes) and the common start time of all junctions;
- lens colour by position in the head (top red, bottom green), and arrow heads;
- the stop point at a signal and at a stop line;
- acceleration, braking, headway and standing gap of AI vehicles (IDM numbers above);
- bend speed;
- spawn and despawn distances, density, the mix of models and the choice of colour;
- route choice at junctions (uniform random here);
- right of way where no signal guards a lane (not modelled: only "do not merge into a vehicle");
- behaviour toward the player (follows it as any vehicle, never honks or steers around).

How to measure them: `rw-runner` with the stock game at the Barstow T-junction, telemetry of the
player parked beside the junction, and a video of one full cycle for the signal timing.

## Follow-ups

- `WorldDefs::semaphore_pmd` picks `model[id]` and is off by one for profiles that carry a
  `model: N` count line. Fixing it changes cooked sectors, so the sector cache must be dropped.
- Profile `model_offset[]` is ignored.
- AI vehicles use the plain material reading. The glass, paint and lamp shading that the truck-looks
  work added lives inside `truck_model.rs`; move it to a shared function and use it here.
- AI trucks need trailers; cars need see-through glass and lamps (the truck-looks work has both for
  the player's truck).
- Stop at the painted stop line; give way at unsignalled junctions.
- The new signal set after 1,500 m of driving was not exercised by the 60 s run (the truck moves
  170 m); check it on a longer drive.

## Night run (2026-12-05, after the day/night merge)

`just drive-check "--traffic --trailer --time 23:00 --headlights"` prints `PLAY PASS`: 24 vehicles,
25.7 µs per step, smallest gap 2.48 m. The lit lamps show at night because `MAT_LAMP` (bit 64) skips
the sun, fog and tone curve. `MAT_GLOW` (16) and `MAT_LIGHT` (32) belong to the day/night work.

Defects in the night pictures:

1. `traffic-green-head.png`, centre: the green disc is flat and full bright with no halo, and it
   throws no light on the head's housing, which is black around it.
2. `traffic-red.png`, centre distance: the two red lamps are 4 pixels wide with no bloom; the stock
   game shows a glow many times the lens size at night.
3. `traffic-red.png`, centre: the standing AI vehicles have no head or tail lamps and are close to
   invisible; the player's truck is a dark box too.
4. `traffic-red.png`, upper left mast: the heads seen from behind are black on a black sky.
