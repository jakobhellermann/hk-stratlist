set dotenv-load

games := `jq -r '[.games[].slug] | join(" ")' games.json`

_default:
    just --list

# check out the data branch as a separate workspace in data/
setup-workspace:
    jj bookmark track data@origin
    jj workspace root --name data >/dev/null 2>&1 || jj workspace add data -r data

# download the current export and regenerate data
update game: && (data game)
    scripts/export.sh {{ game }}

# strats.json, map.json and media previews
data game:
    cargo run --release -p stratlist -- {{ game }}
    jj -R data workspace update-stale

# room layout, loadable scenes and map sprites from the installed game (pass its directory if not the default Steam one)
[positional-arguments]
map game *game_dir:
    shift && cargo run --release -p map-export --bin {{ game }} -- "$@"

# re-sign the attachment links of a game's strats.json (they expire after ~24h)
refresh game out=("data/" + game + "/strats.json"):
    scripts/refresh.sh {{ game }} {{ out }}

# refresh the attachment links of every game
refresh-all:
    for game in {{ games }}; do just refresh "$game" || exit; done

# refreshed copies of every strats.json in web/.dev-data
refresh-dev:
    for game in {{ games }}; do just refresh "$game" "web/.dev-data/$game/strats.json" || exit; done

dev:
    cd web && STRATS_DIR=.dev-data pnpm dev

# regenerate the data of every game and build the site
build:
    for game in {{ games }}; do just data "$game" || exit; done
    cd web && pnpm build

preview: build
    cd web && pnpm preview

# push the data branch and rebuild the site
publish:
    jj -R data git push -b data
    gh workflow run pages.yml
