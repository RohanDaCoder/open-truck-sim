# Cargo jobs: the first loop

`ots jobs --city NAME` lists a city's offers as text. `ots play --job N` takes one: the truck
starts at the source company with a loaded trailer, the route shows on the route advisor and
both maps, and the job ends when the trailer stands in the destination's unloading place and is
uncoupled. There are no menus, no money that carries over and no time limit yet.

Code: `crates/wts-freight` (data, offers, route line, parking check; no window, no GPU),
`crates/wts-app/src/freight.rs` (the two commands and the scripted driver),
`crates/wts-app/src/ui/route.rs` (the line on the maps and the advisor row). `play.rs` holds
seven hooks marked `freight hook`.

## What is read from the install

| Data | File | Fields used |
|---|---|---|
| Cargoes | `/def/cargo.sii` and its includes (`cargo_data`) | `volume`, `mass`, `unit_reward_per_km`, `fragility`, `body_types[]` |
| Trailers | `/def/vehicle/trailer_defs/*.sii` (`trailer_def`) | `volume`, `chassis_mass`, `body_mass`, `gross_trailer_weight_limit`, `body_type`, `chain_type`, `axles` |
| Companies | `/def/company.sii` (`company_permanent`), `/def/company/<token>/out/*.sii` and `in/*.sii` (`cargo_def`) | display name, cargoes sent, cargoes taken |
| Economy | `/def/economy_data.sii` | `fixed_revenue`, `revenue_coef_per_km`, `revenue_per_km_base`, `simulation_avg_speed` |
| Yards | the map's Company items | city, company, the item's node, each place node with its flag word |
| Roads | the lane graph of `wts-nav` | lanes, their links, landmark tables |

Sources: the unit pages of the SCS modding wiki and the comments in `economy_data.sii` itself.
The Company item layout comes from the open map parsers already cited in `rw_scsmap`. The place
types in the low four bits of a flag word (1 trailer, 2 easy unloading, 19 and 20 the harder
unloading places) are the ts-map list in `wts_formats::ppd::spawn_kind_name`. Nothing here comes
from the game's program.

On the ATS install used here: 302 cargoes, 562 trailer definitions, 220 companies, 2186 yards.
Reading the yards from the map takes about 15 s once per game version. The result is kept beside
the lane graph's cache as `<nav cache>.<map>.sites2`, and later runs load it in well under a second.

## What is ours, not the game's

None of these rules is in a public source, and none was checked against the game.

- **Which offers a yard has.** Eight of the cargoes it sends, picked by a hash of `--seed`, the
  yard and the slot. The first four go to one of the four nearest yards that take the cargo, the
  rest to any yard that takes it. The game's own generator (and its job market timing) is unknown.
- **The trailer.** The owned 53 ft dry van when the cargo's body types allow it, otherwise the
  first single trailer whose body type fits.
- **The load.** Whole units up to the trailer's volume and up to
  `gross_trailer_weight_limit - chassis_mass - body_mass`.
- **Pay.** `fixed_revenue + km x units x unit_reward_per_km x revenue_coef_per_km`, with km the
  road distance times the map scale (20 for ATS, 19 for ETS2). The numbers are the game's; the way
  they are combined is a guess. Distance, urgency, skill and market bonuses are left out. City
  streets are counted at the same scale as highways, so a cross-town job reads as 25 miles.
- **Time shown.** Scaled distance divided by `simulation_avg_speed` (62 km/h).
- **A place's direction.** A trailer in a place points its nose opposite to the way the map node
  faces. This is read off the map: at Barstow the nodes of four of seven pick-up places face
  straight away from the yard's exit lane and none faces it. The node is taken as the middle of
  the trailer's body.
- **Parked.** The middle of the trailer within 1.5 m of the place's axis and 3.0 m of the node
  along it, the trailer within 15 degrees of the axis, the truck slower than 0.3 m/s. Either end
  of the trailer may lead, so a trailer pulled in forward counts. The game very likely wants it
  backed in.
- **Arrived.** Within 80 m of the unloading place.
- **Upper flag bits.** Places carry more bits than the type (`0xf0`, `0xa0`, `0x70`, `0x60000`,
  `0x10000` seen). Their meaning is unknown and they are ignored.

## The route

- Ends: the lane nearest to a point 20 m in front of the waiting trailer, among lanes that lead to
  the road network; and the lane nearest to a point 34 m along the unloading place's axis (in
  front or behind), among lanes the network leads to. Yard entry and exit lanes count, so the
  route goes through the gate.
- Search: `wts_nav::Graph::route` (A* with landmarks) on a worker of the job system. The frame
  only polls the handle. The search is repeated when the truck is more than 60 m off the line for
  3 s.
- The line is built once per search on the worker (lane points thinned to 0.3 m). Per frame the
  tracker scans a window of segments around the last one, and the maps draw the line from fixed
  buffers: no heap allocation in a frame.
- The route advisor's destination row is the game's own unit 1200 of `/ui/adviser_gps.sii`, with
  the time, the distance left and the company name. It is hidden when no job is running, as before.
- The line's color (red) is ours; no file entry for it was found.

## The scripted run

`ots play --job N --script` drives the job itself and takes five pictures. It only drives
forward: out of the yard towards the first lane, along the route with the lane follower of
`ots play --script`, then off the road 12 m before the route's end and along the unloading
place's axis until the trailer's middle reaches the node. It uncouples one second after the
trailer counts as parked.

It knows nothing about fences and buildings in a yard. It works where the place has a straight
run-in from a lane, and jams where it does not.

## Limits

- Only the dry van is built. An offer on another trailer can still be taken: the dry van stands
  in and carries the cargo's mass, and the run says so.
- No parked trailers are drawn in yards; the job's trailer is the only one.
- No damage, no fuel cost, no deadline, no experience, no bank account.
- `ots jobs` and `--job` share one seed; there is no clock that renews offers.
