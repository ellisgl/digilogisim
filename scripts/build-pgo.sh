#!/usr/bin/env bash
# Builds dls and the editor, guided by a profile of them at work, which
# makes the interactive simulator about a tenth faster than a plain
# `cargo build --release`: they are built once to record a profile, run the
# example computers, and are built again with what was learned.
#
#   scripts/build-pgo.sh [TARGET]
#
# TARGET is a target triple this computer can run the programs of; without
# one, its own. The programs end up in target/pgo/TARGET/release. Needs
# Rust's profile tools: rustup component add llvm-tools
set -euo pipefail
cd "$(dirname "$0")/.."

host=$(rustc -vV | sed -n 's/^host: //p')
target=${1:-$host}
exe=""
[[ $target == *windows* ]] && exe=.exe
profdata=$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata
[[ $host == *windows* ]] && profdata=$profdata.exe
[[ -x $profdata ]] || { echo "no llvm-profdata: rustup component add llvm-tools" >&2; exit 1; }

out=$PWD/target/pgo
[[ $host == *windows* ]] && out=$(cygpath -m "$out") # as rustc writes it
profiles=$out/profiles
rm -rf "$profiles"
mkdir -p "$profiles/raw"

# One flag, as it is, whatever is in the path.
build() {
    CARGO_ENCODED_RUSTFLAGS=$1 CARGO_TARGET_DIR=$out \
        cargo build --release --locked --target "$target" -p dls-cli -p dls-gui
}

# Runs a command, and shows what it printed only if it fails.
quietly() {
    "$@" > "$profiles/log.txt" 2>&1 || { cat "$profiles/log.txt" >&2; echo "failed: $*" >&2; exit 1; }
}

echo "== Building the programs that record a profile"
build "-Cprofile-generate=$profiles/raw"

echo "== Running the example computers"
bin=$out/$target/release
export LLVM_PROFILE_FILE="$profiles/raw/%p-%m.profraw"
# The Altair waits for its RUN switch: here it is held.
mkdir "$profiles/altair8800"
cp examples/altair8800/memory.bin "$profiles/altair8800/"
sed 's/"run_key": (kind: Button,/"run_key": (kind: Input(width: 1, initial: "1"),/' \
    examples/altair8800/altair8800.ron > "$profiles/altair8800/altair8800.ron"
grep -q '"run_key": (kind: Input' "$profiles/altair8800/altair8800.ron"
for machine in sap1 ttl8 eprommint micro6502 BE-6502-LCD BE-6502-SER egl80 cosmac_elf i8008 mcs4 altair8800; do
    file=examples/$machine/$machine.ron
    [[ $machine == altair8800 ]] && file=$profiles/altair8800/altair8800.ron
    echo "$machine"
    quietly "$bin/dls$exe" run --until 50ms "$file"
    # Waveforms, and compiling, are a small part of the work.
    quietly "$bin/dls$exe" run --until 1ms --vcd "$profiles/out.vcd" "$file"
    quietly "$bin/dls$exe" compile "$file" --out "$profiles/compiled/$machine"
    "$bin/digilogisim$exe" --measure 1s "$file"
    quietly "$bin/digilogisim$exe" --measure 200ms --panel "$file"
done
quietly "$bin/dls$exe" test examples/*.ron
unset LLVM_PROFILE_FILE
"$profdata" merge -o "$profiles/merged.profdata" "$profiles"/raw/*.profraw
rm -rf "$profiles/raw"
# Cargo sees a new profile only by its name, and would otherwise keep what
# it built with an older one.
profile=$profiles/$(cksum < "$profiles/merged.profdata" | tr ' ' '-').profdata
mv "$profiles/merged.profdata" "$profile"

echo "== Building with the profile"
build "-Cprofile-use=$profile"

echo "== Checking the programs"
quietly "$bin/dls$exe" test examples/*.ron examples/*/*.ron
"$bin/digilogisim$exe" --measure 1s examples/micro6502/micro6502.ron
echo "The programs are in $bin"
