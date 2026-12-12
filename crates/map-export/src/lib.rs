//! Exports a game's world map from the game files into the game's data directory:
//!
//! - `game/map-entries.json`: one entry per map sprite, with its world box, color, physics outline
//!   and sprite id
//! - `game/scenes.json`: names of all loadable scenes
//! - `map/<sprite id>-<rrggbb>.webp` in the public dir: each sprite tinted with its room color, over
//!   its full rect
//!
//! Each game has its own binary, which finds the map rooms and loadable scenes in its game files.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use games::Game;
use image::codecs::webp::WebPEncoder;
use image::{ImageEncoder, RgbaImage};
use rabex::objects::pptr::PathId;
use rabex::objects::{ClassId, ClassIdType, TypedPPtr};
use rabex::tpk::TpkTypeTreeBlob;
use rabex::typetree::typetree_cache::sync::TypeTreeCache;
use rabex_env::Environment;
use rabex_env::handle::{ObjectRefHandle, SerializedFileHandle};
use rabex_env::resolver::GameFiles;
use rabex_env::unity::types::{GameObject, Transform};
use rabex_texture::Texture2D;
use rabex_texture::sprite::{Sprite, SpriteAtlas, render_sprite};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

const STEAM_COMMON_DIR: &str = ".local/share/Steam/steamapps/common";
/// Color of rooms without a SpriteRenderer, which have no color of their own.
const POINT_COLOR: [f64; 4] = [0.6, 0.6, 0.6, 1.0];

/// Loads the game's config and its game files, from the directory given as the first argument or
/// else its Steam install.
pub fn open(slug: &str) -> Result<(Game, Environment)> {
    let game = Game::load(slug)?;
    let game_dir = match std::env::args().nth(1) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(std::env::var("HOME").context("HOME not set")?)
            .join(STEAM_COMMON_DIR)
            .join(&game.steam_dir),
    };
    let env = Environment::new(
        GameFiles::probe(&game_dir)
            .with_context(|| format!("game files in {}", game_dir.display()))?,
        TypeTreeCache::new(TpkTypeTreeBlob::embedded()),
    );
    Ok((game, env))
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct SpriteRenderer {
    m_GameObject: TypedPPtr<GameObject>,
    m_Color: Color,
    m_Sprite: TypedPPtr<Sprite>,
}
impl ClassIdType for SpriteRenderer {
    const CLASS_ID: ClassId = ClassId::SpriteRenderer;
}

#[derive(Deserialize, Clone, Copy)]
struct Color {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl From<[f64; 4]> for Color {
    fn from([r, g, b, a]: [f64; 4]) -> Color {
        let [r, g, b, a] = [r, g, b, a].map(|v| v as f32);
        Color { r, g, b, a }
    }
}

/// The sprite fields only the map needs; rendering uses [`rabex_texture::sprite::Sprite`].
#[derive(Deserialize)]
#[allow(non_snake_case)]
struct SpriteShape {
    m_PhysicsShape: Vec<Vec<(f32, f32)>>,
}

#[derive(Serialize)]
struct Entry {
    name: String,
    area: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    color: [f64; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    /// File name of the tinted sprite in `public/map/`.
    sprite: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scale: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shape: Option<Vec<Vec<[f64; 2]>>>,
    /// `[x, y, w, h]` of the sprite's visible pixels; absent for blank sprites like `Library_11_blank`.
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<[f64; 4]>,
}

fn round(v: f64, decimals: i32) -> f64 {
    let f = 10f64.powi(decimals);
    (v * f).round() / f
}

/// `<sprite name>-<rrggbb>.webp`; a few sprites are drawn in several colors.
fn sprite_file(name: &str, color: Color) -> String {
    let [r, g, b] = [color.r, color.g, color.b].map(|c| (c * 255.0).round() as u8);
    format!("{name}-{r:02x}{g:02x}{b:02x}.webp")
}

/// Collects map entries and their tinted sprites from the rooms of one serialized file.
pub struct MapBuilder<'a> {
    file: SerializedFileHandle<'a>,
    transforms: HashMap<PathId, Transform>,
    transform_of: HashMap<PathId, PathId>,
    renderers: HashMap<PathId, SpriteRenderer>,
    textures: TextureCache,
    entries: Vec<Entry>,
    /// Tinted sprite images, by file name.
    sprites: BTreeMap<String, RgbaImage>,
    sprite_owners: HashMap<String, PathId>,
    offsets: BTreeMap<String, [f64; 2]>,
    used_offsets: BTreeSet<String>,
}

struct Place {
    path: String,
    name: String,
    area: String,
    pos: (f64, f64),
    scale: (f64, f64),
}

impl<'a> MapBuilder<'a> {
    pub fn new(
        file: SerializedFileHandle<'a>,
        offsets: &BTreeMap<String, [f64; 2]>,
    ) -> Result<Self> {
        let mut transforms = HashMap::new();
        let mut transform_of = HashMap::new();
        for handle in file.transforms() {
            let transform = handle.read()?;
            transform_of.insert(transform.m_GameObject.m_PathID, handle.path_id());
            transforms.insert(handle.path_id(), transform);
        }
        let mut renderers = HashMap::new();
        for handle in file.objects_of::<SpriteRenderer>() {
            let renderer = handle.read()?;
            renderers.insert(renderer.m_GameObject.m_PathID, renderer);
        }
        Ok(Self {
            file,
            transforms,
            transform_of,
            renderers,
            textures: TextureCache::default(),
            entries: Vec::new(),
            sprites: BTreeMap::new(),
            sprite_owners: HashMap::new(),
            offsets: offsets.clone(),
            used_offsets: BTreeSet::new(),
        })
    }

    pub fn file(&self) -> &SerializedFileHandle<'a> {
        &self.file
    }

    /// Path, name, area and world position and scale of a map object at `<map>/<area>/…/<name>`.
    fn place(&mut self, game_object: PathId) -> Result<Place> {
        let path = self.file.object_at::<GameObject>(game_object)?.path()?;
        let parts: Vec<&str> = path.split('/').collect();
        let name = parts
            .last()
            .expect("split yields at least one item")
            .to_string();
        let area = parts.get(1).copied().unwrap_or_default().to_string();
        let transform = *self
            .transform_of
            .get(&game_object)
            .with_context(|| format!("{path} has no Transform"))?;
        let ((x, y), scale) = world_transform(&self.transforms, transform)?;

        let parent = parts[1..parts.len() - 1].join("/");
        let [dx, dy] = match self.offsets.get(&parent) {
            Some(&offset) => {
                self.used_offsets.insert(parent);
                offset
            }
            None => [0.0, 0.0],
        };
        let pos = (x + dx, y + dy);

        Ok(Place {
            path,
            name,
            area,
            pos,
            scale,
        })
    }

    /// Adds a room without a drawing, shown as a point at the position of `game_object`.
    pub fn add_point(&mut self, game_object: PathId) -> Result<()> {
        let place = self.place(game_object)?;
        self.push_point(place, POINT_COLOR);
        Ok(())
    }

    fn push_point(&mut self, place: Place, color: [f64; 4]) {
        let (x, y) = place.pos;
        self.entries.push(Entry {
            name: place.name,
            area: place.area,
            x: round(x, 3),
            y: round(y, 3),
            w: 0.0,
            h: 0.0,
            color,
            sprite: None,
            scale: None,
            shape: None,
            content: None,
        });
    }

    /// Adds the map entry of a room. Its drawing is `full_sprite` (shown once the room is explored)
    /// if there is one, else the rough outline of its SpriteRenderer.
    pub fn add_room(
        &mut self,
        game_object: PathId,
        full_sprite: Option<TypedPPtr<Sprite>>,
    ) -> Result<()> {
        let place = self.place(game_object)?;
        let Some(renderer) = self.renderers.get(&game_object) else {
            self.push_point(place, POINT_COLOR);
            return Ok(());
        };
        // Tinting and the file name use the stored (rounded) color.
        let c = renderer.m_Color;
        let color = [c.r, c.g, c.b, c.a].map(|v| round(f64::from(v), 4));

        let sprite_ptr = full_sprite
            .into_iter()
            .chain([renderer.m_Sprite])
            .find(|ptr| ptr.m_PathID != 0);
        let Some(sprite_ptr) = sprite_ptr else {
            self.push_point(place, color);
            return Ok(());
        };

        let Place {
            path,
            name,
            area,
            pos: (wx, wy),
            scale: (sx, sy),
        } = place;
        let sprite_handle = self
            .file
            .deref(sprite_ptr)
            .with_context(|| format!("sprite of {path}"))?;
        let sprite = sprite_handle.read()?;
        let physics_shape = sprite_handle.cast::<SpriteShape>().read()?.m_PhysicsShape;
        let file = self
            .add_sprite_image(&sprite_handle, &sprite, Color::from(color))
            .with_context(|| format!("sprite of {path}"))?;

        let ppu = f64::from(sprite.m_PixelsToUnits);
        let w = f64::from(sprite.m_Rect.width) / ppu * sx.abs();
        let h = f64::from(sprite.m_Rect.height) / ppu * sy.abs();
        // The SpriteRenderer puts the sprite's pivot at the transform position; physics-shape points
        // are pivot-relative in world units.
        let (pivot_x, pivot_y) = (f64::from(sprite.m_Pivot.0), f64::from(sprite.m_Pivot.1));
        let shape: Vec<Vec<[f64; 2]>> = physics_shape
            .iter()
            .map(|poly| {
                poly.iter()
                    .map(|&(px, py)| {
                        [
                            round(wx + sx * f64::from(px), 3),
                            round(wy + sy * f64::from(py), 3),
                        ]
                    })
                    .collect()
            })
            .collect();

        let (x, y) = (wx - pivot_x * w, wy - pivot_y * h);
        let image = &self.sprites[&file];
        let content = visible_bounds(image).map(|[x0, y0, x1, y1]| {
            let (px_w, px_h) = (w / f64::from(image.width()), h / f64::from(image.height()));
            // Image rows go down, world y goes up.
            [
                x + f64::from(x0) * px_w,
                y + h - f64::from(y1) * px_h,
                f64::from(x1 - x0) * px_w,
                f64::from(y1 - y0) * px_h,
            ]
            .map(|v| round(v, 3))
        });

        self.entries.push(Entry {
            name,
            area,
            x: round(x, 3),
            y: round(y, 3),
            w: round(w, 3),
            h: round(h, 3),
            color,
            sprite: Some(file),
            scale: Some([round(sx, 4), round(sy, 4)]),
            shape: (!shape.is_empty()).then_some(shape),
            content,
        });
        Ok(())
    }

    /// Renders the sprite tinted with `color`, unless it already was, and returns its file name.
    fn add_sprite_image(
        &mut self,
        handle: &ObjectRefHandle<'_, Sprite>,
        sprite: &Sprite,
        color: Color,
    ) -> Result<String> {
        let path_id = handle.path_id();
        let mut file = sprite_file(&sprite.m_Name, color);
        let owner = *self.sprite_owners.entry(file.clone()).or_insert(path_id);
        // Sprite names aren't unique, e.g. two different Bay_01 sprites in Pharloom_Bay.
        if owner != path_id {
            file = sprite_file(&format!("{}-{path_id:016x}", sprite.m_Name), color);
        }

        if self.sprites.contains_key(&file) {
            return Ok(file);
        }

        let atlas: Option<SpriteAtlas> = if sprite.is_atlas_packed() {
            Some(handle.file.deref_read(sprite.m_SpriteAtlas)?)
        } else {
            None
        };
        let render_data = sprite.render_data(atlas.as_ref())?;
        let texture = self.textures.get(&handle.file, render_data.texture)?;
        let mut image = render_sprite(sprite, render_data, texture)?;
        tint(&mut image, color);
        self.sprites.insert(file.clone(), image);
        Ok(file)
    }

    /// Writes the entries, the scenes and the sprites into the game's data and public dirs.
    pub fn write(self, game: &Game, scenes: &BTreeSet<String>) -> Result<()> {
        let unused: Vec<&String> = self
            .offsets
            .keys()
            .filter(|parent| !self.used_offsets.contains(*parent))
            .collect();
        ensure!(unused.is_empty(), "map offsets match no room: {unused:?}");

        let data_dir = game.data_dir();
        let game_dir = data_dir.join("game");
        std::fs::create_dir_all(&game_dir)?;
        write_json(&game_dir.join("scenes.json"), scenes)?;
        write_json(&game_dir.join("map-entries.json"), &self.entries)?;
        write_sprites(&game.public_dir().join("map"), &self.sprites)?;
        println!(
            "{} scenes, {} map entries, {} sprites -> {}",
            scenes.len(),
            self.entries.len(),
            self.sprites.len(),
            data_dir.display()
        );
        Ok(())
    }
}

/// World position and scale of a transform, accumulated up its parent chain (no rotation on the map).
fn world_transform(
    transforms: &HashMap<PathId, Transform>,
    leaf: PathId,
) -> Result<((f64, f64), (f64, f64))> {
    let mut chain = Vec::new();
    let mut current = Some(leaf);
    while let Some(id) = current {
        let transform = transforms
            .get(&id)
            .with_context(|| format!("parent transform {id} not in map bundle"))?;
        chain.push(transform);
        current = (transform.m_Father.m_PathID != 0).then_some(transform.m_Father.m_PathID);
    }
    let (mut wx, mut wy, mut sx, mut sy) = (0.0, 0.0, 1.0, 1.0);
    for transform in chain.iter().rev() {
        wx += sx * f64::from(transform.m_LocalPosition.0);
        wy += sy * f64::from(transform.m_LocalPosition.1);
        sx *= f64::from(transform.m_LocalScale.0);
        sy *= f64::from(transform.m_LocalScale.1);
    }
    Ok(((wx, wy), (sx, sy)))
}

/// Decoded atlas textures, keyed by their stream location; the map atlases are few and large.
#[derive(Default)]
struct TextureCache {
    decoded: HashMap<String, RgbaImage>,
}

impl TextureCache {
    fn get(
        &mut self,
        file: &SerializedFileHandle<'_>,
        texture: TypedPPtr<Texture2D>,
    ) -> Result<&RgbaImage> {
        let texture: Texture2D = file.deref_read(texture)?;
        let stream = &texture.m_StreamData;
        let key = format!("{}:{}", stream.path, stream.offset);
        if !self.decoded.contains_key(&key) {
            let pixels = texture.pixels(|s| file.env.read_stream(&s.path, s.offset, s.size))?;
            let image = texture
                .decode(&pixels)
                .with_context(|| format!("decoding texture {}", texture.m_Name))?;
            self.decoded.insert(key.clone(), image);
        }
        Ok(&self.decoded[&key])
    }
}

/// Tints like the game does: texture × color.
fn tint(image: &mut RgbaImage, color: Color) {
    let tint = [color.r, color.g, color.b].map(|c| (c * 255.0).round() as u32);
    for pixel in image.pixels_mut() {
        for (channel, factor) in pixel.0.iter_mut().zip(tint) {
            *channel = (*channel as u32 * factor / 255) as u8;
        }
    }
}

/// Alpha below this is a blank sprite's near-invisible fill (`Dock_02b` peaks at 11).
const VISIBLE_ALPHA: u8 = 64;

/// Pixel box `[x0, y0, x1, y1)` of the visible pixels, if there are any.
fn visible_bounds(image: &RgbaImage) -> Option<[u32; 4]> {
    let mut bounds: Option<[u32; 4]> = None;
    for (x, y, pixel) in image.enumerate_pixels() {
        if pixel[3] < VISIBLE_ALPHA {
            continue;
        }
        let [x0, y0, x1, y1] = bounds.get_or_insert([x, y, x + 1, y + 1]);
        *x0 = (*x0).min(x);
        *y0 = (*y0).min(y);
        *x1 = (*x1).max(x + 1);
        *y1 = (*y1).max(y + 1);
    }
    bounds
}

fn write_sprites(dir: &Path, sprites: &BTreeMap<String, RgbaImage>) -> Result<()> {
    std::fs::create_dir_all(dir)?;

    // Only touch files that change: the dev server misses some files deleted and recreated at once.
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        let stale = path.extension().is_some_and(|ext| ext == "webp")
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_none_or(|name| !sprites.contains_key(name));
        if stale {
            std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
    }

    sprites.par_iter().try_for_each(|(file, image)| {
        let path = dir.join(file);
        let mut encoded = Vec::new();
        WebPEncoder::new_lossless(&mut encoded)
            .write_image(
                image.as_raw(),
                image.width(),
                image.height(),
                image::ExtendedColorType::Rgba8,
            )
            .with_context(|| format!("encoding {}", path.display()))?;
        if std::fs::read(&path).is_ok_and(|existing| existing == encoded) {
            return Ok(());
        }
        std::fs::write(&path, encoded).with_context(|| format!("writing {}", path.display()))
    })
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    std::fs::write(path, serde_json::to_string(value)? + "\n")
        .with_context(|| format!("writing {}", path.display()))
}
