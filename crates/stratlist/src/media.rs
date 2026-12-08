//! Local previews and metadata for message attachments.
//!
//! Discord CDN links expire, so every image/video gets a local WebP preview, and its display size
//! (and frame rate for videos) is recorded, letting the frontend lay out media before it loads.
//! Results are cached by attachment id, so only new attachments hit the network.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

/// Longest edge of generated previews, in pixels.
const PREVIEW_MAX: u32 = 1280;
/// Downloads are latency- rather than CPU-bound, so this exceeds the core count.
const PARALLEL_DOWNLOADS: usize = 24;
/// Network timeout per read/write for ffmpeg/ffprobe, and per Discord request.
const IO_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Video,
    File,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Meta {
    pub width: u32,
    pub height: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
}

#[derive(Serialize)]
pub struct Attachment<'a> {
    pub url: &'a str,
    pub name: &'a str,
    pub kind: Kind,
    /// Preview path relative to the public dir; set for images and videos.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Meta>,
}

pub struct Source {
    pub id: String,
    /// Unsigned.
    pub url: String,
    pub name: String,
}

impl Source {
    pub fn kind(&self) -> Kind {
        let ext = self
            .name
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase());
        match ext.as_deref() {
            Some("png" | "jpg" | "jpeg" | "gif" | "webp") => Kind::Image,
            Some("mp4" | "mov" | "webm") => Kind::Video,
            _ => Kind::File,
        }
    }
}

pub struct Cache {
    meta_path: PathBuf,
    public_dir: PathBuf,
    entries: BTreeMap<String, Meta>,
}

impl Cache {
    pub fn open(meta_path: &Path, public_dir: &Path) -> Result<Self> {
        let entries = match std::fs::read_to_string(meta_path) {
            Ok(s) => serde_json::from_str(&s)
                .with_context(|| format!("parsing {}", meta_path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => {
                return Err(e).with_context(|| format!("reading {}", meta_path.display()));
            }
        };
        let media_dir = public_dir.join("media");
        std::fs::create_dir_all(&media_dir)
            .with_context(|| format!("creating {}", media_dir.display()))?;
        Ok(Self {
            meta_path: meta_path.to_owned(),
            public_dir: public_dir.to_owned(),
            entries,
        })
    }

    fn preview_rel(id: &str) -> String {
        format!("media/{id}.webp")
    }

    fn is_cached(&self, id: &str) -> bool {
        self.entries.contains_key(id) && self.public_dir.join(Self::preview_rel(id)).exists()
    }

    /// Generates previews for all uncached attachments. Every attachment is attempted, and the
    /// successful ones are saved to the cache before failing.
    pub fn fill<'a>(&mut self, sources: impl Iterator<Item = &'a Source>) -> Result<()> {
        let mut todo: Vec<&Source> = sources
            .filter(|a| a.kind() != Kind::File && !self.is_cached(&a.id))
            .collect();
        todo.sort_by_key(|a| &a.id);
        todo.dedup_by_key(|a| &a.id);
        if todo.is_empty() {
            return Ok(());
        }
        println!("generating {} previews...", todo.len());
        let signed = sign(&todo.iter().map(|a| a.url.as_str()).collect::<Vec<_>>())?;

        let done = AtomicUsize::new(0);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(PARALLEL_DOWNLOADS)
            .build()
            .expect("thread pool");
        let results: Vec<(&str, Result<Meta>)> = pool.install(|| {
            todo.par_iter()
                .map(|a| {
                    let out = self.public_dir.join(Self::preview_rel(&a.id));
                    let result = generate(a, &signed[&a.url], &out)
                        .with_context(|| format!("{} ({})", a.name, a.id));
                    let done = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if done % 50 == 0 {
                        println!("  {done}/{}", todo.len());
                    }
                    (a.id.as_str(), result)
                })
                .collect()
        });

        let mut errors = Vec::new();
        for (id, result) in results {
            match result {
                Ok(meta) => {
                    self.entries.insert(id.to_owned(), meta);
                }
                Err(e) => errors.push(e),
            }
        }
        if let Err(e) = self.save() {
            errors.push(e);
        }

        for e in &errors {
            eprintln!("preview failed: {e:#}");
        }
        if !errors.is_empty() {
            bail!("{} previews failed", errors.len());
        }
        Ok(())
    }

    fn save(&self) -> Result<()> {
        std::fs::write(
            &self.meta_path,
            serde_json::to_string_pretty(&self.entries).expect("meta serializes"),
        )
        .with_context(|| format!("saving {}", self.meta_path.display()))
    }

    pub fn attachment<'a>(&self, a: &'a Source) -> Attachment<'a> {
        let kind = a.kind();
        let meta = (kind != Kind::File).then(|| {
            self.entries
                .get(&a.id)
                .unwrap_or_else(|| panic!("no cached preview for {}", a.id))
                .clone()
        });
        Attachment {
            url: &a.url,
            name: &a.name,
            kind,
            preview: meta.as_ref().map(|_| Self::preview_rel(&a.id)),
            meta,
        }
    }
}

fn generate(a: &Source, signed_url: &str, out: &Path) -> Result<Meta> {
    let scale = format!(
        "scale='if(gt(iw,ih),min({PREVIEW_MAX},iw),-2)':'if(gt(iw,ih),-2,min({PREVIEW_MAX},ih))'"
    );
    run(Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y"])
        .args(["-rw_timeout", &rw_timeout()])
        .args(["-i", signed_url, "-frames:v", "1", "-vf", &scale])
        .args(["-c:v", "libwebp", "-quality", "80"])
        .arg(out))?;

    // Probing the preview gives the displayed size, with rotation metadata already applied.
    let preview = probe(out.to_str().context("non-utf8 path")?)?;
    let (width, height) = (
        preview.width.context("preview has no width")?,
        preview.height.context("preview has no height")?,
    );
    let fps = match a.kind() {
        Kind::Video => Some(parse_rate(
            &probe(signed_url)?.avg_frame_rate.context("no frame rate")?,
        )?),
        _ => None,
    };
    Ok(Meta { width, height, fps })
}

/// Unsigned attachment link -> signed one, which Discord's CDN serves for ~24h.
fn sign(urls: &[&str]) -> Result<HashMap<String, String>> {
    // refresh-urls takes at most 50 links per request
    const BATCH: usize = 50;

    let token = std::env::var("DISCORD_BOT_TOKEN")
        .context("DISCORD_BOT_TOKEN is needed to sign attachment links")?;
    let mut signed = HashMap::new();
    for batch in urls.chunks(BATCH) {
        for r in refresh_urls(&token, batch)?.refreshed_urls {
            signed.insert(r.original, r.refreshed);
        }
    }

    if let Some(url) = urls.iter().find(|url| !signed.contains_key(**url)) {
        bail!("refresh-urls did not sign {url}");
    }
    Ok(signed)
}

#[derive(Deserialize)]
struct Refreshed {
    refreshed_urls: Vec<RefreshedUrl>,
}

#[derive(Deserialize)]
struct RefreshedUrl {
    original: String,
    refreshed: String,
}

/// Discord's refresh-urls, waiting out rate limits.
fn refresh_urls(token: &str, urls: &[&str]) -> Result<Refreshed> {
    #[derive(Deserialize)]
    struct RateLimit {
        retry_after: f64,
    }
    const MAX_ATTEMPTS: u32 = 10;

    let mut attempt = 1;
    loop {
        let mut response = ureq::post("https://discord.com/api/v10/attachments/refresh-urls")
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(IO_TIMEOUT))
            .build()
            .header("Authorization", format!("Bot {token}"))
            .header("User-Agent", "DiscordBot (hk-stratlist, 0.1)")
            .send_json(serde_json::json!({ "attachment_urls": urls }))
            .context("requesting refresh-urls")?;
        let status = response.status();

        if status.is_success() {
            return response
                .body_mut()
                .read_json()
                .context("parsing refresh-urls response");
        }
        if status == 429 && attempt < MAX_ATTEMPTS {
            let limit: RateLimit = response
                .body_mut()
                .read_json()
                .context("parsing rate limit")?;
            std::thread::sleep(Duration::from_secs_f64(limit.retry_after));
            attempt += 1;
            continue;
        }
        let body = response
            .body_mut()
            .read_to_string()
            .context("reading refresh-urls error")?;
        bail!("refresh-urls failed ({status}): {body}");
    }
}

#[derive(Deserialize)]
struct Stream {
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
}

fn probe(input: &str) -> Result<Stream> {
    #[derive(Deserialize)]
    struct Probe {
        streams: Vec<Stream>,
    }
    let out = run(Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0"])
        .args(["-rw_timeout", &rw_timeout()])
        .args([
            "-show_entries",
            "stream=width,height,avg_frame_rate",
            "-of",
            "json",
        ])
        .arg(input))?;
    let probe: Probe = serde_json::from_slice(&out).context("parsing ffprobe json")?;
    probe.streams.into_iter().next().context("no video stream")
}

/// ffprobe's `num/den` frame rate.
fn parse_rate(rate: &str) -> Result<f64> {
    let parsed = rate
        .split_once('/')
        .and_then(|(num, den)| Some((num.parse::<f64>().ok()?, den.parse::<f64>().ok()?)));
    match parsed {
        Some((num, den)) if num != 0.0 && den != 0.0 => Ok(num / den),
        _ => bail!("bad frame rate {rate}"),
    }
}

fn rw_timeout() -> String {
    IO_TIMEOUT.as_micros().to_string()
}

fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let output = cmd
        .output()
        .with_context(|| format!("spawning {:?}", cmd.get_program()))?;
    if !output.status.success() {
        bail!(
            "{:?} failed ({}): {}",
            cmd.get_program(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_from_extension() {
        let source = |name: &str| Source {
            id: "1".into(),
            url: String::new(),
            name: name.into(),
        };
        assert_eq!(source("SPOILER_Mip.mp4").kind(), Kind::Video);
        assert_eq!(source("clip.MOV").kind(), Kind::Video);
        assert_eq!(source("image.png").kind(), Kind::Image);
        assert_eq!(source("user1.sav").kind(), Kind::File);
    }

    #[test]
    fn parses_frame_rate() {
        assert_eq!(parse_rate("60/1").unwrap(), 60.0);
        assert_eq!(parse_rate("30000/1001").unwrap(), 30000.0 / 1001.0);
        assert!(parse_rate("0/0").is_err());
    }
}
