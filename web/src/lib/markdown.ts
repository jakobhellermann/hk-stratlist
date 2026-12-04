import { Marked, type RendererExtension, type TokenizerExtension, type Tokens } from "marked";

const HTML_ESCAPES: Record<string, string> = {
  "&": "&amp;",
  "<": "&lt;",
  ">": "&gt;",
  '"': "&quot;",
  "'": "&#39;",
};
const escapeHtml = (s: string) => s.replace(/[&<>"']/g, (c) => HTML_ESCAPES[c]);

type Extension = TokenizerExtension & RendererExtension;

function children(token: Tokens.Generic) {
  if (!token.tokens) throw new Error(`${token.type} token has no children`);
  return token.tokens;
}

// Discord's `-# text` subtext; marked would read it as a list item holding a heading.
const subtext: Extension = {
  name: "subtext",
  level: "block",
  start: (src) => src.match(/^-# /m)?.index,
  tokenizer(src) {
    const match = /^-# +([^\n]*)(?:\n|$)/.exec(src);
    if (match) return { type: "subtext", raw: match[0], tokens: this.lexer.inlineTokens(match[1]) };
  },
  renderer(token) {
    return `<p class="subtext">${this.parser.parseInline(children(token))}</p>\n`;
  },
};

function wrapped(name: string, delimiter: string, [open, close]: [string, string]): Extension {
  const rule = new RegExp(`^${delimiter}([\\s\\S]+?)${delimiter}`);
  return {
    name,
    level: "inline",
    start: (src) => src.indexOf(delimiter.replaceAll("\\", "")),
    tokenizer(src) {
      const match = rule.exec(src);
      if (match) return { type: name, raw: match[0], tokens: this.lexer.inlineTokens(match[1]) };
    },
    renderer(token) {
      return `${open}${this.parser.parseInline(children(token))}${close}`;
    },
  };
}

const DISCORD_HOSTS = [
  "discord.com",
  "discordapp.com",
  "cdn.discordapp.com",
  "media.discordapp.net",
];
const isDiscord = (href: string) =>
  URL.canParse(href) && DISCORD_HOSTS.includes(new URL(href).hostname);

const marked = new Marked({
  gfm: true,
  breaks: true,
  extensions: [
    subtext,
    wrapped("spoiler", "\\|\\|", ['<span class="spoiler">', "</span>"]),
    wrapped("underline", "__", ["<u>", "</u>"]),
  ],
  renderer: {
    // Posts are user content: raw HTML is shown as text.
    html: ({ text }) => escapeHtml(text),
    link({ href, title, tokens }) {
      const target = isDiscord(href) ? ' target="_blank"' : "";
      const titleAttr = title ? ` title="${escapeHtml(title)}"` : "";
      return `<a href="${escapeHtml(href)}"${titleAttr}${target}>${this.parser.parseInline(tokens)}</a>`;
    },
  },
});

export const renderMarkdown = (src: string) => marked.parse(src, { async: false });
