#!/usr/bin/env bash
# Run one of Torch's Rust build tools, compiling it with rustc on first use.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
NAME="${1:?usage: tools/rs_tool.sh <tool> [args...]}"
shift
SRC="$ROOT/tools/$NAME.rs"
BIN="$ROOT/tools/.cache/$NAME"
if [[ ! -x "$BIN" || "$SRC" -nt "$BIN" || ( -f "$ROOT/tools/wasm_common.rs" && "$ROOT/tools/wasm_common.rs" -nt "$BIN" ) ]]; then
  mkdir -p "$ROOT/tools/.cache"
  RUSTC="${RUSTC:-$(command -v rustc || true)}"
  if [[ -z "$RUSTC" && -x "${CARGO_HOME:-$HOME/.cargo}/bin/rustc" ]]; then
    RUSTC="${CARGO_HOME:-$HOME/.cargo}/bin/rustc"
  fi
  [[ -n "$RUSTC" ]] || { echo "rustc not found" >&2; exit 127; }
  "$RUSTC" -O --edition=2021 "$SRC" -o "$BIN" >&2
fi
TORCH_ROOT="$ROOT" exec "$BIN" "$@"
