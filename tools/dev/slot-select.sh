# Sourced by mem-run.sh: resolve its Cargo target pool, then choose and lock a slot.
# Needs `dir` (the runner's lock dir). `select_slot "$@"` sets `target` (exporting
# CARGO_TARGET_DIR for a picked slot) and, for a pooled slot, keeps fd 7 (pool
# lock, when this command owns the slot) and fd 8 (use lock, shared) open for the
# command's whole run; mem-run's wrapper closes both for the child.
#
# A command that sets CARGO_TARGET_DIR (in its own `env ...` or in the caller's
# environment) keeps it. Otherwise it gets a free shared dir slot-a..slot-z,
# preferring the one its source tree (git toplevel of the cwd) used last; crates.io
# dependencies stay compiled across worktrees. Cargo trusts mtimes, so a tree whose
# files are older than another tree's build in the same slot would reuse that
# tree's binaries (a false green, seen 2026-11-04). On a tree switch every tracked
# file of the new tree is touched, so its workspace crates rebuild. The lock files
# a-e are the old slot locks, so commands of the previous runner version never
# share a dir with new ones. Existing dirs are reused before a new one is created;
# a new dir is created only when no existing slot is free (owner D127 removed the
# disk floor: free space never refuses a launch; the only refusal is mem-run's
# last-resort exhaustion guard below 20 GiB). Bounds slot proliferation by the
# a..zz names and by real ownership conflicts; it reserves nothing and existing
# dirs keep growing unchecked.
# Never waits for a free slot: with no usable dir the command is refused (slot
# exhaustion, not disk).
#
# Ownership of a pooled slot (<slots>/slot-<l>; its tree is <slot>/.krasnokamen-tree):
# - Pool lock <dir>/<l>, exclusive: the command owns the slot. A picked slot is
#   always owned; an explicit CARGO_TARGET_DIR on a pooled slot takes it when free.
#   A held slot is shared only by a command of the same tree (pin-release's inner
#   build under pin-release's own lock); another tree is refused (exit 75), since
#   two trees in one slot are exactly the false green above.
# - Use lock <dir>/<l>.use: every command on the slot holds it shared for its whole
#   run. An owner holds it exclusively while it re-marks the slot, so a sharer reads
#   the tree only after the switch. A slot is picked, or taken over by another tree,
#   only when nobody holds it, so a same-tree sharer still running after its owner
#   exited keeps the slot. slot-gc deletes only while holding pool and use locks.

# Use wtlib's pool for the runner checkout, not the command's cwd: a build can
# still run from a worktree linked to the pre-migration outer checkout.
slots=${KRASNOKAMEN_SLOT_TARGETS:-$(python3 -IB -c '
import sys
sys.path.insert(0, sys.argv[1])
from wtlib import TARGETS
print(TARGETS)
' "$(dirname "${BASH_SOURCE[0]}")")}

slot_tree() { cat "$1/.krasnokamen-tree" 2>/dev/null; }

slot_switch_tree() {  # $1 = slot dir: re-mark it for this tree (caller holds pool + use exclusively)
  if [ "$(slot_tree "$1")" != "$tree" ]; then
    if git -C "$tree" rev-parse --git-dir >/dev/null 2>&1; then
      (cd "$tree" && git ls-files -z | xargs -0 -r touch -c --)
    fi
    mkdir -p "$1"
    printf '%s\n' "$tree" >"$1/.krasnokamen-tree"
  fi
}

slot_refuse() {  # $1 = letter, $2 = slot dir
  echo "mem-run: slot-$1 is in use by another tree ($(slot_tree "$2")); drop CARGO_TARGET_DIR to get a free slot (exit 75)" >&2
  exit 75
}

slot_try_own() {  # letter, slot path, selection mode; retains both locks on success
  exec 7>"$dir/$1" 8>>"$dir/$1.use"
  if flock -n 7 && flock -x -n 8 &&
    { [ "$3" != warm ] || [ "$(slot_tree "$2")" = "$tree" ]; }; then
    return 0
  fi
  exec 7>&- 8>&-
  return 1
}

select_slot() { slot_select all "$@"; }
# Before GC, never wait, create a slot or claim a foreign tree's cache.
select_warm_slot() { slot_select warm "$@"; }

slot_select() {
  local mode=$1 w l pass picked= attempt real slots_real
  shift
  target=${CARGO_TARGET_DIR:-}
  for w in "$@"; do [[ $w == CARGO_TARGET_DIR=* ]] && target=${w#CARGO_TARGET_DIR=}; done
  tree=$(git rev-parse --show-toplevel 2>/dev/null || pwd)
  mkdir -p "$dir"
  if [ -z "$target" ]; then
    for pass in own existing new; do
      if [ "$mode" = warm ] && [ "$pass" != own ]; then return 1; fi
      for l in {a..z} {a..z}{a..z}; do  # 26 one-letter slots, then two-letter ones
        case $pass in
          own) [ -f "$slots/slot-$l/.krasnokamen-tree" ] && [ "$(slot_tree "$slots/slot-$l")" = "$tree" ] || continue ;;
          existing) [ -d "$slots/slot-$l" ] || continue ;;
          new) [ -d "$slots/slot-$l" ] && continue ;;
        esac
        if slot_try_own "$l" "$slots/slot-$l" "$mode"; then picked=$l; break 2; fi
      done
    done
    # No free space test here: owner D127 removed the disk floor, so the runner never
    # refuses a launch on free space (only real exhaustion below 20 GiB does, in mem-run).
    # This is slot exhaustion: every pooled slot is owned by a running command.
    [ -n "$picked" ] || { echo "mem-run: no free target dir (every pooled slot a..zz is owned); finish or cancel another command (exit 75)" >&2; exit 75; }
    export CARGO_TARGET_DIR="$slots/slot-$picked"
    target=$CARGO_TARGET_DIR
    [ "$mode" = warm ] || slot_switch_tree "$target"
    flock -s 8
    return 0
  fi
  real=$(realpath -m "$target")
  slots_real=$(realpath -m "$slots")
  case $real in
    "$slots_real"/slot-[a-z] | "$slots_real"/slot-[a-z][a-z]) l=${real##*/slot-} ;;
    "$slots_real"/slot-[a-z]/* | "$slots_real"/slot-[a-z][a-z]/*)
      [ "$mode" = warm ] && return 1
      # slot-gc treats it as part of the slot, but no lock would protect it.
      echo "mem-run: CARGO_TARGET_DIR $target is inside pooled ${real#"$slots_real"/}; use the slot itself or drop CARGO_TARGET_DIR (exit 75)" >&2
      exit 75
      ;;
    *) [ "$mode" != warm ]; return ;;  # not a pooled slot: nothing to own
  esac
  if [ "$mode" = warm ]; then
    [ "$(slot_tree "$real")" = "$tree" ] && slot_try_own "$l" "$real" warm || return 1
    flock -s 8
    return 0
  fi
  for attempt in 1 2; do
    exec 7>"$dir/$l" 8>>"$dir/$l.use"
    if flock -n 7; then
      if flock -x -n 8; then
        slot_switch_tree "$real"
        flock -s 8
        return 0
      fi
      flock -s 8  # never blocks: nobody holds it exclusively while we hold the pool lock
      [ "$(slot_tree "$real")" = "$tree" ] && return 0  # a command of this tree still runs on it
      slot_refuse "$l" "$real"
    fi
    exec 7>&-
    # Held: wait while its owner re-marks it (or slot-gc cleans it), then read its tree.
    flock -s -n 8 || { echo "mem-run: slot-$l is being re-marked or cleaned; waiting for it" >&2; flock -s 8; }
    [ "$(slot_tree "$real")" = "$tree" ] && return 0  # share with this tree's owner
    exec 8>&-  # the holder may have been slot-gc, now done: try once more to own it
  done
  slot_refuse "$l" "$real"
}
