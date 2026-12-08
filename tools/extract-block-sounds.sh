#!/usr/bin/env bash
# Project vanilla 26.3 BlockState SoundType facts into the embedded step index.
set -euo pipefail
REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BUNDLE_JAR="${1:-$REPO_ROOT/.analysis/server.jar}"
OUT_JSON="${2:-$REPO_ROOT/crates/mc-data/data/block_step_sounds_26_3.json}"
JAVA="${JAVA:-$REPO_ROOT/.analysis/java/current/bin/java}"
if [[ ! -x "$JAVA" ]]; then JAVA="$(command -v java || true)"; fi
JAVAC="${JAVA%/java}/javac"
if [[ ! -f "$BUNDLE_JAR" || ! -x "$JAVA" || ! -x "$JAVAC" ]]; then
  echo "extract block sounds: need vanilla bundle $BUNDLE_JAR and Java/Javac 25 ($JAVA)" >&2
  exit 1
fi
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
unzip -qo "$BUNDLE_JAR" -d "$TMP/bundle"
INNER_JAR="$(find "$TMP/bundle/META-INF/versions" -name 'server-*.jar' -print -quit)"
if [[ -z "$INNER_JAR" ]]; then
  echo "extract block sounds: no inner server jar in $BUNDLE_JAR" >&2
  exit 1
fi
LIB_CP="$(find "$TMP/bundle/META-INF/libraries" -name '*.jar' | paste -sd:)"
CP="$INNER_JAR:$LIB_CP"
mkdir -p "$TMP/classes" "$(dirname "$OUT_JSON")"
"$JAVAC" -d "$TMP/classes" -cp "$CP" "$REPO_ROOT/tools/extract-block-sounds/BlockSoundExtractor.java"
"$JAVA" -Xmx512m -cp "$TMP/classes:$CP" BlockSoundExtractor "$OUT_JSON"
