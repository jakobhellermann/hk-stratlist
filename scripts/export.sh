#!/usr/bin/env bash
# usage: export.sh <game>
# Fetches the game's #strats channel into data/<game>/export/strats.json: only messages newer than
# the last exported one, or the whole channel if there is no export yet. Needs DISCORD_TOKEN.
set -euo pipefail

game=$1
strats=data/$game/export/strats.json
channel=$(jq -er --arg slug "$game" '.games[] | select(.slug == $slug) | .channel' games.json)
# AUR and nixpkgs name the binary differently
exporter=$(command -v discord-chat-exporter-cli || echo discordchatexporter-cli)

if [ ! -e "$strats" ]; then
	mkdir -p "$(dirname "$strats")"
	"$exporter" export -c "$channel" -f Json -o "$strats"
	exit
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# ids are snowflakes beyond float precision, so they compare as (length, string)
last=$(jq -r '.messages | max_by(.id | [length, .]) | .id' "$strats")
"$exporter" export -c "$channel" -f Json --after "$last" -o "$tmp/new.json"

# merge by message id, the newer export wins
jq -s '.[0] + {
    messages: ((.[0].messages + .[1].messages) | group_by(.id) | map(last) | sort_by(.id | [length, .])),
    exportedAt: .[1].exportedAt,
  } | .messageCount = (.messages | length)' "$strats" "$tmp/new.json" >"$tmp/merged.json"
mv "$tmp/merged.json" "$strats"
echo "added $(jq '.messages | length' "$tmp/new.json") messages after $last"
