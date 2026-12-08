//! A channel export of hk-strats-export

use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use anyhow::{Error, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::media;

#[derive(Deserialize)]
pub struct Index {
    pub updated_at: String,
}

#[derive(Deserialize)]
#[serde(try_from = "RawMessage")]
pub struct Message {
    pub id: String,
    pub timestamp: String,
    pub author: User,
    pub content: String,
    /// `content` with mentions resolved to names and without markdown.
    text: String,
    /// Channel and thread id -> name.
    channels: HashMap<String, String>,
    /// Permalink to the message in Discord.
    pub link: String,
    pub attachments: Vec<media::Source>,
    pub reactions: Vec<Reaction>,
}

pub struct User {
    pub id: String,
    /// Display name.
    pub name: String,
}

#[derive(Serialize)]
pub struct Reaction {
    emoji: Emoji,
    count: u32,
}

#[derive(Serialize)]
struct Emoji {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    /// The emoji itself for unicode emoji.
    name: String,
}

#[derive(Deserialize)]
struct RawMessage {
    id: String,
    timestamp: String,
    author: String,
    author_id: String,
    content: String,
    text: String,
    channel_mentions: Vec<RawChannel>,
    attachments: Vec<RawAttachment>,
    reactions: Vec<RawReaction>,
    url: String,
}

#[derive(Deserialize)]
struct RawChannel {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct RawAttachment {
    id: String,
    filename: String,
    url: String,
}

#[derive(Deserialize)]
struct RawReaction {
    emoji: String,
    emoji_id: Option<String>,
    count: u32,
}

impl TryFrom<RawMessage> for Message {
    type Error = Error;

    fn try_from(raw: RawMessage) -> Result<Self, Error> {
        let channels: HashMap<String, String> = raw
            .channel_mentions
            .into_iter()
            .map(|c| (c.id, c.name))
            .collect();
        let unnamed = raw
            .content
            .match_indices("<#")
            .filter_map(|(i, _)| channel_mention(&raw.content[i..]))
            .find(|id| !channels.contains_key(*id));
        if let Some(id) = unnamed {
            bail!("no name for channel <#{id}> in {}", raw.url);
        }

        Ok(Message {
            id: raw.id,
            timestamp: raw.timestamp,
            author: User {
                id: raw.author_id,
                name: raw.author,
            },
            content: raw.content,
            text: raw.text,
            channels,
            link: raw.url,
            attachments: raw
                .attachments
                .into_iter()
                .map(|a| media::Source {
                    id: a.id,
                    url: a
                        .url
                        .split_once('?')
                        .map_or(&*a.url, |(unsigned, _)| unsigned)
                        .to_owned(),
                    name: a.filename,
                })
                .collect(),
            reactions: raw
                .reactions
                .into_iter()
                .map(|r| Reaction {
                    emoji: Emoji {
                        id: r.emoji_id,
                        name: r.emoji,
                    },
                    count: r.count,
                })
                .collect(),
        })
    }
}

/// Names of mentioned users, read off where the export resolved them.
pub struct Mentions {
    pub users: HashMap<String, String>,
    /// Messages whose `text` doesn't line up with their `content`.
    pub unaligned: usize,
}

/// User and channel mentions, and custom emoji.
static MARKUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<(#|@!?)(\d+)>|<a?:(\w+):\d+>").expect("valid regex"));
/// Heading and subtext prefixes.
static HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:#{1,3}|-#) ").expect("valid regex"));

impl Mentions {
    /// Messages are in chronological order, so later names win.
    pub fn read(messages: &[Message]) -> Mentions {
        let mut mentions = Mentions {
            users: HashMap::new(),
            unaligned: 0,
        };
        for msg in messages {
            mentions
                .users
                .insert(msg.author.id.clone(), msg.author.name.clone());

            let Some(names) = msg.user_names() else {
                mentions.unaligned += 1;
                continue;
            };
            for (id, name) in names {
                mentions.users.insert(id.into(), name.into());
            }
        }
        mentions
    }
}

impl Message {
    /// Content with user mentions as `@name`, channel and thread mentions as `#name` and custom
    /// emoji as `:name:`.
    pub fn plain_content(&self, mentions: &Mentions) -> String {
        replace_markup(&self.content, |markup| {
            user_mention(markup, &mentions.users)
                .or_else(|| channel_name(markup, &self.channels))
                .or_else(|| custom_emoji(markup))
        })
    }

    /// Each user mention in `content` with the name `text` has in its place, or `None` if the
    /// two don't line up.
    /// TODO: ask for separate user_mentions field?
    fn user_names(&self) -> Option<Vec<(&str, &str)>> {
        let mut ids = Vec::new();
        let mut pattern = String::from("(?s)^");
        let mut pos = 0;
        for m in MARKUP.captures_iter(&self.content) {
            let whole = m.get(0).expect("whole match");
            pattern += &text_pattern(&self.content, pos..whole.start());
            pos = whole.end();
            if let Some(emoji) = m.get(3) {
                pattern += &regex::escape(&format!(":{}:", emoji.as_str()));
                continue;
            }
            let (sigil, id) = (&m[1], m.get(2).expect("id").as_str());
            if sigil == "#" {
                pattern += &regex::escape(&format!("#{}", self.channels[id]));
            } else {
                ids.push(id);
                pattern += "@(.+?)";
            }
        }
        if ids.is_empty() {
            return Some(Vec::new());
        }
        pattern += &text_pattern(&self.content, pos..self.content.len());
        pattern += "$";

        let names = Regex::new(&pattern)
            .expect("escaped pattern")
            .captures(&self.text)?;
        Some(
            ids.into_iter()
                .zip(names.iter().skip(1))
                .map(|(id, name)| (id, name.expect("group matches").as_str()))
                .collect(),
        )
    }
}

/// Regex for `content[range]` as `text` renders it, which drops markdown markers and heading
/// prefixes.
fn text_pattern(content: &str, range: Range<usize>) -> String {
    const MARKERS: [char; 5] = ['*', '_', '~', '|', '`'];

    let mut pattern = String::new();
    let mut i = range.start;
    while i < range.end {
        let line_start = i == 0 || content[..i].ends_with('\n');
        if line_start && let Some(h) = HEADING.find(&content[i..range.end]) {
            pattern += &format!("(?:{})?", regex::escape(h.as_str()));
            i += h.len();
            continue;
        }
        let c = content[i..].chars().next().expect("i < end");
        pattern += &regex::escape(c.encode_utf8(&mut [0; 4]));
        if MARKERS.contains(&c) {
            pattern += "?";
        }
        i += c.len_utf8();
    }
    pattern
}

/// The id of a channel mention `<#id>`.
fn channel_mention(markup: &str) -> Option<&str> {
    let (id, _) = markup.strip_prefix("<#")?.split_once('>')?;
    is_id(id).then_some(id)
}

fn channel_name(markup: &str, channels: &HashMap<String, String>) -> Option<(String, usize)> {
    let id = channel_mention(markup)?;
    Some((format!("#{}", channels[id]), id.len() + 3))
}

/// `<@id>` or `<@!id>` as `@name`.
fn user_mention(markup: &str, users: &HashMap<String, String>) -> Option<(String, usize)> {
    let rest = markup.strip_prefix("<@")?;
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    let (id, _) = rest.split_once('>')?;
    let name = users.get(id)?;
    Some((format!("@{name}"), markup.len() - rest.len() + id.len() + 1))
}

/// `<:name:id>` or `<a:name:id>` as `:name:`.
fn custom_emoji(markup: &str) -> Option<(String, usize)> {
    let end = markup.find('>')?;
    let inner = &markup[1..end];
    let inner = inner
        .strip_prefix("a:")
        .or_else(|| inner.strip_prefix(':'))?;
    let (name, id) = inner.split_once(':')?;
    let valid_name =
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    (valid_name && is_id(id)).then(|| (format!(":{name}:"), end + 1))
}

fn is_id(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit())
}

/// Replaces each markup that `parse` recognizes. `parse` gets the text from a `<` on and returns
/// the replacement and the length of the markup.
fn replace_markup(text: &str, parse: impl Fn(&str) -> Option<(String, usize)>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        match parse(tail) {
            Some((replacement, len)) => {
                out.push_str(&replacement);
                rest = &tail[len..];
            }
            None => {
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_emoji_become_shortcodes() {
        assert_eq!(
            replace_markup("nice <:grubnote:123> and <a:spin:456>!", custom_emoji),
            "nice :grubnote: and :spin:!"
        );
    }

    #[test]
    fn mentions_become_names() {
        let messages = [
            message(
                "# Guide\n<#42> **by** <@5> <:grub:1> <#43>",
                "Guide\n#hk-any-percent by @Bob B. :grub: #den #1221",
                r#"[{"id": "42", "name": "hk-any-percent"}, {"id": "43", "name": "den #1221"}]"#,
            ),
            message(
                "<@5>, <@!6> and <#44>",
                "@Bobby, @Carl and #x",
                r#"[{"id": "44", "name": "x"}]"#,
            ),
            message("<@7> wins", "@x loses", "[]"),
        ];
        let mentions = Mentions::read(&messages);

        assert_eq!(
            messages[0].plain_content(&mentions),
            "# Guide\n#hk-any-percent **by** @Bobby :grub: #den #1221"
        );
        assert_eq!(messages[1].plain_content(&mentions), "@Bobby, @Carl and #x");
        assert_eq!(messages[2].plain_content(&mentions), "<@7> wins");
        assert_eq!(mentions.unaligned, 1);
        assert_eq!(mentions.users["4"], "Al");
    }

    #[test]
    fn unnamed_channel_mentions_are_an_error() {
        let error = Message::try_from(raw("<#42> <#43>", "", r#"[{"id": "42", "name": "x"}]"#))
            .err()
            .expect("unnamed channel");
        assert_eq!(
            error.to_string(),
            "no name for channel <#43> in https://discord.com/channels/7/1/3"
        );
    }

    #[test]
    fn other_angle_brackets_are_kept() {
        assert_eq!(
            replace_markup("a < b, <@123>, <:bad name:1>", custom_emoji),
            "a < b, <@123>, <:bad name:1>"
        );
    }

    fn message(content: &str, text: &str, channel_mentions: &str) -> Message {
        Message::try_from(raw(content, text, channel_mentions)).unwrap()
    }

    fn raw(content: &str, text: &str, channel_mentions: &str) -> RawMessage {
        serde_json::from_str(&format!(
            r#"{{
                "id": "3", "timestamp": "", "author": "Al", "author_id": "4",
                "content": {}, "text": {}, "channel_mentions": {channel_mentions},
                "attachments": [], "reactions": [],
                "url": "https://discord.com/channels/7/1/3"
            }}"#,
            serde_json::to_string(content).unwrap(),
            serde_json::to_string(text).unwrap(),
        ))
        .unwrap()
    }
}
