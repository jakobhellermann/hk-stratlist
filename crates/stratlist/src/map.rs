//! Groups map-data entries into rooms.
//!
//! map-data has one entry per map sprite, and a room's map drawing can consist of several sprites
//! (e.g. `Bonetown`, `Bonetown_top_left`, `Bonetown_top_right`). An entry belongs to the longest
//! `_`-separated prefix of its name that is a loadable scene. Segments are further outline pieces
//! of the room drawing: they are drawn and clickable, but only the room's own sprites define its box,
//! unless those are all blank (`Bay_Fort_06`, drawn by its segment `Bay_Fort_06_Main`).

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use anyhow::{Result, bail};
use games::TagRules;
use serde::{Deserialize, Serialize};

use crate::normalize::room_spelling;
use crate::read_json;

type Polygon = Vec<[f64; 2]>;

pub struct Map {
    pub rooms: Vec<MapRoom>,
    /// Entries that matched no loadable scene and are kept as rooms of their own.
    pub orphans: Vec<String>,
    /// Lowercased name of every entry -> its room name.
    room_names: BTreeMap<String, String>,
}

impl Map {
    /// Reads `game/map-entries.json` and `game/scenes.json`, as written by map-export.
    pub fn load(data_dir: &Path) -> Result<Map> {
        let entries: Vec<MapEntry> = read_json(&data_dir.join("game/map-entries.json"))?;
        let loadable: HashSet<String> =
            read_json::<Vec<String>>(&data_dir.join("game/scenes.json"))?
                .into_iter()
                .map(|scene| scene.to_lowercase())
                .collect();

        let room_names = entries
            .iter()
            .map(|entry| {
                let name = clean_name(&entry.name);
                let scene = scene_of(&name, &loadable).unwrap_or_else(|| name.clone());
                (name.to_lowercase(), scene)
            })
            .collect();
        let (rooms, orphans) = group(entries, &loadable);

        Ok(Map {
            rooms,
            orphans,
            room_names,
        })
    }

    /// Fails if a sprite file is missing in `dir`.
    pub fn check_sprites(&self, dir: &Path, slug: &str) -> Result<()> {
        let missing: Vec<&str> = self
            .rooms
            .iter()
            .flat_map(|room| &room.sprites)
            .map(|sprite| sprite.file.as_str())
            .filter(|file| !dir.join(file).exists())
            .collect();
        if !missing.is_empty() {
            bail!(
                "{} map sprites missing in {} (run `just map {slug}`): {:?}",
                missing.len(),
                dir.display(),
                &missing[..missing.len().min(5)]
            );
        }
        Ok(())
    }

    /// The room a (lowercased) tag names, if any.
    pub fn room(&self, tag: &str, rules: &TagRules) -> Option<&str> {
        self.room_names
            .get(tag)
            .or_else(|| self.room_names.get(&room_spelling(tag, rules)))
            .map(String::as_str)
    }
}

#[derive(Deserialize)]
struct MapEntry {
    name: String,
    area: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    color: [f64; 4],
    /// File name of the room's sprite image in `public/map/`; absent for rooms without one.
    sprite: Option<String>,
    /// Physics outline of the sprite, i.e. the area enclosed by the drawn outline.
    shape: Option<Vec<Polygon>>,
    /// `[x, y, w, h]` of the sprite's visible pixels; absent for blank sprites.
    content: Option<[f64; 4]>,
}

/// A map sprite image (written by map-export), stretched over `[x, y, w, h]`.
#[derive(Serialize)]
pub struct Sprite {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    file: String,
}

impl MapEntry {
    /// The full box of a blank sprite.
    fn blank_box(&self) -> Option<[f64; 4]> {
        (self.sprite.is_some() && self.content.is_none())
            .then_some([self.x, self.y, self.w, self.h])
    }

    fn sprite(&self) -> Option<Sprite> {
        // Unrounded: a sprite pixel is 0.01 units, so rounding shows as seams between adjacent sprites.
        Some(Sprite {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
            file: self.sprite.clone()?,
        })
    }
}

#[derive(Serialize)]
pub struct MapRoom {
    name: String,
    area: String,
    color: [f64; 4],
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// `[x, y, w, h]` of the visible pixels of each of the room's own map sprites.
    boxes: Vec<[f64; 4]>,
    /// Outline of each of the room's own and segment sprites, used as click area. A sprite's outline
    /// can consist of several polygons (holes), so pieces are kept apart.
    hit: Vec<Vec<Polygon>>,
    /// Own and segment sprites, in map-data order.
    sprites: Vec<Sprite>,
    #[serde(skip)]
    segment_boxes: Vec<[f64; 4]>,
    #[serde(skip)]
    blank_boxes: Vec<[f64; 4]>,
}

impl MapRoom {
    fn new(name: String, entry: &MapEntry) -> MapRoom {
        MapRoom {
            name,
            area: entry.area.clone(),
            color: entry.color,
            x: entry.x,
            y: entry.y,
            w: 0.0,
            h: 0.0,
            boxes: Vec::new(),
            hit: Vec::new(),
            sprites: Vec::new(),
            segment_boxes: Vec::new(),
            blank_boxes: Vec::new(),
        }
    }

    fn add_own(&mut self, entry: MapEntry) {
        self.boxes.extend(entry.content);
        self.blank_boxes.extend(entry.blank_box());
        self.add_drawing(entry);
    }

    fn add_segment(&mut self, entry: MapEntry) {
        self.segment_boxes.extend(entry.content);
        self.add_drawing(entry);
    }

    /// Picks the boxes (own, else segment, else blank) and sets the bounds to cover them.
    fn finish(&mut self) {
        if self.boxes.is_empty() {
            self.boxes = std::mem::take(&mut self.segment_boxes);
        }
        if self.boxes.is_empty() {
            self.boxes = std::mem::take(&mut self.blank_boxes);
        }
        if self.boxes.is_empty() {
            return;
        }

        let x0 = self
            .boxes
            .iter()
            .map(|b| b[0])
            .fold(f64::INFINITY, f64::min);
        let y0 = self
            .boxes
            .iter()
            .map(|b| b[1])
            .fold(f64::INFINITY, f64::min);
        let x1 = self
            .boxes
            .iter()
            .map(|b| b[0] + b[2])
            .fold(f64::NEG_INFINITY, f64::max);
        let y1 = self
            .boxes
            .iter()
            .map(|b| b[1] + b[3])
            .fold(f64::NEG_INFINITY, f64::max);
        (self.x, self.y, self.w, self.h) = (x0, y0, x1 - x0, y1 - y0);
        for b in &mut self.boxes {
            *b = b.map(round);
        }
    }

    /// Adds an entry's sprite and its outline (click area) to the room's drawing.
    fn add_drawing(&mut self, entry: MapEntry) {
        self.sprites.extend(entry.sprite());
        self.hit.extend(entry.shape.map(|shape| {
            shape
                .into_iter()
                .map(|poly| {
                    poly.into_iter()
                        .map(|[x, y]| [round(x), round(y)])
                        .collect()
                })
                .collect()
        }));
    }
}

/// Entry name without the `:n` duplicate suffix and stray spaces (`Library_04 _bot`).
fn clean_name(name: &str) -> String {
    name.split(':')
        .next()
        .expect("split yields at least one item")
        .replace(' ', "")
}

/// `loadable` holds lowercased scene names; scene names differ in case from map entries
/// (`Abandoned_town` / `Abandoned_Town`), so matching ignores case and keeps the map's spelling.
fn scene_of(name: &str, loadable: &HashSet<String>) -> Option<String> {
    let parts: Vec<&str> = name.split('_').collect();
    (1..=parts.len())
        .rev()
        .map(|i| parts[..i].join("_"))
        .find(|candidate| loadable.contains(&candidate.to_lowercase()))
}

fn round(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// Returns the grouped rooms and the names of entries that matched no loadable scene.
fn group(entries: Vec<MapEntry>, loadable: &HashSet<String>) -> (Vec<MapRoom>, Vec<String>) {
    let mut rooms: BTreeMap<String, MapRoom> = BTreeMap::new();
    let mut orphans = Vec::new();
    let mut segments: Vec<(String, MapEntry)> = Vec::new();

    for entry in entries {
        let name = clean_name(&entry.name);
        let scene = scene_of(&name, loadable).unwrap_or_else(|| {
            orphans.push(entry.name.clone());
            name.clone()
        });
        if name != scene {
            segments.push((scene, entry));
            continue;
        }

        rooms
            .entry(scene.clone())
            .or_insert_with(|| MapRoom::new(scene, &entry))
            .add_own(entry);
    }

    for (scene, entry) in segments {
        rooms
            .get_mut(&scene)
            .unwrap_or_else(|| panic!("segment of {scene}, which has no map sprite of its own"))
            .add_segment(entry);
    }
    for room in rooms.values_mut() {
        room.finish();
    }

    (rooms.into_values().collect(), orphans)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_resolve_to_longest_loadable_prefix() {
        let loadable: HashSet<String> = ["bonetown", "ant_04", "ant_04_mid", "abandoned_town"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(
            scene_of("Bonetown_top_left", &loadable).as_deref(),
            Some("Bonetown")
        );
        assert_eq!(
            scene_of("Ant_04_mid", &loadable).as_deref(),
            Some("Ant_04_mid")
        );
        assert_eq!(
            scene_of("Ant_04_left", &loadable).as_deref(),
            Some("Ant_04")
        );
        assert_eq!(scene_of("Dust_10b", &loadable), None);
        assert_eq!(
            scene_of("Abandoned_Town", &loadable).as_deref(),
            Some("Abandoned_Town")
        );
    }

    #[test]
    fn clean_name_strips_duplicate_suffix_and_spaces() {
        assert_eq!(clean_name("Bone_East_07:1"), "Bone_East_07");
        assert_eq!(clean_name("Library_04 _bot"), "Library_04_bot");
    }
}
