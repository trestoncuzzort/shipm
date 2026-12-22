#!/usr/bin/env bash
# build-static.sh DIR: builds the released program, DIR/shipm-VERSION-x86_64-linux.
#
# The same commit gives the same bytes in any folder, for the same Rust, gcc,
# binutils and glibc. release.yml builds twice and compares.
set -euo pipefail

RUST_VERSION=1.100.1

out="$1"
cd "$(dirname "${BASH_SOURCE[0]}")/.."
root="$PWD"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
target=x86_64-unknown-linux-gnu

export RUSTUP_TOOLCHAIN="$RUST_VERSION"
if ! rustc --version >/dev/null 2>&1; then
  rustup toolchain install "$RUST_VERSION" --profile minimal --no-self-update
fi

# What the bytes depend on besides the commit: the first thing to compare
# when two builds differ.
rustc --version
gcc --version | sed -n 1p
ld --version | sed -n 1p
ldd --version | sed -n 1p

# crt-static puts glibc in the program, so it needs no library on the machine
# it runs on. The path flags keep this machine's folders out of it.
unset CARGO_ENCODED_RUSTFLAGS
export RUSTFLAGS="-C target-feature=+crt-static -C strip=symbols --remap-path-prefix=$root=/shipm --remap-path-prefix=$cargo_home=/cargo"
export CFLAGS="-ffile-prefix-map=$root=/shipm -ffile-prefix-map=$cargo_home=/cargo"
build="$(mktemp -d)"
trap 'rm -rf "$build"' EXIT
cargo build --release --locked --target "$target" --target-dir "$build"

program="$build/$target/release/shipm"
if readelf --program-headers "$program" | grep INTERP >/dev/null; then
  echo "the program is not static" >&2
  exit 1
fi
version="$("$program" --version)"
name="shipm-${version#shipm }-x86_64-linux"
install -D -m 755 "$program" "$out/$name"
(cd "$out" && sha256sum "$name")
