# Crates to vendor before this repo goes public

M0 reuses three Roadwright crates through path dependencies (`../roadwright/crates/...`, set in
the root `Cargo.toml`). A public clone of this repo cannot build until they live here.

| Crate | What we use | Its own dependencies |
|---|---|---|
| `rw-hashfs` | HashFS v2 archive reader, the salted CityHash64 path hash | `flate2`, `thiserror` |
| `rw-scsmap` | `.base`, `.aux` and `.data` sector reader: items, nodes, road and prefab payloads | `rayon`, `serde`, `thiserror` |
| `rw-catalog` | `.sii` unit parser (with includes), `.ppd` prefab descriptor reader | `rw-hashfs`, `serde`, `thiserror` |

## How

1. Copy each crate into `crates/` under a `wts-` name, or keep the name and note the origin.
2. Swap the root `Cargo.toml` entries from `path = "../roadwright/..."` to the local path.
3. Copy the format sources each crate cites in its doc comments (SCS modding wiki, TruckLib).
4. Run the clean-room check on the copy: no decompiled code, no addresses or byte patterns from
   the game binaries. These crates were written from public format docs, but check them again,
   because this repo's rules are stricter than Roadwright's.
5. Drop what we do not call. `rw-scsmap` writes maps too, and M0 only reads them.

## Our own readers (already in this repo)

These live in `crates/wts-formats`:
- `.pmd` and `.pmg` models;
- `.mat` materials;
- `.tobj` and `.dds` textures;
- `def/world` definitions.

Roadwright's versions live in crates that pull in its map generator (`rw-prefab`) or wgpu
(`rw-render`), so this repo has its own.
