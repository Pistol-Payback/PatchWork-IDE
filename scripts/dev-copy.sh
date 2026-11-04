#!/usr/bin/env sh
# PatchWork building itself: configure an installed build of PatchWork (New, or Base after a
# promote) as a test copy. The `patchwork` repository's `install` step runs this after Rebuild
# installs New (patchwork.workspace.json); promote.sh runs it on Base. It works through the
# copy's own CLI, so only the copy's data folder changes, never the user's.
#
#   dev-copy.sh <installed folder> [<patchwork.workspace.json>]
set -eu
copy="$1"
workspace="${2:-}"
cli="$copy/patchwork"
[ -x "$cli" ] || { echo "$cli is missing: this is not an installed PatchWork build" >&2; exit 1; }
plugins="$copy/plugins"

# Its own plugins, never the repositories' freshly built ones; the Work Space it opens is kept
# once set (it is the user's choice), named here only for a new copy, or when the copy still
# names the retired patchwork.workspace.acf (ADR 0018 amendment 1).
prefs=$("$cli" call patchwork:preferences)
if echo "$prefs" | grep -q '"workspace":"' && ! echo "$prefs" | grep -q 'patchwork\.workspace\.acf"'; then
    "$cli" call patchwork:preferences --arg "pluginDirs=$plugins" >/dev/null
elif [ -n "$workspace" ]; then
    "$cli" call patchwork:preferences --arg "pluginDirs=$plugins" --arg "workspace=$workspace" >/dev/null
else
    "$cli" call patchwork:preferences --arg "pluginDirs=$plugins" >/dev/null
fi

# The Rebuild click is the consent for the plugin code this build produced, by its exact
# bytes, in this copy's own store only.
for manifest in "$plugins"/*/plugin.json; do
    [ -f "$manifest" ] || continue
    grep -Eq '"kind": *"(native|languagePack)"' "$manifest" || continue
    id=$(sed -n 's/^ *"id": *"\([^"]*\)".*/\1/p' "$manifest" | head -n 1)
    "$cli" plugins allow "$id" >/dev/null
    echo "allowed $id in $copy"
done
echo "configured $copy"
