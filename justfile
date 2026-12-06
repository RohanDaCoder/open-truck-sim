set shell := ["bash", "-euo", "pipefail", "-c"]

# Land a checked worker branch: identity scan, merge, workspace resolve, remove its worktree and branch.
# Usage: just land claude/m1-foo-123abc "Merge wts-foo: what it adds"
land branch msg:
    test -z "$(git status --porcelain)" || { echo "main checkout is not clean"; exit 1; }
    ! git log --format='%an %ae %cn %ce' main..{{branch}} | grep -v '^finalpantasy [0-9]*+finalpantasy@users.noreply.github.com finalpantasy [0-9]*+finalpantasy@users.noreply.github.com$'
    ! git diff main...{{branch}} | grep -nE '^\+.*(C:[\\/]+Users[\\/])'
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

# Build ots and run the 60 s scripted Barstow drive hidden and muted at BelowNormal priority.
# Prints the frame-time line, the missing-content line and PLAY PASS/FAIL; pictures land in run/coord-shots.
# Usage: just drive-check            (extra ots flags: just drive-check "--trailer")
drive-check flags="":
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-A:/dev/wts-targets/coord}" GLSLC=A:/dev/toolchains/VulkanSDK/1.4.363.1/Bin/glslc.exe spira-tool heavy --cpu -n wts-drive-check -t 580 -- cargo build --release -p wts-app --color never 2>&1 | grep -E "^error|Finished|failed"
    mkdir -p run/coord-shots
    powershell -NoProfile -Command "\$p = Start-Process (\$(if (\$env:CARGO_TARGET_DIR) { \$env:CARGO_TARGET_DIR } else { 'A:/dev/wts-targets/coord' }) + '/release/ots.exe') -ArgumentList 'play --spot barstow --script --hidden --mute --deadline 200 --shots run/coord-shots {{flags}}' -PassThru -NoNewWindow -RedirectStandardOutput run/coord-shots/out.txt -RedirectStandardError run/coord-shots/err.txt; \$p.PriorityClass = 'BelowNormal'; if (-not \$p.WaitForExit(240000)) { taskkill /PID \$p.Id /T /F }"
    grep -hE "PLAY (PASS|FAIL)|frame time|not in the store" run/coord-shots/out.txt run/coord-shots/err.txt
