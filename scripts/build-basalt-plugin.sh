#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
PLUGIN_DIR="$REPO_ROOT/basalt-plugin"
SRC="${BASALT_BDS_SRC:-/tmp/basalt-bds-src}"
URL="${BASALT_BDS_URL:-https://gitlab.com/basalt-software/basalt-bds-software.git}"
REV="$(tr -d '[:space:]' < "$REPO_ROOT/scripts/basalt-bds.rev")"

if [[ ! -f "$PLUGIN_DIR/Cargo.toml" || ! -d "$PLUGIN_DIR/src" || ! -f "$PLUGIN_DIR/basalt_adapter.rs" ]]; then
  printf 'error: basalt-plugin/ must contain Cargo.toml, src/, and basalt_adapter.rs\n' >&2
  exit 1
fi

if [[ ! "$REV" =~ ^[0-9a-f]{40}$ ]]; then
  printf 'error: scripts/basalt-bds.rev must contain one full 40-character commit SHA\n' >&2
  exit 1
fi

mkdir -p "$SRC"
if ! git -C "$SRC" rev-parse --git-dir >/dev/null 2>&1; then
  git init --quiet "$SRC"
fi

if git -C "$SRC" remote get-url origin >/dev/null 2>&1; then
  git -C "$SRC" remote set-url origin "$URL"
else
  git -C "$SRC" remote add origin "$URL"
fi

git -C "$SRC" fetch --quiet --filter=blob:none --depth=1 origin "$REV"
git -C "$SRC" checkout --quiet --force --detach "$REV"

PLUGIN_CRATE="$SRC/crates/bm-basalt-plugin"
rm -rf "$PLUGIN_CRATE/src"
mkdir -p "$PLUGIN_CRATE"
# A raiz do Basalt e um workspace: a copia nao pode conter outro [workspace].
grep -v '^\[workspace\]$' "$PLUGIN_DIR/Cargo.toml" > "$PLUGIN_CRATE/Cargo.toml"
cp -a "$PLUGIN_DIR/src" "$PLUGIN_CRATE/src"
cp "$PLUGIN_DIR/basalt_adapter.rs" "$SRC/crates/basalt-server/src/plugin/basalt_map.rs"

git -C "$SRC" apply --check "$REPO_ROOT/scripts/basalt-bds-plugin.patch"
git -C "$SRC" apply "$REPO_ROOT/scripts/basalt-bds-plugin.patch"

cd "$SRC"
cargo test -p basalt-server basalt_map "$@"
