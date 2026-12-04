use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{Context, Result};
use games::{Game, TagRules};
use serde::Serialize;
use serde::de::DeserializeOwned;

use discord::{Export, Message, Reaction};
use map::Map;
use parser::{ParsedPost, is_roomlike, parse_content};

mod discord;
mod map;
mod media;
mod normalize;
mod parser;

#[derive(Serialize)]
struct Strats<'a> {
    /// When the messages were last fetched from Discord.
    updated: &'a str,
    /// Author user id -> nickname in their newest message, so renames apply to older posts too.
    authors: BTreeMap<&'a str, &'a str>,
    /// Canonical tag -> variants normalized into it.
    aliases: BTreeMap<String, Vec<String>>,
    posts: Vec<Post<'a>>,
}

#[derive(Serialize)]
struct Post<'a> {
    id: &'a str,
    /// Permalink to the message in Discord.
    link: String,
    /// Author's user id, see [`Strats::authors`].
    author: &'a str,
    date: &'a str,
    /// Room (scene) names.
    rooms: Vec<&'a str>,
    /// Tags that are not known rooms.
    tags: Vec<String>,
    prose: Option<String>,
    attachments: Vec<media::Attachment<'a>>,
    reactions: &'a [Reaction],
}

fn main() -> Result<()> {
    let slug = std::env::args().nth(1).context("usage: stratlist <game>")?;
    let game = Game::load(&slug)?;
    let data_dir = game.data_dir();
    let public_dir = game.public_dir();

    let export: Export = read_json(&data_dir.join("export/strats.json"))?;
    let map = Map::load(&data_dir)?;

    let tagged: Vec<(&Message, ParsedPost)> = export
        .messages
        .iter()
        .filter_map(|msg| Some((msg, parse_content(&msg.plain_content())?)))
        .collect();

    let mut media = media::Cache::open(&data_dir.join("media.json"), &public_dir)?;
    media.fill(tagged.iter().flat_map(|(msg, _)| &msg.attachments))?;

    let mut posts: Vec<Post> = tagged
        .into_iter()
        .map(|(msg, parsed)| post(&export, msg, parsed, &map, &game.tags, &media))
        .collect();

    let space_variants =
        normalize::space_variants(posts.iter().flat_map(|p| p.tags.iter().map(String::as_str)));
    for post in &mut posts {
        let mut tags = Vec::new();
        for tag in post.tags.drain(..) {
            push_unique(&mut tags, space_variants.get(&tag).cloned().unwrap_or(tag));
        }
        post.tags = tags;
    }

    print_report(export.messages.len(), &posts, &map.orphans);

    let strats = Strats {
        updated: &export.exported_at,
        authors: newest_nicknames(&export.messages, &posts),
        aliases: aliases(&game.tags, space_variants),
        posts,
    };
    write(
        &data_dir.join("strats.json"),
        serde_json::to_string_pretty(&strats)?,
    )?;
    map.check_sprites(&public_dir.join("map"), &game.slug)?;
    write(
        &data_dir.join("map.json"),
        serde_json::to_string(&map.rooms)?,
    )?;
    println!("\nwrote {}/{{strats,map}}.json", data_dir.display());

    Ok(())
}

fn post<'a>(
    export: &Export,
    msg: &'a Message,
    parsed: ParsedPost,
    map: &'a Map,
    rules: &TagRules,
    media: &media::Cache,
) -> Post<'a> {
    let mut rooms = Vec::new();
    let mut tags = Vec::new();
    for tag in parsed.tags {
        match map.room(&tag, rules) {
            Some(room) => push_unique(&mut rooms, room),
            None => push_unique(&mut tags, normalize::normalize_tag(&tag, rules)),
        }
    }

    Post {
        id: &msg.id,
        link: export.link(msg),
        author: &msg.author.id,
        date: &msg.timestamp,
        rooms,
        tags,
        prose: parsed.prose.map(|p| export.link_channel_mentions(&p)),
        attachments: msg
            .attachments
            .iter()
            .map(|a| media.attachment(a))
            .collect(),
        reactions: &msg.reactions,
    }
}

/// Messages are in chronological order, so later nicknames win.
fn newest_nicknames<'a>(messages: &'a [Message], posts: &[Post<'a>]) -> BTreeMap<&'a str, &'a str> {
    let nicknames: HashMap<&str, &str> = messages
        .iter()
        .map(|m| (m.author.id.as_str(), m.author.nickname.as_str()))
        .collect();
    posts
        .iter()
        .map(|p| (p.author, nicknames[p.author]))
        .collect()
}

/// Canonical tag -> its synonyms from `rules` and its space variants.
fn aliases(
    rules: &TagRules,
    space_variants: BTreeMap<String, String>,
) -> BTreeMap<String, Vec<String>> {
    let mut aliases = rules.synonyms.clone();
    for (variant, canonical) in space_variants {
        aliases.entry(canonical).or_default().push(variant);
    }
    aliases
}

fn print_report(total: usize, posts: &[Post], orphans: &[String]) {
    let mut tag_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for tag in posts.iter().flat_map(|p| &p.tags) {
        *tag_counts.entry(tag).or_default() += 1;
    }
    // Rooms are matched before tags are kept, so room-like tags are unknown rooms.
    let mut unmatched: Vec<(&str, usize)> = tag_counts
        .iter()
        .filter(|(tag, _)| is_roomlike(tag))
        .map(|(tag, count)| (*tag, *count))
        .collect();
    unmatched.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));

    println!("messages total:        {total}");
    println!("messages with tags:    {}", posts.len());
    println!(
        "  without known room:  {}",
        posts.iter().filter(|p| p.rooms.is_empty()).count()
    );
    println!("distinct tags:         {}", tag_counts.len());

    println!("\nroom-like tags that are not a known room:");
    for (tag, count) in &unmatched {
        println!("  {tag:24} {count}");
    }

    println!("\nmap entries without a loadable scene (kept as own rooms):");
    for name in orphans {
        println!("  {name}");
    }
}

fn push_unique<T: PartialEq>(items: &mut Vec<T>, item: T) {
    if !items.contains(&item) {
        items.push(item);
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let contents =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&contents).with_context(|| format!("parsing {}", path.display()))
}

fn write(path: &Path, contents: String) -> Result<()> {
    std::fs::write(path, contents).with_context(|| format!("writing {}", path.display()))
}
