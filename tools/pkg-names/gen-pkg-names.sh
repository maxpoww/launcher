#!/usr/bin/env bash
# Regenerate crates/daemon/assets/pkg-names.tsv: THE APPS' OWN NAMES in the
# languages the shell speaks, for the Install section (Max, 2026-12-13: a
# search for "buscaminas" found cargo-c, rdiff-backup and bingo, and never
# GNOME Mines — the index only knows nixpkgs' English names and descriptions).
#
# Each app's name and search keywords as its own translators wrote them (its
# .desktop file and metainfo, gathered by AppStream): Flathub's catalogue and
# Debian's (DEP-11, the stable release's main), matched to a nixpkgs package
# by the desktop file both launch — never by a name that merely looks alike —,
# and the well-known apps no desktop file finds by aliases.tsv (a curated
# claim: firefox is org.mozilla.firefox).
#
# Vendored (as the popularity table is): fetched once here, read by the dock
# from its binary — the dock itself goes on no network.
#
# The words are their authors' and translators', not the dock's:
# crates/daemon/assets/pkg-names.NOTICE.md says under which terms, and this
# script writes pkg-names.sources.tsv beside the table (where each app's came
# from). A regeneration that changes the counts: put the new ones in the notice.
#
#   tools/pkg-names/gen-pkg-names.sh [index.tsv]
#     index: a waverunner nixpkgs index WITH desktop stems (the flake's
#     package-index, or Golem's; default: $WAVERUNNER_PKG_INDEX, else the
#     newest one in the store) — the dev box's own cache has none.
#   DEBIAN_SUITE=… picks Debian's release (default trixie);
#   PKG_NAMES_SINGLE=1 lists the packages named by their one desktop file.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
INDEX="${1:-${WAVERUNNER_PKG_INDEX:-}}"
if [ -z "$INDEX" ]; then
  INDEX="$(ls -t /nix/store/*-waverunner-package-index/share/waverunner/nixpkgs-index.tsv \
    /nix/store/*-golem-package-index/share/waverunner/nixpkgs-index.tsv 2>/dev/null | head -1)"
fi
[ -n "$INDEX" ] && [ -f "$INDEX" ] || { echo "no nixpkgs index with desktop stems found; pass one" >&2; exit 2; }
OUT="$REPO/crates/daemon/assets/pkg-names.tsv"
DEBIAN_SUITE="${DEBIAN_SUITE:-trixie}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

echo ">> fetching Flathub's AppStream catalogue" >&2
curl -fsSL https://dl.flathub.org/repo/appstream/x86_64/appstream.xml.gz -o "$tmp/flathub.xml.gz"
echo ">> fetching Debian's ($DEBIAN_SUITE main) DEP-11 components" >&2
curl -fsSL "https://deb.debian.org/debian/dists/$DEBIAN_SUITE/main/dep11/Components-amd64.yml.gz" -o "$tmp/debian.yml.gz"
python3 -I "$HERE/gen_pkg_names.py" "$tmp/flathub.xml.gz" "$tmp/debian.yml.gz" "$INDEX" "$OUT" "$HERE/aliases.tsv"
