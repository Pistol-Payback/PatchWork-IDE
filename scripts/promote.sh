#!/usr/bin/env sh
# PatchWork building itself: make the installed build (New) the trusted Base, the copy to run the
# IDE from while New is rebuilt (so a broken New can always be rebuilt). Development tooling,
# not a PatchWork feature.
#
#   promote.sh [<output root>]   (default: ../PatchWork-Test, the Work Space's `tests`)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "${1:-$here/../../PatchWork-Test}" && pwd)
new="$root/New"
base="$root/Base"
[ -f "$root/.patchwork-test" ] || { echo "$root is not a PatchWork output root" >&2; exit 1; }
[ -f "$new/build.json" ] || { echo "$new holds no installed build" >&2; exit 1; }
rm -rf "$base"
cp -R "$new" "$base"
sh "$here/dev-copy.sh" "$base"
echo "promoted $(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' "$base/build.json" | head -n 1) to $base"
