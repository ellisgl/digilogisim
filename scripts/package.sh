#!/usr/bin/env bash
# Packs the programs in a folder, with the examples, the guide and the
# source, as the download for a system.
#
#   scripts/package.sh TARGET NAME PROGRAMS
#
# TARGET is the target triple the programs in the folder PROGRAMS are for.
# Makes the folder NAME and packs it, as NAME.zip for Windows (with 7z) and
# NAME.tar.gz for others; the last line printed is the archive's name.
set -euo pipefail
target=$1 name=$2 programs=$3
here=$(dirname "$0")/..
exe=""
[[ $target == *windows* ]] && exe=.exe
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -1)

mkdir "$name"
cp "$programs/dls$exe" "$programs/digilogisim$exe" "$name"/
cp -r "$here"/{README.md,LICENSE,docs,examples} "$name"/
# What a compiled circuit is built from: dls and the editor look for it
# beside themselves.
mkdir -p "$name/source/examples"
cp -r "$here"/{Cargo.toml,Cargo.lock,LICENSE,crates} "$name/source"/
cp -r "$here/examples/plugins" "$name/source/examples"/

# The files of this version and their checksums, by which an update knows
# them from the user's own (crates/dls-gui/src/app/install.rs).
sum=(sha256sum)
command -v sha256sum > /dev/null || sum=(shasum -a 256)
(
    cd "$name"
    find . -type f | sed 's|^\./||' | LC_ALL=C sort > ../"$(basename "$name").files"
    echo "# digilogisim $version $target"
    tr '\n' '\0' < ../"$(basename "$name").files" | xargs -0 "${sum[@]}"
) > "$name.sums"
mv "$name.sums" "$name/files.sha256"
rm "$name.files"

if [[ -n $exe ]]; then
    7z a "$name.zip" "$name" > /dev/null
    echo "$name.zip"
else
    tar czf "$name.tar.gz" "$name"
    echo "$name.tar.gz"
fi
