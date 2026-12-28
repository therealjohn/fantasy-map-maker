#!/usr/bin/env bash
# Makes the files of a release in out/release, from programs that are already built.
# Usage: scripts/package.sh 1.2.3
set -euo pipefail
cd "$(dirname "$0")/.."
version="${1:?Name a version, such as 1.2.3}"
built=target/release
name="Fantasy-Map-Maker-$version-windows-x64"
out=out/release

got="$("$built/mapmaker.exe" --version)"
if [ "$got" != "mapmaker $version" ]; then
  echo "The programs say \"$got\", not \"mapmaker $version\". Set the version and build again." >&2
  exit 1
fi

rm -rf "$out"
mkdir -p "$out"
"$built/mapmaker-setup.exe" --pack "$out/$name-setup.exe"

# Unpack the installer into a folder, to be sure that it works. This changes nothing else on the computer.
"$out/$name-setup.exe" --to "$out/portable" --files-only --quiet
[ "$("$out/portable/mapmaker.exe" --version)" = "$got" ]
cmp "$built/mapmaker-editor.exe" "$out/portable/Fantasy Map Maker.exe"

# The portable version is the same programs, without the uninstaller.
rm "$out/portable/Uninstall.exe"
(cd "$out" && pwsh -NoProfile -Command "Compress-Archive -Path 'portable/*' -DestinationPath '$name-portable.zip'")
rm -rf "$out/portable"

(cd "$out" && sha256sum "$name-setup.exe" "$name-portable.zip" > SHA256SUMS.txt)

# The version's section of the changelog becomes the release notes.
awk -v v="$version" '/^## /{on=($2==v); next} on' CHANGELOG.md | sed -e '/./,$!d' > "$out/notes.md"
if [ ! -s "$out/notes.md" ]; then
  echo "See the commits since the last release." > "$out/notes.md"
fi
cat >> "$out/notes.md" <<NOTES

## Download

- **\`$name-setup.exe\`** installs it for you, without administrator rights.
- **\`$name-portable.zip\`** runs without installing.

The installer isn't signed, so Windows may warn you the first time. Choose **More info**, then **Run anyway**.
NOTES
ls -l "$out"
