#!/usr/bin/env bash
# Makes the npm packages from the release archives.
# Usage: npm/build.sh <folder with picrg-*.tar.gz> <output folder>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
archives=$(cd "$1" && pwd)
mkdir -p "$2" && out=$(cd "$2" && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/../Cargo.toml" | head -1)

shared='"license": "MIT AND Apache-2.0", "repository": "github:MohibShaikh/picrg", "homepage": "https://github.com/MohibShaikh/picrg#readme"'
optional=""
# Release name, then Node's names for the same system and chip.
while read -r build os cpu; do
  archive="$archives/picrg-$build.tar.gz"
  [ -f "$archive" ] || continue
  name="picrg-$os-$cpu"
  mkdir -p "$out/$name"
  tar -xzf "$archive" -C "$out/$name"
  echo "The $os-$cpu program for [picrg](https://www.npmjs.com/package/picrg-cli). Install that instead." > "$out/$name/README.md"
  echo "{ \"name\": \"$name\", \"version\": \"$version\", \"description\": \"picrg for $os-$cpu\", \"os\": [\"$os\"], \"cpu\": [\"$cpu\"], $shared }" > "$out/$name/package.json"
  optional+="${optional:+, }\"$name\": \"$version\""
done <<'LIST'
linux-x64 linux x64
linux-arm64 linux arm64
macos-arm64 darwin arm64
windows-x64 win32 x64
LIST

mkdir -p "$out/picrg-cli"
cp "$here/picrg.js" "$here/../README.md" "$here/../LICENSE" "$out/picrg-cli/"
# npm shows the README without the repository's files, so its images need full links.
sed -i 's#src="assets/#src="https://raw.githubusercontent.com/MohibShaikh/picrg/main/assets/#' "$out/picrg-cli/README.md"
echo "{ \"name\": \"picrg-cli\", \"version\": \"$version\", \"description\": \"Find any screenshot by the words in it. Like ripgrep, for images.\", \"bin\": { \"picrg\": \"picrg.js\" }, \"files\": [\"picrg.js\"], \"engines\": { \"node\": \">=18\" }, \"keywords\": [\"ocr\", \"grep\", \"ripgrep\", \"screenshots\", \"search\", \"images\", \"cli\"], $shared, \"optionalDependencies\": { $optional } }" > "$out/picrg-cli/package.json"
