//! A channel export of DiscordChatExporter, and Discord's message markup.

use serde::{Deserialize, Serialize};

use crate::media;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    pub guild: Id,
    pub channel: Id,
    pub exported_at: String,
    pub messages: Vec<Message>,
}

#[derive(Deserialize)]
pub struct Id {
    pub id: String,
}

#[derive(Deserialize)]
pub struct Message {
    pub id: String,
    pub timestamp: String,
    pub author: User,
    pub content: String,
    pub attachments: Vec<media::Source>,
    pub mentions: Vec<User>,
    pub reactions: Vec<Reaction>,
}

#[derive(Deserialize)]
pub struct User {
    pub id: String,
    pub nickname: String,
}

#[derive(Deserialize, Serialize)]
pub struct Reaction {
    emoji: Emoji,
    count: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Emoji {
    /// Empty for unicode emoji.
    #[serde(skip_serializing_if = "String::is_empty")]
    id: String,
    /// The emoji itself for unicode emoji.
    name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_animated: bool,
}

impl Export {
    pub fn link(&self, msg: &Message) -> String {
        format!(
            "https://discord.com/channels/{}/{}/{}",
            self.guild.id, self.channel.id, msg.id
        )
    }

    /// Replaces channel and thread mentions `<#id>` with a link to them.
    pub fn link_channel_mentions(&self, text: &str) -> String {
        replace_markup(text, |markup| {
            let (id, _) = markup.strip_prefix("<#")?.split_once('>')?;
            is_id(id).then(|| {
                let link = format!("https://discord.com/channels/{}/{id}", self.guild.id);
                (link, id.len() + 3)
            })
        })
    }
}

impl Message {
    /// Content with user mentions as `@nickname` and custom emoji as `:name:`.
    pub fn plain_content(&self) -> String {
        let content = self
            .mentions
            .iter()
            .fold(self.content.clone(), |content, user| {
                let name = format!("@{}", user.nickname);
                content
                    .replace(&format!("<@{}>", user.id), &name)
                    .replace(&format!("<@!{}>", user.id), &name)
            });
        replace_markup(&content, custom_emoji)
    }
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

    fn export(guild: &str) -> Export {
        Export {
            guild: Id { id: guild.into() },
            channel: Id { id: "1".into() },
            exported_at: String::new(),
            messages: Vec::new(),
        }
    }

    #[test]
    fn custom_emoji_become_shortcodes() {
        assert_eq!(
            replace_markup("nice <:grubnote:123> and <a:spin:456>!", custom_emoji),
            "nice :grubnote: and :spin:!"
        );
    }

    #[test]
    fn channel_mentions_become_links() {
        assert_eq!(
            export("7").link_channel_mentions("see <#42> and <#x> and <#<#43>"),
            "see https://discord.com/channels/7/42 and <#x> and <#https://discord.com/channels/7/43"
        );
    }

    #[test]
    fn other_angle_brackets_are_kept() {
        assert_eq!(
            replace_markup("a < b, <@123>, <:bad name:1>", custom_emoji),
            "a < b, <@123>, <:bad name:1>"
        );
    }
}
