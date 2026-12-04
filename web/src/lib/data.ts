import type { GetStaticPaths } from "astro";
import config from "../../../games.json";

export interface Strats {
  /** When the messages were last fetched from Discord. */
  updated: string;
  /** Author user id -> display name. */
  authors: Record<string, string>;
  /** Canonical tag -> variants normalized into it. */
  aliases: Record<string, string[]>;
  posts: Post[];
}

export interface Post {
  id: string;
  link: string;
  author: string;
  date: string;
  rooms: string[];
  tags: string[];
  prose: string | null;
  attachments: Attachment[];
  reactions: Reaction[];
}

interface Size {
  width: number;
  height: number;
}

/** `preview` is a path below the game's public dir. */
export type Attachment = { url: string; name: string } & (
  | { kind: "file" }
  | ({ kind: "image"; preview: string } & Size)
  | ({ kind: "video"; preview: string; fps: number } & Size)
);
export type Media = Exclude<Attachment, { kind: "file" }>;

export interface Reaction {
  /** `id` is unset for unicode emoji. */
  emoji: { id?: string; name: string; isAnimated?: boolean };
  count: number;
}

/** `[x, y, w, h]` in map units, y-up. */
export type Box = [number, number, number, number];
export type Point = [number, number];

export interface MapRoom {
  name: string;
  area: string;
  color: [number, number, number, number];
  x: number;
  y: number;
  w: number;
  h: number;
  boxes: Box[];
  /** Outline polygons of each sprite. */
  hit: Point[][][];
  sprites: { x: number; y: number; w: number; h: number; file: string }[];
}

/** Keys the files of a glob over `<slug>/<name>.json` by slug. */
const bySlug = <T>(files: Record<string, T>) =>
  new Map(Object.entries(files).map(([path, contents]) => [path.split("/").at(-2), contents]));
const strats = bySlug(
  import.meta.glob<Strats>("@strats/*/strats.json", { eager: true, import: "default" }),
);
const maps = bySlug(
  import.meta.glob<MapRoom[]>("../../../data/*/map.json", { eager: true, import: "default" }),
);

export const games = config.games.map(({ slug, label }) => ({ slug, label }));
export const defaultGame = config.default;

export const gameUrl = (game: string, path: string) =>
  `${import.meta.env.BASE_URL.replace(/\/$/, "")}/${game}/${path}`;

export const gamePaths = (() =>
  games.map(({ slug }) => ({ params: { game: slug } }))) satisfies GetStaticPaths;

export function gameParam(params: Record<string, string | undefined>) {
  if (params.game === undefined) throw new Error("page has no [game] param");
  return params.game;
}

export const UNSORTED = "unsorted";
export const roomTitle = (room: string) => (room === UNSORTED ? "no room" : room);

const newestFirst = (a: Post, b: Post) => Date.parse(b.date) - Date.parse(a.date);

export type GameData = ReturnType<typeof load>;
const cache = new Map<string, GameData>();

export function gameData(game: string): GameData {
  let data = cache.get(game);
  if (!data) {
    data = load(game);
    cache.set(game, data);
  }
  return data;
}

function load(game: string) {
  const data = strats.get(game);
  const mapRooms = maps.get(game);
  if (!data || !mapRooms) throw new Error(`no strats.json or map.json for game ${game}`);

  const posts = data.posts.toSorted(newestFirst);
  const byRoom = groupMany(posts, (post) => (post.rooms.length ? post.rooms : [UNSORTED]));
  const byTag = groupMany(posts, (post) => post.tags);

  const tags = new Map<string, { slug: string; posts: Post[] }>();
  const usedSlugs = new Set<string>();
  // The order decides which tag gets a `-2` slug suffix; changing it changes URLs.
  for (const [tag, posts] of [...byTag].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
    const base = tag.replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "tag";
    let slug = base;
    for (let i = 2; usedSlugs.has(slug); i++) slug = `${base}-${i}`;
    usedSlugs.add(slug);
    tags.set(tag, { slug, posts });
  }

  const tagHref = (tag: string) => {
    const entry = tags.get(tag);
    if (!entry) throw new Error(`unknown tag ${tag}`);
    return gameUrl(game, `tag/${entry.slug}/`);
  };

  return {
    updated: data.updated,
    authors: new Map(Object.entries(data.authors)),
    tagAliases: new Map(Object.entries(data.aliases)),
    mapRooms,
    areas: new Map(mapRooms.map((room) => [room.name, room.area])),
    /** Room name (or `UNSORTED`) -> posts, newest first. */
    byRoom,
    /** Non-room tag -> URL-safe slug, unique across all tags, and posts, newest first. */
    tags,
    roomHref: (room: string) => gameUrl(game, `room/${encodeURIComponent(room)}/`),
    tagHref,
  };
}

/** Like `Map.groupBy`, but an item can belong to several groups. */
function groupMany<T, K>(items: T[], keys: (item: T) => K[]) {
  const groups = new Map<K, T[]>();
  for (const item of items) {
    for (const key of keys(item)) {
      const group = groups.get(key);
      if (group) group.push(item);
      else groups.set(key, [item]);
    }
  }
  return groups;
}
