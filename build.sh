#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")"

JOBS="${CARGO_BUILD_JOBS:-4}"
TARGET_DIR="target"
BIN_RELEASE="$TARGET_DIR/release/tau"
BIN_DEBUG="$TARGET_DIR/debug/tau"

usage() {
  cat <<'EOF'
Usage: ./build.sh [release|debug|local|install|check|clean]

Commands:
  release  Build the stripped release binary (default)
  debug    Build the debug binary
  local    Build, then make 'tau' run this folder's build (link in ~/.local/bin)
  install  Install the 'tau' binary to ~/.cargo/bin
  check    Run rustfmt check, clippy (-D warnings), and unit tests
  clean    Remove Cargo build artifacts (target/)

Environment:
  CARGO_BUILD_JOBS  Parallel Cargo jobs (default: 4)
  CARGO_NET_OFFLINE Set to true to build strictly offline
EOF
}

require_cargo() {
  if ! command -v cargo >/dev/null 2>&1; then
    echo "error: cargo not found in PATH" >&2
    exit 1
  fi
}

check_disk() {
  local avail_kb
  avail_kb=$(df -Pk . | awk 'NR==2 {print $4}')
  if [[ -n "$avail_kb" && "$avail_kb" -lt 2097152 ]]; then
    echo "error: less than 2 GB free disk space; free space or run './build.sh clean'" >&2
    exit 1
  fi
  if [[ -d "$TARGET_DIR" ]]; then
    local target_kb
    target_kb=$(du -sk "$TARGET_DIR" | awk '{print $1}')
    if [[ -n "$target_kb" && "$target_kb" -gt 1572864 ]]; then
      echo "warning: target/ exceeds 1.5 GB; consider running './build.sh clean'" >&2
    fi
  fi
}

cmd="${1:-release}"
case "$cmd" in
  release)
    require_cargo
    check_disk
    cargo build -j "$JOBS" --release
    echo "Built: $BIN_RELEASE ($(du -h "$BIN_RELEASE" | awk '{print $1}'))"
    ;;
  debug)
    require_cargo
    check_disk
    cargo build -j "$JOBS"
    echo "Built: $BIN_DEBUG ($(du -h "$BIN_DEBUG" | awk '{print $1}'))"
    ;;
  local)
    require_cargo
    check_disk
    link_dir="$HOME/.local/bin"
    link="$link_dir/tau"
    if [[ -e "$link" && ! -L "$link" ]]; then
      echo "error: $link already exists and is not a link; move it away first" >&2
      exit 1
    fi
    cargo build -j "$JOBS" --release
    mkdir -p "$link_dir"
    ln -sfn "$PWD/$BIN_RELEASE" "$link"
    echo "Linked: $link -> $PWD/$BIN_RELEASE"
    found="$(command -v tau || true)"
    if [[ "$found" == "$link" ]]; then
      echo "Run: tau"
    elif [[ -n "$found" ]]; then
      echo "warning: 'tau' runs $found instead; put $link_dir earlier in your PATH" >&2
    else
      echo "warning: add $link_dir to your PATH, then run: tau" >&2
    fi
    ;;
  install)
    require_cargo
    check_disk
    cargo install --path . --locked -j "$JOBS"
    echo "Installed: tau (ensure ~/.cargo/bin is in your PATH)"
    ;;
  check)
    require_cargo
    check_disk
    cargo fmt --check
    cargo clippy -j "$JOBS" --all-targets -- -D warnings
    cargo test -j "$JOBS"
    ;;
  clean)
    require_cargo
    cargo clean
    ;;
  -h|--help|help)
    usage
    ;;
  *)
    echo "error: unknown command '$cmd'" >&2
    usage >&2
    exit 1
    ;;
esac
