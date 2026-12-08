#!/usr/bin/env bash
# Tests for tools/gate/lib.sh: fake stale locks are taken over and logged, live ones are not; the verdict line.
# Usage: bash tools/gate/test.sh   (just gate-test). Prints PASS or the failed case; exit 0 or 1.
set -uo pipefail
. "$(dirname "$0")/lib.sh"
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
export LOCK_LOG="$T/takeover.log"
fails=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fails=$((fails + 1)); fi; }
boot=$(boot_time)
bash -c 'exit 0' & dead=$!; wait $dead

# 1. holder PID gone
mkdir "$T/a.lock"; echo "$dead $(date +%s) $boot gone-lane" > "$T/a.lock/owner"
timeout 20 bash -c ". '$(dirname "$0")/lib.sh'; take_lock '$T/a.lock' tester 1" >/dev/null
check "dead PID: lock taken over" '[ "$(awk "{print \$4}" "$T/a.lock/owner")" = tester ]'
check "dead PID: takeover logged" 'grep -q "took over $T/a.lock: holder PID $dead is gone" "$LOCK_LOG"'

# 2. taken before a reboot (live PID: ours, which a reboot could have reused)
mkdir "$T/b.lock"; echo "$$ $((boot - 3600)) $((boot - 3600)) pre-reboot-lane" > "$T/b.lock/owner"
timeout 20 bash -c ". '$(dirname "$0")/lib.sh'; take_lock '$T/b.lock' tester 1" >/dev/null
check "older boot: lock taken over" '[ "$(awk "{print \$4}" "$T/b.lock/owner")" = tester ]'
check "older boot: takeover logged" 'grep -q "took over $T/b.lock: taken before the PC restarted" "$LOCK_LOG"'

# 3. old-style lock (no owner file) made before this boot
mkdir "$T/c.lock"; touch -d "@$((boot - 600))" "$T/c.lock"
timeout 20 bash -c ". '$(dirname "$0")/lib.sh'; take_lock '$T/c.lock' tester 1" >/dev/null
check "no owner, before boot: taken over" '[ -f "$T/c.lock/owner" ]'

# 4. live holder in this boot: the waiter keeps waiting
mkdir "$T/d.lock"; echo "$$ $(date +%s) $boot live-lane" > "$T/d.lock/owner"
timeout 4 bash -c ". '$(dirname "$0")/lib.sh'; take_lock '$T/d.lock' tester 1" >/dev/null; rc=$?
check "live holder: still waiting after 4 s" '[ $rc -eq 124 ] && grep -q live-lane "$T/d.lock/owner"'

# 5. old-style lock made now (an old recipe landing in progress): not taken
mkdir "$T/e.lock"
timeout 4 bash -c ". '$(dirname "$0")/lib.sh'; take_lock '$T/e.lock' tester 1" >/dev/null; rc=$?
check "no owner, this boot: still waiting" '[ $rc -eq 124 ] && [ ! -f "$T/e.lock/owner" ]'

# 6. slots: slot 1 live, slot 2 stale -> slot 2
mkdir "$T/s1.lock" "$T/s2.lock"; echo "$$ $(date +%s) $boot live" > "$T/s1.lock/owner"; echo "$dead $(date +%s) $boot gone" > "$T/s2.lock/owner"
got=$(timeout 20 bash -c ". '$(dirname "$0")/lib.sh'; take_any_lock '$T/s' 2 tester" 2>/dev/null)
check "slots: the stale slot 2 is taken" '[ "$got" = 2 ] && grep -q live "$T/s1.lock/owner"'

# 7. verdict: a run that "succeeded" but left the tip off main must fail (the GPS lane's silent exit 0)
R="$T/repo"; git init -q -b main "$R"; git -C "$R" -c user.name=t -c user.email=t@t commit -q --allow-empty -m base
git -C "$R" checkout -q -b lane; git -C "$R" -c user.name=t -c user.email=t@t commit -q --allow-empty -m work; tip=$(git -C "$R" rev-parse HEAD); git -C "$R" checkout -q main
out=$(gate_verdict "$R" 0 merge land "$tip"); rc=$?
check "verdict: rc 0 but tip not on main -> FAILED, non-zero" '[ $rc -ne 0 ] && echo "$out" | grep -q "^FAILED merge (not on main: $tip)"'
out=$(gate_verdict "$R" 3 build land "$tip"); rc=$?
check "verdict: keeps a killed run's exit 3" '[ $rc -eq 3 ] && echo "$out" | grep -q "^FAILED build"'
git -C "$R" merge -q --no-ff -m land lane
out=$(gate_verdict "$R" 0 main-watch land "$tip"); rc=$?
check "verdict: tip on main -> LANDED <hash>, 0" '[ $rc -eq 0 ] && [ "$out" = "LANDED $(git -C "$R" rev-parse --short main)" ]'
out=$(gate_verdict "$R" 0 merge land); rc=$?
check "verdict: nothing to land -> non-zero" '[ $rc -ne 0 ] && echo "$out" | grep -q "^FAILED"'

# 8. the first gate's owner format "<pid> <taken> <who>": a live one is kept, one taken before this boot is not
mkdir "$T/f.lock"; echo "$$ $(date +%s) v1-live" > "$T/f.lock/owner"
timeout 4 bash -c ". '$(dirname "$0")/lib.sh'; take_lock '$T/f.lock' tester 1" >/dev/null; rc=$?
check "first-gate owner, live: still waiting" '[ $rc -eq 124 ] && grep -q v1-live "$T/f.lock/owner"'
mkdir "$T/g.lock"; echo "$$ $((boot - 900)) v1-old" > "$T/g.lock/owner"
timeout 20 bash -c ". '$(dirname "$0")/lib.sh'; take_lock '$T/g.lock' tester 1" >/dev/null
check "first-gate owner, before boot: taken over" '[ "$(awk "{print \$4}" "$T/g.lock/owner")" = tester ]'
# 9. the first gate reads field 2 as the time taken (takes over past 2700 s): a new owner must look fresh to it
( . "$(dirname "$0")/lib.sh"; take_lock "$T/h.lock" tester 1 )
t2=$(awk '{print $2}' "$T/h.lock/owner")
check "new owner: field 2 is the time taken" '[ $(( $(date +%s) - t2 )) -lt 60 ]'

[ $fails -eq 0 ] && { echo "PASS lock tests"; exit 0; }
echo "$fails lock test(s) failed"; exit 1
