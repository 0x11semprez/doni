#!/usr/bin/env bash
set -euo pipefail

echo "=== Pre-push check ==="

echo "Running cargo fmt --check..."
cargo fmt --check || { echo "FAIL: cargo fmt"; exit 1; }

echo "Running cargo clippy..."
cargo clippy -- -D warnings || { echo "FAIL: clippy"; exit 1; }

echo "Running cargo test..."
cargo test || { echo "FAIL: tests"; exit 1; }

echo "=== All checks passed ==="
