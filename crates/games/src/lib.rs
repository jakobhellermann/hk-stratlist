//! The games the site covers, as configured in `games.json`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

/// The repository root, which holds `games.json` and `data/`.
fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("games crate lives in <root>/crates/games")
}

#[derive(Deserialize)]
struct Config {
    games: Vec<Game>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Game {
    pub slug: String,
    /// Install directory name under `steamapps/common`.
    pub steam_dir: String,
    #[serde(default)]
    pub tags: TagRules,
    /// Room parent path below the map root (`Undersea/Bay_Mansion`) -> `[dx, dy]`.
    #[serde(default)]
    pub map_offsets: BTreeMap<String, [f64; 2]>,
}

/// How the community's spellings of tags map to canonical ones.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TagRules {
    /// Canonical tag -> variants that mean the same thing (lowercase, `_` and `-` already turned into spaces).
    #[serde(default)]
    pub synonyms: BTreeMap<String, Vec<String>>,
    /// Misspelled or area-named room-code prefix -> scene prefix.
    #[serde(default)]
    pub room_typos: BTreeMap<String, String>,
    /// Room-code prefix of numbered rooms -> the community's short prefix (`dust_maze_02` -> `m2`).
    #[serde(default)]
    pub room_nicknames: BTreeMap<String, String>,
}

impl Game {
    pub fn load(slug: &str) -> Result<Game> {
        let path = root().join("games.json");
        let config: Config = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?,
        )
        .with_context(|| format!("parsing {}", path.display()))?;
        config
            .games
            .into_iter()
            .find(|game| game.slug == slug)
            .with_context(|| format!("no game {slug:?} in {}", path.display()))
    }

    pub fn data_dir(&self) -> PathBuf {
        root().join("data").join(&self.slug)
    }

    /// Files served by the site as-is.
    pub fn public_dir(&self) -> PathBuf {
        root().join("data/public").join(&self.slug)
    }
}
