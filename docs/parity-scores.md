# Parity scores

One section per run of `just parity-score`: our picture against the stored stock picture at every
census spot and Barstow slice pose (`A:/dev/wts-parity/census`, `A:/dev/wts-parity/slice`). dE is
the mean colour difference of the frame; lower is closer to stock. Change is against the run
above it. The finish line these runs are judged against is `docs/slice.md`.

## 2026-12-06 21:17, main 7992cf9, branch claude/ots-testloop-lap at 42fe304: first row; the branch is main plus the scoreboard tool (taken WITHOUT 7992cf9: the layered-texture fault of multi-spot runs is in these numbers)

| Spot | dE | Change |
|---|---|---|
| `census/barstow` | 17.6 | new |
| `census/desert_i15` | 12.6 | new |
| `census/forest` | 17.6 | new |
| `census/grade` | 11.7 | new |
| `census/bridge` | 19.1 | new |
| `census/tunnel` | 18.1 | new |
| `census/interchange` | 13.6 | new |
| `census/rest` | 11.9 | new |
| `census/yard` | 17.8 | new |
| `census/farmland` | 17.8 | new |
| `census/main_street` | 16.6 | new |
| `census/long_view` | 13.3 | new |
| `census/los_angeles` | 29.1 | new |
| `census/oakland` | 21.2 | new |
| `slice/a00` | 22.9 | new |
| `slice/a01` | 24.2 | new |
| `slice/a05` | 19.9 | new |
| `slice/a10` | 48.9 | new |
| `slice/a11` | 21.7 | new |
| `slice/a13` | 18.7 | new |
| `slice/b04` | 13.5 | new |
| `slice/b12` | 11.1 | new |
| `slice/b20` | 19.4 | new |
| `slice/b27` | 13.6 | new |
| `slice/b32` | 15.6 | new |
| `slice/b33` | 16.1 | new |
| `slice/b36` | 46.7 | new |
| `slice/b43` | 13.9 | new |
| **mean census** | **17.00** | new |
| **mean slice** | **21.87** | new |
| **mean all** | **19.44** | new |

## 2026-12-06 21:30, main f305504, branch claude/ots-testloop-lap at 3abe5f0 (BEHIND that main): baseline with 7992cf9 (layer textures right on every spot of a run)

| Spot | dE | Change |
|---|---|---|
| `census/barstow` | 18.8 | +1.2 |
| `census/desert_i15` | 13.0 | +0.4 |
| `census/forest` | 17.8 | +0.2 |
| `census/grade` | 11.2 | -0.5 |
| `census/bridge` | 16.9 | -2.2 |
| `census/tunnel` | 20.1 | +2.0 |
| `census/interchange` | 13.3 | -0.3 |
| `census/rest` | 11.3 | -0.6 |
| `census/yard` | 15.4 | -2.4 |
| `census/farmland` | 17.3 | -0.5 |
| `census/main_street` | 16.4 | -0.2 |
| `census/long_view` | 12.4 | -0.9 |
| `census/los_angeles` | 27.1 | -2.0 |
| `census/oakland` | 20.1 | -1.1 |
| `slice/a00` | 22.9 | 0.0 |
| `slice/a01` | 20.4 | -3.8 |
| `slice/a05` | 17.9 | -2.0 |
| `slice/a10` | 47.9 | -1.0 |
| `slice/a11` | 17.9 | -3.8 |
| `slice/a13` | 17.3 | -1.4 |
| `slice/b04` | 12.4 | -1.1 |
| `slice/b12` | 12.3 | +1.2 |
| `slice/b20` | 13.4 | -6.0 |
| `slice/b27` | 12.5 | -1.1 |
| `slice/b32` | 10.5 | -5.1 |
| `slice/b33` | 14.9 | -1.2 |
| `slice/b36` | 46.4 | -0.3 |
| `slice/b43` | 11.3 | -2.6 |
| **mean census** | **16.51** | -0.5 |
| **mean slice** | **19.86** | -2.0 |
| **mean all** | **18.18** | -1.3 |

## 2026-12-06 21:52, main 9296193, branch claude/ots-testloop-lap at f088171 (BEHIND that main): main with ab47d2e (curve models, builder 40) and b9fcd9b (cab view)

| Spot | dE | Change |
|---|---|---|
| `census/barstow` | 18.8 | 0.0 |
| `census/desert_i15` | 13.0 | 0.0 |
| `census/forest` | 17.8 | 0.0 |
| `census/grade` | 11.2 | 0.0 |
| `census/bridge` | 16.9 | 0.0 |
| `census/tunnel` | 20.1 | 0.0 |
| `census/interchange` | 13.3 | 0.0 |
| `census/rest` | 11.3 | 0.0 |
| `census/yard` | 15.2 | -0.2 |
| `census/farmland` | 17.3 | 0.0 |
| `census/main_street` | 16.4 | 0.0 |
| `census/long_view` | 12.4 | 0.0 |
| `census/los_angeles` | 27.1 | 0.0 |
| `census/oakland` | 20.1 | 0.0 |
| `slice/a00` | 22.9 | 0.0 |
| `slice/a01` | 20.4 | 0.0 |
| `slice/a05` | 17.9 | 0.0 |
| `slice/a10` | 47.9 | 0.0 |
| `slice/a11` | 17.9 | 0.0 |
| `slice/a13` | 17.3 | 0.0 |
| `slice/b04` | 12.4 | 0.0 |
| `slice/b12` | 12.3 | 0.0 |
| `slice/b20` | 13.4 | 0.0 |
| `slice/b27` | 12.5 | 0.0 |
| `slice/b32` | 10.5 | 0.0 |
| `slice/b33` | 14.9 | 0.0 |
| `slice/b36` | 46.4 | 0.0 |
| `slice/b43` | 11.3 | 0.0 |
| **mean census** | **16.49** | 0.0 |
| **mean slice** | **19.86** | 0.0 |
| **mean all** | **18.17** | 0.0 |
