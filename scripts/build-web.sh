#!/bin/sh
# Builds the editor for the browser into web/pkg, with wasm-pack
# (cargo install wasm-pack). Serve web/ to try it:
#   python3 -m http.server -d web 8080   (then open http://localhost:8080)
set -e
cd "$(dirname "$0")/.."
wasm-pack build crates/dls-web --release --target web --no-typescript --no-pack --out-dir ../../web/pkg
