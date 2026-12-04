import { data } from "./dom.ts";

const VOLUME = 0.25;
const SEEK_SECONDS = 1;
const SEEK_SECONDS_SHIFT = 5;

/** The video that keyboard shortcuts act on: the one last played or clicked. */
let active: HTMLVideoElement | null = null;

const POSTER_MARGIN_PX = 1000;

// Posters can't be lazy-loaded natively, so they are only set once the video comes near the viewport.
const posterLoader = new IntersectionObserver(
  (entries) => {
    for (const { isIntersecting, target } of entries) {
      if (!isIntersecting || !(target instanceof HTMLVideoElement)) continue;
      showPoster(target);
      posterLoader.unobserve(target);
    }
  },
  { rootMargin: `${POSTER_MARGIN_PX}px` },
);

function showPoster(video: HTMLVideoElement) {
  video.poster = data(video, "poster");
}

function setup() {
  posterLoader.disconnect();
  for (const video of document.querySelectorAll("video")) {
    video.volume = VOLUME;
    // The observer only reports after a few frames, which on long pages comes noticeably late for visible videos.
    const { top, bottom } = video.getBoundingClientRect();
    if (bottom > -POSTER_MARGIN_PX && top < innerHeight + POSTER_MARGIN_PX) showPoster(video);
    else posterLoader.observe(video);
  }
}
document.addEventListener("astro:page-load", setup);

for (const type of ["play", "pointerdown", "focusin"]) {
  document.addEventListener(
    type,
    (e) => {
      if (e.target instanceof HTMLVideoElement) active = e.target;
    },
    true,
  );
}

// `play` doesn't bubble, hence the capture phase.
document.addEventListener(
  "play",
  (e) => {
    for (const video of document.querySelectorAll("video")) {
      if (video !== e.target) video.pause();
    }
  },
  true,
);

// Capture phase with preventDefault, so the native controls' own 5s seek doesn't also fire.
window.addEventListener(
  "keydown",
  (e) => {
    if (!active?.isConnected || e.ctrlKey || e.metaKey || e.altKey) return;
    const frame = 1 / Number(data(active, "fps"));
    let delta: number;
    switch (e.key) {
      case "ArrowLeft":
        delta = -(e.shiftKey ? SEEK_SECONDS_SHIFT : SEEK_SECONDS);
        break;
      case "ArrowRight":
        delta = e.shiftKey ? SEEK_SECONDS_SHIFT : SEEK_SECONDS;
        break;
      case ",":
        active.pause();
        delta = -frame;
        break;
      case ".":
        active.pause();
        delta = frame;
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
    active.currentTime = Math.min(
      Math.max(active.currentTime + delta, 0),
      active.duration || Infinity,
    );
  },
  true,
);
