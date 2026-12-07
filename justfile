set shell := ["bash", "-euo", "pipefail", "-c"]

# Land a checked worker branch: identity scan, merge, workspace resolve, remove its worktree and branch.
# Usage: just land claude/m1-foo-123abc "Merge wts-foo: what it adds"
land branch msg:
    test -z "$(git status --porcelain)" || { echo "main checkout is not clean"; exit 1; }
    if git log --format='%an %ae %cn %ce' main..{{branch}} | grep -Ev '^finalpantasy ([0-9]+\+)?finalpantasy@users.noreply.github.com finalpantasy ([0-9]+\+)?finalpantasy@users.noreply.github.com$'; then echo "identity scan failed"; exit 1; fi
    test -s .git/info/pii-patterns || { echo "write the private patterns, one regex per line, to .git/info/pii-patterns"; exit 1; }
    if git diff main...{{branch}} | grep '^+' | grep -nEf .git/info/pii-patterns; then echo "identity scan failed"; exit 1; fi
    git merge --no-ff {{branch}} -m "{{msg}}" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>"
    cargo metadata --offline --format-version 1 > /dev/null
    wt="$(git worktree list --porcelain | awk -v b='refs/heads/{{branch}}' '/^worktree /{w=substr($0,10)} $0=="branch " b{print w}')"; if [ -n "$wt" ]; then git worktree remove "$wt" || echo "worktree busy: archive its chat, then run just land again or remove it by hand"; fi
    git worktree prune
    git branch -d {{branch}} || true
    git log --oneline -1

# Compile check of the whole workspace in a throwaway target dir on A:.
check:
    CARGO_TARGET_DIR=A:/dev/wts-targets/coord GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n wts-coord-check -t 580 -- cargo check --workspace --color never
    rm -rf A:/dev/wts-targets/coord

# Build ots and run the 60 s scripted Barstow drive hidden and muted through the GPU queue.
# Prints the frame-time line, the missing-content line and PLAY PASS/FAIL; pictures land in run/coord-shots.
# Usage: just drive-check            (extra ots flags: just drive-check "--trailer")
drive-check flags="":
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}" GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n wts-drive-check -t 580 -- cargo build --release -p wts-app --color never 2>&1 | grep -E "^error|Finished|failed"
    mkdir -p run/coord-shots
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}"; spira-tool heavy --gpu -n wts-drive-run -t 240 -- "$CARGO_TARGET_DIR/release/ots.exe" play --spot barstow --script --hidden --mute --deadline 200 --shots run/coord-shots {{flags}} > run/coord-shots/out.txt 2> run/coord-shots/err.txt || true
    grep -hE "PLAY (PASS|FAIL)|frame time|not in the store" run/coord-shots/out.txt run/coord-shots/err.txt

# Push main to the public GitHub repo through the cleaned `public` branch (owner 2026-12-05).
# Local main keeps its own history; `public` is main with the private strings in .git/info/pii-strip
# (a sed script, never committed) removed from every justfile version. The rewrite is deterministic,
# so each run extends the last push and needs no force. Never `git push origin main` directly.
publish:
    test -z "$(git status --porcelain)" || { echo "main checkout is not clean"; exit 1; }
    test -s .git/info/pii-patterns && test -s .git/info/pii-strip || { echo "missing .git/info/pii-patterns or pii-strip"; exit 1; }
    git branch -f public main
    P="$(pwd)/.git/info"; FILTER_BRANCH_SQUELCH_WARNING=1 git filter-branch -f --index-filter 'b=$(git rev-parse -q --verify :justfile || true); if [ -n "$b" ] && git cat-file -p $b | grep -qEf "'"$P"'/pii-patterns"; then nb=$(git cat-file -p $b | sed -f "'"$P"'/pii-strip" | git hash-object -w --stdin); git update-index --cacheinfo 100644,$nb,justfile; fi' public > /dev/null
    git update-ref -d refs/original/refs/heads/public || true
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
land-self msg:
    #!/usr/bin/env bash
    set -euo pipefail
    M=A:/dev/world-truck-sim
    b=$(git branch --show-current)
    test -n "$b" && test "$b" != main || { echo "run from a worker branch"; exit 1; }
    test -z "$(git status --porcelain --untracked-files=no)" || { echo "commit your work first"; exit 1; }
    git merge-base --is-ancestor main HEAD || { echo "merge main into $b first"; exit 1; }
    GLSLC=${GLSLC:-A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe} spira-tool heavy --cpu -n land-check -t 580 -- cargo check --workspace --all-targets
    out=$(just drive-check "--vsync" 2>&1 | tail -3); echo "$out"
    echo "$out" | grep -q "PLAY PASS" || { echo "drive check did not pass: one retry (a full GPU queue starves the sim of steps)"; out=$(just drive-check "--vsync" 2>&1 | tail -3); echo "$out"; }
    echo "$out" | grep -q "PLAY PASS" || { echo "drive check did not pass"; exit 1; }
    echo "$out" | grep -q "models not in the store 0, textures not in the store 0, materials not in the store 0" || { echo "something is missing from the store"; exit 1; }
    until mkdir "$M/run/land.lock" 2>/dev/null; do sleep 10; done
    trap 'rmdir "$M/run/land.lock"' EXIT
    if ! git merge-base --is-ancestor main HEAD; then
        echo "main moved while you checked: merging it under the lock and re-running cargo check only"
        git merge --no-edit main || { git merge --abort; echo "main conflicts with $b: merge main yourself and run just land-self again"; exit 1; }
        GLSLC=${GLSLC:-A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe} spira-tool heavy --cpu -n land-recheck -t 580 -- cargo check --workspace --all-targets
    fi
    if git log --format='%an %ae %cn %ce' main..HEAD | grep -Ev '^finalpantasy ([0-9]+\+)?finalpantasy@users.noreply.github.com finalpantasy ([0-9]+\+)?finalpantasy@users.noreply.github.com$'; then echo "identity scan failed"; exit 1; fi
    if git diff main...HEAD | grep '^+' | grep -nEf "$M/.git/info/pii-patterns"; then echo "identity scan failed"; exit 1; fi
    test -z "$(git -C "$M" status --porcelain --untracked-files=no)" || { echo "main checkout is not clean: tell the coordinator"; exit 1; }
    git -C "$M" merge --no-ff "$b" -m "{{msg}}" -m "Co-Authored-By: Claude Fable 5.2 <noreply@anthropic.com>"
    git -C "$M" log --oneline -1
    cp "$CARGO_TARGET_DIR/release/ots.exe" A:/dev/ots-play/ots.exe.new && mv -f A:/dev/ots-play/ots.exe.new A:/dev/ots-play/ots.exe && git -C "$M" log -1 --format='%h %s' > A:/dev/ots-play/build.txt || echo "desktop build in use, not refreshed"

# Parity scoreboard: our pictures at the census spots and the Barstow slice poses against the stored
# stock pictures, one line per spot, appended to docs/parity-scores.md with the main hash. One GPU job.
parity-score note="":
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}" GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n parity-score-build -t 580 -- cargo build --release -p wts-app -p wts-parity-score --color never 2>&1 | grep -E "^error|Finished"
    T="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}/release"; "$T/wts-parity-score.exe" --ots "$T/ots.exe" --stamp "$(date '+%Y-%m-%d %H:%M')" {{ if note == "" { "" } else { "--note '" + note + "'" } }}
