@echo off
cargo run --release --quiet --manifest-path "%~dp0converter\Cargo.toml" -- %*
