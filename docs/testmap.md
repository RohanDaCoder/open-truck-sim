# The test map

One small map that loads in the real game and in `ots` (goal: `docs/goal.md`, "One test map for
both engines"). `wts-testmap` builds it from the player's own install each time. Nothing it
writes goes into git: the map lives under `run/`, which is ignored.

## Build it

```
cargo build --release -p wts-testmap -p wts-app -p wts-baseline -p wts-nav
wts-testmap build --plan loop  --out run/testmap-loop     # the loop map, under 1 s
wts-testmap build --plan block --out run/testmap-block    # step 1: four whole Los Angeles sectors
```

`--game DIR` picks the install, `--src-map usa` the stock map, `--name otstest` the new map's name.
The output folder is a map mod: `map/otstest.mbd`, `map/otstest/sec*.{base,aux,snd,data,desc,layer}`.
Beside the map it writes:

- `testmap.json`: the manifest. Per piece: the stock rectangle and sector files it came from, how
  far it was moved, items kept and cut by kind, and where the loop enters and leaves it. Then the
  start pose, one pose per piece, the loop length and the sectors written.
- `spots.json`: the same poses in the format `ots parity` and `wts-baseline` read.

Other commands: `wts-testmap survey [--top N]` ranks stock sectors by metres of road steeper
than 5 %, and `wts-testmap where X Z` prints how one stock sector's items sit in its square.

## What is in the loop map

Five pieces, each a square cut from the stock ATS map, set down one after another and joined by
109 copied road segments into a closed loop of 8.6 km. Three sector files, 3.6 MB.

| Piece | Stock place | Square | What it covers |
|---|---|---|---|
| `la-city` | Los Angeles centre, sector -26,+4 | 1000 m | dense city, 64 prefabs (junctions, ramps), 378 signs, 3 companies, 2 garages, a fuel pump, 7 service points |
| `desert` | Nevada, sector -21,-2 | 700 m | open desert, 5 roads, terrain and brush |
| `oakland-signs` | Oakland centre, sectors -29,-3 and -29,-2 | 900 m | 255 signs, 37 prefabs (city junctions), 132 trajectory items, a company |
| `forest` | redwoods near Eureka, sector -30,-7 | 700 m | dense forest, 5 prefabs |
| `grade` | sector -24,-16 | 900 m | a climb of 27 m between the loop's way in and way out |

How a piece is cut:

- An item is kept when every node it uses lies inside the square. Items that reach over the edge
  are dropped, and so are the parts of a prefab whose prefab was dropped.
- A road whose neighbour was dropped is an open end. The tool looks for a way through the piece
  from one open end to another over vehicle roads and prefabs, in the direction the roads run.
- Each plan slot lists several places. The tool takes the first place that a plain two-lane road
  crosses (one lane each way, no centre offset), because that lane layout exists in every kind of
  country and the lanes of a joining road then meet the lanes at both ends.
- Joining roads are copies of the road at the way out, laid along a curve with nodes no more
  than 50 m apart. The height eases from one end to the other.

## Run it in `ots`

```
ots shot --map-mod run/testmap-loop --map otstest --cache run/cache-loop --at X,Y,Z --look YAW,PITCH
ots play --map-mod run/testmap-loop --map otstest --cook run/cook-loop --sector-cache run/world-loop \
    --at X,Y,Z --script --route-loop run/testmap-loop/testmap.json [--laps N] --hidden --mute
```

`--map-mod DIR` mounts the folder over the game's archives. `--route-loop` routes pose to pose
through the manifest and back to the first. Use your own cache folders as above: the shared ones
under `A:/dev/cache` belong to the stock map. Set `WTS_NAV_CACHE` to your own folder too; the lane
graph cache is keyed on the map name and the `.mbd` file's time.

Check the lanes without a window (about 1 s):

```
OTS_MOD=run/testmap-loop OTS_MAP=otstest WTS_NAV_CACHE=run/nav WTS_NAV_ANY=1 \
    wts-nav route --from X,Y,Z --to X,Y,Z
```

`WTS_NAV_ANY=1` lets a route start on any lane. Without it `wts-nav` snaps to the largest network
of the map, which here is the street grid inside `la-city` and not the loop.

## Run it in the real game

Through `rw-runner`, queued, muted, with its own home folder:

```
wts-baseline shots --spots run/testmap-loop/spots.json --size 1920x1080 --out run/shots-loop \
    --runner <rw-run.exe> --repo <roadwright> --mod <abs>/run/testmap-loop --run-dir <abs>/run/game-loop \
    --queue "spira-tool heavy -n <name>-game -t 590 --game --"
ots parity --spots run/testmap-loop/spots.json --out run/shots-loop --ours-only \
    --map-mod run/testmap-loop --map otstest
wts-baseline run --spots run/testmap-loop/spots.json ...     # frame times at the same poses
```

The game loads the mod with `rw-run launch --preview otstest --mod DIR --start x,y,z,fx,fz`.

RESULTS

## What it does not cover

- ETS2. The plan cuts only the ATS map `usa`.
- Whole-sector cases: far models, long view distances over many sectors, sector streaming at speed.
  The pieces are 700 to 1000 m squares, so everything beyond their edges is empty.
- Weather, night, and the stock map's traffic density. City and census spots stay as the check
  that the test map is not hiding a case.
- A truck stop as its own piece, and ground changes (dirt, gravel). The `la-city` piece has a fuel
  pump, garages and company yards; nothing was cut for a highway truck stop.
- The two joins at `oakland-signs` link a two-lane road to a one-way street with two lanes. `ots`
  links the lanes by position and routes through; whether the game's traffic crosses those joins
  was not checked.
