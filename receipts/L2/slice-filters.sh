#!/bin/bash
set -o pipefail
cd /run/media/kaiserroman/games/solaris-work/solaris
rc_all=0
run() { name=$1; shift; echo "== $name: $*"; "$@" > "/tmp/k-slice-tests/$name.log" 2>&1; rc=$?; grep -E '^test result' "/tmp/k-slice-tests/$name.log" | tail -1; echo "$name rc=$rc"; [ $rc -ne 0 ] && rc_all=1; }
run core-blueprint cargo test -p mc-core --lib blueprint
run core-species cargo test -p mc-core --lib species_tests
run crate-blueprint cargo test -p mc-blueprint --lib
run mc-data-light cargo test -p mc-data --lib block_light
run mc-world-light cargo test -p mc-world --lib light
run mc-edge-startup cargo test -p mc-edge --lib startup_data
echo "ALL_RC=$rc_all"
