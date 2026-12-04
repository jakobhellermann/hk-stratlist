#!/usr/bin/env bash
# usage: refresh.sh <game> [out]
# Re-signs the attachment links of data/<game>/strats.json, which expire after ~24h, and writes the
# result to out (default: in place). Needs DISCORD_BOT_TOKEN.
set -euo pipefail

game=$1
data=data/$game/strats.json
out=${2:-$data}
max_attempts=10

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
: >"$tmp/refreshed.jsonl"

# refresh-urls takes at most 50 links per request
jq -c '[.posts[].attachments[].url | sub("\\?.*"; "")] | unique | range(0; length; 50) as $i | .[$i:$i + 50]' "$data" |
	while read -r batch; do
		attempt=1
		until curl -sS --fail-with-body -X POST https://discord.com/api/v10/attachments/refresh-urls \
			-H "Authorization: Bot $DISCORD_BOT_TOKEN" -H "Content-Type: application/json" \
			-H "User-Agent: DiscordBot (hk-stratlist, 0.1)" \
			--data "{\"attachment_urls\": $batch}" >"$tmp/batch.json"; do
			echo "refresh-urls failed (attempt $attempt): $(cat "$tmp/batch.json")" >&2
			if [ "$attempt" -ge "$max_attempts" ]; then
				exit 1
			fi
			attempt=$((attempt + 1))
			# on 429 the body says how long to wait, in seconds
			sleep "$(jq -r '.retry_after // 2' "$tmp/batch.json" 2>/dev/null || echo 2)"
		done
		jq -c '.refreshed_urls[]' "$tmp/batch.json" >>"$tmp/refreshed.jsonl"
	done

jq --slurpfile refreshed "$tmp/refreshed.jsonl" '
    ($refreshed | map({key: (.original | sub("\\?.*"; "")), value: .refreshed}) | from_entries) as $fresh
    | .posts[].attachments[] |= (.url = ($fresh[.url | sub("\\?.*"; "")]
        // error("not refreshed: \(.url)")))' "$data" >"$tmp/out.json"
mkdir -p "$(dirname "$out")"
mv "$tmp/out.json" "$out"
echo "refreshed $(wc -l <"$tmp/refreshed.jsonl") attachment links"
