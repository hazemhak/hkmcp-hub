#!/usr/bin/env bash
# Saves the full Git history as one file: scripts/bundle.sh <folder>
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "$1"
git bundle create "$1/hkmcp-hub.bundle.new" --all
git bundle verify -q "$1/hkmcp-hub.bundle.new"
mv "$1/hkmcp-hub.bundle.new" "$1/hkmcp-hub.bundle"
