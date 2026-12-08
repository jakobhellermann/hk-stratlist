#!/usr/bin/env bash
# usage: export.sh <game>
# Downloads the game's #strats channel from the hk-strats-export repository into data/<game>/export/.
set -euo pipefail

game=$1
base=https://raw.githubusercontent.com/DUUScarlet/hk-strats-export/main
out=data/$game/export
channel=$(jq -er --arg slug "$game" '.games[] | select(.slug == $slug) | .channel' games.json)

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

curl -sS --fail "$base/index.json" -o "$tmp/index.json"
file=$(jq -er --arg id "$channel" '.channels[] | select(.id == $id) | .file' "$tmp/index.json")
curl -sS --fail "$base/$file" -o "$tmp/strats.json"
if ! jq -e 'length > 0' "$tmp/strats.json" >/dev/null; then
	echo "no messages in $base/$file" >&2
	exit 1
fi

mkdir -p "$out"
mv "$tmp/index.json" "$tmp/strats.json" "$out/"
echo "downloaded $(jq length "$out/strats.json") messages"
