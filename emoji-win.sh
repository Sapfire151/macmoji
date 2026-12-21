#!/bin/sh
exec cargo run --release --quiet --manifest-path "$(dirname "$0")/converter/Cargo.toml" -- "$@"
