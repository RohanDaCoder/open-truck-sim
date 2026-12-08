set shell := ["bash", "-euo", "pipefail", "-c"]

# Land a checked worker branch: identity scan, merge, workspace resolve, remove its worktree and branch.
# Usage: just land claude/m1-foo-123abc "Merge wts-foo: what it adds"
land branch msg:
    test -z "$(git status --porcelain)" || { echo "main checkout is not clean"; exit 1; }
    if git log --format='%an %ae %cn %ce' main..{{branch}} | grep -Ev '^finalpantasy ([0-9]+\+)?finalpantasy@users.noreply.github.com finalpantasy ([0-9]+\+)?finalpantasy@users.noreply.github.com$'; then echo "identity scan failed"; exit 1; fi
    test -s .git/info/pii-patterns || { echo "write the private patterns, one regex per line, to .git/info/pii-patterns"; exit 1; }
    if git diff main...{{branch}} | grep '^+' | grep -nEf .git/info/pii-patterns; then echo "identity scan failed"; exit 1; fi
    git merge --no-ff {{branch}} -m "{{msg}}" -m "Co-Authored-By: Claude <noreply@anthropic.com>"
    cargo metadata --offline --format-version 1 > /dev/null
    wt="$(git worktree list --porcelain | awk -v b='refs/heads/{{branch}}' '/^worktree /{w=substr($0,10)} $0=="branch " b{print w}')"; if [ -n "$wt" ]; then git worktree remove "$wt" || echo "worktree busy: archive its chat, then run just land again or remove it by hand"; fi
    git worktree prune
    git branch -d {{branch}} || true
    git log --oneline -1

# Repo rules as code (crates/wts-lint): clean room, Rust only, user paths, parser sources, root-instruction budget.
# Part of the land-self gate (no queue: one small std-only crate, seconds). Prints `path:line: [rule] message` per violation.
lint:
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}" cargo run -q --profile land -p wts-lint --bin wts-lint

# Fail the scripted benchmark if a guarded play frame or fixed simulation tick calls the global allocator.
alloc-check:
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/kimi-ots-perf-guard}" GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n alloc-check-build -t 580 -- cargo build --release -p wts-app --features alloc-guard
    T="${CARGO_TARGET_DIR:-A:/dev/wts-targets/kimi-ots-perf-guard}"; spira-tool heavy --gpu -n alloc-check-run -t 240 -- "$T/release/ots.exe" play --city barstow --job 3 --seed 1 --script --seconds 60 --hidden --mute

# Write DHAT load and 60 s driving profiles under run/dhat (PLAY FAIL from a short load-only run is expected).
heap-profile:
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/kimi-ots-perf-guard}" GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n heap-build -t 580 -- cargo build --release -p wts-app --features dhat-heap
    mkdir -p run/dhat; T="${CARGO_TARGET_DIR:-A:/dev/wts-targets/kimi-ots-perf-guard}"; spira-tool heavy --gpu -n heap-load -t 180 -- "$T/release/ots.exe" play --spot barstow --script --seconds 0 --hidden --mute || true; mv dhat-heap.json run/dhat/load.json
    T="${CARGO_TARGET_DIR:-A:/dev/wts-targets/kimi-ots-perf-guard}"; spira-tool heavy --gpu -n heap-drive -t 240 -- "$T/release/ots.exe" play --spot barstow --script --seconds 60 --hidden --mute; mv dhat-heap.json run/dhat/drive.json

# Build the dev-only Rerun viewer and watch a scripted gate run live (bus channels plus trace zones).
telemetry-view:
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/kimi-ots-perf-guard}" GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n telemetry-build -t 580 -- cargo build -p wts-app --features telemetry
    T="${CARGO_TARGET_DIR:-A:/dev/wts-targets/kimi-ots-perf-guard}"; spira-tool heavy --gpu -n telemetry-run -t 240 -- "$T/debug/ots.exe" telemetry --max-seconds 60

# Compile check of the whole workspace in a throwaway target dir on A:.
check:
    CARGO_TARGET_DIR=A:/dev/wts-targets/coord GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n wts-coord-check -t 580 -- cargo check --workspace --color never
    rm -rf A:/dev/wts-targets/coord

# Build ots and run the 60 s scripted Barstow drive hidden and muted through the GPU queue.
# Prints the frame-time line, the missing-content line and PLAY PASS/FAIL; pictures land in {{shots}} (default run/coord-shots).
# Usage: just drive-check            (extra ots flags: just drive-check "--trailer"; land-self passes profile land and its own shots folder)
drive-check flags="" profile="release" shots="run/coord-shots":
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}" GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n wts-drive-check -t 580 -- cargo build --profile {{profile}} -p wts-app --color never 2>&1 | grep -E "^error|Finished|failed|exceeded"
    mkdir -p {{shots}}
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}"; spira-tool heavy --gpu -n wts-drive-run -t 240 -- "$CARGO_TARGET_DIR/{{profile}}/ots.exe" play --spot barstow --script --hidden --mute --deadline 200 --shots {{shots}} {{flags}} > {{shots}}/out.txt 2> {{shots}}/err.txt || true
    grep -hE "PLAY (PASS|FAIL)|frame time|not in the store" {{shots}}/out.txt {{shots}}/err.txt

# Push main to the public GitHub repo through the cleaned `public` branch (owner 2026-12-05).
# Local main keeps its own history; `public` is main with the private strings in .git/info/pii-strip
# (a sed script, never committed) removed from every justfile version. The rewrite is deterministic,
# so each run extends the last push and needs no force (crates/wts-publish-filter: same hashes as git filter-branch, about 1 s instead of 17 min). Never `git push origin main` directly.
publish:
    test ! -f run/land.lock || { echo "run/land.lock is a file, not the lock directory: remove it"; exit 1; }
    test -z "$(git status --porcelain)" || { echo "main checkout is not clean"; exit 1; }
    test -s .git/info/pii-patterns && test -s .git/info/pii-strip || { echo "missing .git/info/pii-patterns or pii-strip"; exit 1; }
    P="$(pwd)/.git/info"; CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}" cargo run -q --release -p wts-publish-filter -- main refs/heads/public "$P/pii-patterns" "$P/pii-strip"
    test -z "$(git diff --stat main public)" || { echo "public tree differs from main"; exit 1; }
    if git log public -p --format='%an %ae %cn %ce %B' | grep -qEf .git/info/pii-patterns; then echo "identity scan failed"; exit 1; fi
    test "$(git log public --format='%an %cn' | sort -u)" = "finalpantasy finalpantasy"
    GH_TOKEN="$(gh auth token --user finalpantasy)" git push origin public:main

# Coordinator inbox: every branch with work not on main, how long it has waited and whether it merges cleanly.
inbox:
    @git for-each-ref --format='%(refname:short)' refs/heads/claude refs/heads/gemini refs/heads/ots-* | while read b; do n=$(git rev-list --count main..$b); [ "$n" = 0 ] && continue; if git merge-tree --write-tree main $b >/dev/null 2>&1; then c=clean; else c=CONFLICT; fi; echo "$(git log -1 --format='%cr' $b) | $b | $n commits | $c | $(git log -1 --format='%s' $b | cut -c1-60)"; done
    @ls -1 run/done 2>/dev/null | sed 's/^/done note: /' || true

# Refresh the owner's desktop build (A:/dev/ots-play) from this checkout. Run after every landing.
play-update:
    CARGO_TARGET_DIR=A:/dev/wts-targets/coord GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n play-update -t 580 -- cargo build --release -p wts-app
    cp A:/dev/wts-targets/coord/release/ots.exe A:/dev/ots-play/ots.exe.new && mv -f A:/dev/ots-play/ots.exe.new A:/dev/ots-play/ots.exe
    git log -1 --format='%h %s' > A:/dev/ots-play/build.txt || echo "desktop build in use, not refreshed"

# A worker lands its own finished branch (owner 2026-12-06: nothing waits for the coordinator).
# Run from the worker's worktree with CARGO_TARGET_DIR set. Gate: main merged, check clean, drive check PLAY PASS
# with nothing missing, identity scan. One landing at a time (lock folder). The desktop build is refreshed after.
# Gate since 2026-12-06 (owner): cargo check plus the no-window job simulation (seconds). The window drive check runs
# on main after a landing when the last one is over 30 minutes old (run/main-watch.log).
land-self msg:
    #!/usr/bin/env bash
    set -euo pipefail
    gate_start=$SECONDS; gate_last=$SECONDS
    gate_mark() { local now=$SECONDS; echo "GATE STEP $1: $((now - gate_last)) s"; gate_last=$now; }
    M=A:/dev/world-truck-sim
    b=$(git branch --show-current)
    test -n "$b" && test "$b" != main || { echo "run from a worker branch"; exit 1; }
    # One build folder per lane: export CARGO_TARGET_DIR to the folder your own checks use (and build
    # them with --profile land) so the gate reuses them. Unset, it is the branch's folder.
    export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/${b//\//-}}"
    test -d "$CARGO_TARGET_DIR/land" || echo "WARNING: $CARGO_TARGET_DIR has no land build yet, so this gate builds cold (often over 600 s, retried). Export CARGO_TARGET_DIR to the folder your checks use and build them with --profile land."
    test -z "$(git status --porcelain --untracked-files=no)" || { echo "commit your work first"; exit 1; }
    git merge-base --is-ancestor main HEAD || { echo "merge main into $b first"; exit 1; }
    # Scope: the crates the branch changes, every crate that depends on them, and always wts-app (the
    # job simulation runs in it). A change outside any crate that can reach the build (root Cargo.toml,
    # Cargo.lock, .cargo, tools) checks the whole workspace; docs, markdown, the justfile and run/ do not.
    land_scope() {
        local meta files f full=0 set next p deps d
        meta=$(cargo metadata --no-deps --format-version 1 --offline | jq -r '.workspace_root as $r | .packages[] | "\(.name) \(.manifest_path | ltrimstr($r) | gsub("\\\\"; "/") | ltrimstr("/") | rtrimstr("/Cargo.toml")) \([.dependencies[] | select(.path != null) | .name] | join(" "))"')
        files=$(git diff --name-only "$(git merge-base main HEAD)" HEAD)
        set=" wts-app "
        for f in $files; do
            case "$f" in docs/*|*.md|justfile|run/*|.claude/*|.gitignore|LICENSE) continue ;; esac
            p=$(echo "$meta" | awk -v f="$f" '{ if (index(f, $2 "/") == 1 && length($2) > best) { best = length($2); n = $1 } } END { print n }')
            if [ -z "$p" ]; then full=1; else case "$set" in *" $p "*) ;; *) set="$set$p " ;; esac; fi
        done
        [ $full -eq 1 ] && { echo "--workspace"; return; }
        while :; do
            next="$set"
            while read -r p d deps; do
                case "$next" in *" $p "*) continue ;; esac
                for d in $deps; do case "$set" in *" $d "*) next="$next$p "; break ;; esac; done
            done <<< "$meta"
            [ "$next" = "$set" ] && break; set="$next"
        done
        for p in $set; do printf -- '-p %s ' "$p"; done
    }
    scope=$(land_scope); echo "gate scope: $scope"
    # spira-tool caps a job at 600 s; a cold branch build can need more, and each try keeps what it built.
    land_build() { for try in 1 2 3; do rc=0; GLSLC=${GLSLC:-A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe} spira-tool heavy --cpu -n "$1" -t 580 -- cargo test --profile land $scope --all-targets --no-run || rc=$?; [ $rc -eq 0 ] && return 0; [ $rc -eq 124 ] || return $rc; echo "$1 hit the time cap (try $try of 3): building on from where it stopped"; done; return 124; }
    land_build land-check
    gate_mark cargo-check
    just lint
    gate_mark lint
    cargo run -q --profile land -p wts-lint --bin bvcheck
    gate_mark bvcheck
    # One queue job per delivery, so each gets its own 580 s; a job killed at the cap is retried once and
    # reported as a timeout, never as "did not deliver".
    land_sim() {
        local job=$1 seed=$2 try rc out
        for try in 1 2; do
            rc=0
            out=$(OTS_SIM_JOBS="$job:$seed" OTS_JOB_MPH=55 OTS_SIM_SECONDS=900 OTS_SIM_CACHE="$CARGO_TARGET_DIR/land-sim-cache" GLSLC=${GLSLC:-A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe} spira-tool heavy --cpu -n "land-sim-${job%%/*}" -t 580 -- cargo test --profile land -p wts-app sim_jobs_env -- --ignored --nocapture 2>&1) || rc=$?
            echo "$out" | grep -E "##### job|^error|exceeded" || true
            echo "$out" | grep -q "job $job seed $seed: Ok(Delivered)" && return 0
            [ $rc -eq 124 ] || { echo "job simulation did not deliver (job $job seed $seed, no window): fix it or tell the coordinator"; return 1; }
            echo "job simulation TIMED OUT at the 580 s cap (job $job seed $seed, try $try of 2): not a failed delivery"
        done
        echo "job simulation timed out twice (job $job seed $seed): the queue is overloaded; run just land-self again or tell the coordinator"; return 1
    }
    # A gate job is source@city/cargo/target@city:seed (or the old number:seed); OTS_SIM_JOBS overrides the list.
    # The names were 17:34 and 3:1 on the offer list of 2026-12-08. The second backs in at Coastline Mining (-98037, 9790) at about 540 s; before bd71ba8 it gave up there at 55 and 65 mph.
    gate_jobs="${OTS_SIM_JOBS:-chm_che_str@barstow/soda_ash/sb_whs@mojave:34,aml_rail_wrk@barstow/scaffolding/cm_brx_pln@barstow:1}"; echo "gate jobs: $gate_jobs"
    for js in ${gate_jobs//,/ }; do land_sim "${js%%:*}" "${js##*:}" || exit 1; done
    gate_mark job-simulation
    until mkdir "$M/run/land.lock" 2>/dev/null; do test -f "$M/run/land.lock" && { echo "run/land.lock is a file, not the lock directory: tell the coordinator"; exit 1; }; sleep 10; done
    trap 'rmdir "$M/run/land.lock"' EXIT
    if ! git merge-base --is-ancestor main HEAD; then
        echo "main moved while you checked: merging it under the lock and re-running cargo check only"
        git merge --no-edit main || { git merge --abort; echo "main conflicts with $b: merge main yourself and run just land-self again"; exit 1; }
        land_build land-recheck
        cargo run -q --profile land -p wts-lint --bin bvcheck
    fi
    if git log --format='%an %ae %cn %ce' main..HEAD | grep -Ev '^finalpantasy ([0-9]+\+)?finalpantasy@users.noreply.github.com finalpantasy ([0-9]+\+)?finalpantasy@users.noreply.github.com$'; then echo "identity scan failed"; exit 1; fi
    if git diff main...HEAD | grep '^+' | grep -nEf "$M/.git/info/pii-patterns"; then echo "identity scan failed"; exit 1; fi
    test -z "$(git -C "$M" status --porcelain --untracked-files=no)" || { echo "main checkout is not clean: tell the coordinator"; exit 1; }
    git -C "$M" merge --no-ff "$b" -m "{{msg}}" -m "Co-Authored-By: Claude <noreply@anthropic.com>"
    git -C "$M" log --oneline -1
    trap - EXIT; rmdir "$M/run/land.lock"
    h=$(git -C "$M" log -1 --format=%h)
    # Copy to the desktop build only when this build succeeded; a failed or timed-out build must not be stamped.
    if bout=$(GLSLC=${GLSLC:-A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe} spira-tool heavy --cpu -n land-build -t 580 -- cargo build --profile land -p wts-app --color never 2>&1); then
        echo "$bout" | grep -E "Finished" || true
        cp "$CARGO_TARGET_DIR/land/ots.exe" A:/dev/ots-play/ots.exe.new && mv -f A:/dev/ots-play/ots.exe.new A:/dev/ots-play/ots.exe && git -C "$M" log -1 --format='%h %s' > A:/dev/ots-play/build.txt || echo "desktop build in use, not refreshed"
    else
        echo "$bout" | grep -E "^error|failed|exceeded" | head -5 || true
        echo "desktop build failed: A:/dev/ots-play not refreshed (your landing stays)"
    fi
    gate_mark desktop-build
    # Main watch: the window drive check no longer gates a landing; the first lander after 30 minutes runs it on what it just landed.
    echo "GATE TOTAL before main watch: $((SECONDS - gate_start)) s"
    last=$(cat "$M/run/main-watch.stamp" 2>/dev/null || echo 0); now=$(date +%s)
    if [ $((now - last)) -ge 1800 ]; then
        echo "$now" > "$M/run/main-watch.stamp"
        echo "main watch is due: running the window drive check on $h"
        # || true: under pipefail a failing drive-check would end land-self here and skip the FAIL report below.
        out=$(just drive-check "--vsync" land "run/watch-shots/$h" 2>&1 | tail -3) || true; echo "$out"
        echo "$out" | grep -q "PLAY PASS" || { out=$(just drive-check "--vsync" land "run/watch-shots/$h" 2>&1 | tail -3) || true; echo "$out"; }
        if echo "$out" | grep -q "PLAY PASS" && echo "$out" | grep -q "models not in the store 0, textures not in the store 0, materials not in the store 0"; then
            echo "$(date '+%F %H:%M') PASS $h" >> "$M/run/main-watch.log"
        else
            echo "$(date '+%F %H:%M') FAIL $h" >> "$M/run/main-watch.log"
            { echo "BLOCKED $h main watch: the window drive check fails on main."; echo "Last pass: $(grep PASS "$M/run/main-watch.log" | tail -1)"; echo "$out"; echo "Landings since the last pass:"; git -C "$M" log --first-parent --format='%h %s' -12; } > "$M/run/done/MAIN-WATCH-FAILED.md"
            echo "MAIN WATCH FAILED on $h. Your landing stays. Message the coordinator now with this line and run/done/MAIN-WATCH-FAILED.md."
        fi
    fi

# Parity scoreboard: our pictures at the census spots and the Barstow slice poses against the stored
# stock pictures, one line per spot, appended to docs/parity-scores.md with the main hash. One GPU job.
parity-score note="":
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}" GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n parity-score-build -t 580 -- cargo build --release -p wts-app -p wts-parity-score --color never 2>&1 | grep -E "^error|Finished"
    T="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}/release"; "$T/wts-parity-score.exe" --ots "$T/ots.exe" --stamp "$(date '+%Y-%m-%d %H:%M')" {{ if note == "" { "" } else { "--note '" + note + "'" } }}

# First commit where the no-window job simulation stops delivering a job. Runs `git bisect run` in a
# throwaway worktree (never this checkout), reusing A:/dev/wts-targets/bisect between steps.
# Usage: just bisect-job f305504 bdb6c0b 9 1 [seconds]: simulated seconds a run, default 570. A row that reaches
# its yard late needs more (hms_con_svc 2:27 arrives at 782 s; its bisect used 1500). JOB is a number, or a name
# (source@city/cargo/target@city, see sim_jobs_env) when GOOD already reads names.
bisect-job good bad job seed seconds="570":
    #!/usr/bin/env bash
    set -uo pipefail
    R=$PWD; T=A:/dev/wts-bisect/$(date +%Y%m%d-%H%M%S); export CARGO_TARGET_DIR=A:/dev/wts-targets/bisect
    git worktree add --detach "$T" {{bad}} >/dev/null && trap 'cd "$R"; git worktree remove --force "$T"; git worktree prune; rm -rf "$T" "$T.step.sh" "$T.out" "$T.out.build"' EXIT
    printf '%s\n' '#!/usr/bin/env bash' 'export OTS_SIM_JOBS="$1:$2" OTS_JOB_MPH=55 OTS_SIM_SECONDS={{seconds}} OTS_SIM_CACHE=A:/dev/wts-targets/bisect/sector-cache GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe' \
      'spira-tool heavy --cpu -n bisect-build -t 580 -- cargo test --release -p wts-app --no-run >"$3.build" 2>&1 || exit 125' \
      'spira-tool heavy --cpu -n bisect -t 590 -- cargo test --release -p wts-app sim_jobs_env -- --ignored --nocapture >"$3" 2>&1' \
      'grep -q "job $1 seed $2: Ok(Delivered)" "$3"' >"$T.step.sh"
    cd "$T"; S="bash $T.step.sh {{job}} {{seed}} $T.out"
    $S; rc=$?; test $rc -eq 1 || { echo "BAD {{bad}} gives rc=$rc (0 = it delivers, 125 = no build): wrong pair, no bisect"; exit 2; }
    git checkout -q {{good}}; $S; rc=$?; test $rc -eq 0 || { echo "GOOD {{good}} gives rc=$rc (1 = it does not deliver, 125 = no build): wrong pair, no bisect"; exit 2; }
    git bisect start {{bad}} {{good}} >/dev/null && git bisect run bash "$T.step.sh" {{job}} {{seed}} "$T.out" | tail -n 12
    echo "first bad: $(git log -1 --oneline refs/bisect/bad)"; echo "stage at it: $(grep -o "job {{job}} seed {{seed}}: .*" "$T.out" | tail -1)"
    git bisect reset >/dev/null 2>&1; rm -f "$T.step.sh" "$T.out" "$T.out.build"
