#!/usr/bin/env bash
# The checks that GitHub runs. Its computers have no graphics card, so the processor draws,
# and only the quick picture tests are run. `cargo test --release --workspace` runs them all.
set -euo pipefail
cd "$(dirname "$0")/.."
export MAPMAKER_SOFTWARE=1
cargo clippy --release --workspace --all-targets --locked -- -D warnings
cargo test --release --workspace --lib --bins --locked
cargo test --release --workspace --test same_picture --locked -- filling_covers hidden_layers
cargo build --release --workspace --locked
target/release/mapmaker.exe check maps/aldermark
mkdir -p out
target/release/mapmaker.exe view maps/aldermark --size 1000 --out out/aldermark.png
test -s out/aldermark.png
