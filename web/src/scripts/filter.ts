import { byId, data } from "./dom.ts";

/** Query parameter holding the slugs of the additional tags. */
const PARAM = "and";

const values = (el: HTMLElement, key: string) =>
  data(el, key)
    .split("\n")
    .filter((v) => v !== "");

export function initTagFilter() {
  // Tag pages whose posts carry no other tag have nothing to filter by and render no controls.
  if (!document.getElementById("filter")) return;
  const filter = byId("filter", HTMLDivElement);

  const chips = byId("filter-chips", HTMLUListElement);
  const combo = byId("filter-combo", HTMLDivElement);
  const input = byId("filter-input", HTMLInputElement);
  const list = byId("filter-suggestions", HTMLUListElement);
  const empty = byId("filter-empty", HTMLParagraphElement);
  const total = byId("post-count", HTMLSpanElement);

  const posts = [...document.querySelectorAll<HTMLElement>("article.post")].map((post) => ({
    post,
    tags: new Set(values(post, "tags")),
    chips: [...post.querySelectorAll<HTMLElement>(".tags li[data-tag]")],
  }));
  const items = [...list.querySelectorAll("li")].map((li) => {
    const count = li.querySelector(".count");
    if (!(count instanceof HTMLElement)) throw new Error("suggestion has no count");
    return { li, count, tag: data(li, "tag"), slug: data(li, "slug"), search: data(li, "search") };
  });
  const slugs = new Map(items.map((item) => [item.slug, item.tag]));
  const known = new Set(items.map((item) => item.tag));

  let active: string[] = [];

  const readUrl = () => {
    const param = new URLSearchParams(location.search).get(PARAM) ?? "";
    const tags = param.split(",").map((slug) => slugs.get(slug));
    active = [...new Set(tags.filter((tag) => tag !== undefined))];
  };

  const writeUrl = () => {
    const url = new URL(location.href);
    const slugOf = new Map(items.map((item) => [item.tag, item.slug]));
    if (active.length) url.searchParams.set(PARAM, active.map((tag) => slugOf.get(tag)).join(","));
    else url.searchParams.delete(PARAM);
    if (url.href !== location.href) history.pushState(null, "", url);
  };

  const renderChips = () => {
    chips.replaceChildren(
      ...active.map((tag) => {
        const button = document.createElement("button");
        button.type = "button";
        button.title = `Remove ${tag}`;
        button.append(tag, Object.assign(document.createElement("span"), { textContent: "×" }));
        button.addEventListener("click", () => setActive(active.filter((t) => t !== tag)));
        const li = document.createElement("li");
        li.append(button);
        return li;
      }),
    );
  };

  /** `reorder` re-sorts the suggestions by their new counts; only do it when the posts changed. */
  const apply = (reorder = false) => {
    let shown = 0;
    const tagCounts = new Map<string, number>();
    for (const { post, tags, chips } of posts) {
      const visible = active.every((tag) => tags.has(tag));
      post.hidden = !visible;
      if (visible) {
        shown++;
        for (const tag of tags) tagCounts.set(tag, (tagCounts.get(tag) ?? 0) + 1);
      }
      for (const chip of chips) chip.classList.toggle("active", active.includes(data(chip, "tag")));
    }

    total.textContent = String(shown);
    empty.hidden = shown > 0;

    const terms = input.value.trim().toLowerCase().split(/\s+/).filter(Boolean);
    let available = 0;
    for (const { li, count, tag, search } of items) {
      const n = tagCounts.get(tag) ?? 0;
      count.textContent = String(n);
      const addable = n > 0 && !active.includes(tag);
      if (addable) available++;
      li.hidden = !addable || !terms.every((t) => search.includes(t));
    }
    // No tag is left that would narrow the posts any further.
    combo.hidden = available === 0;

    if (reorder) {
      const order = items.toSorted(
        (a, b) =>
          (tagCounts.get(b.tag) ?? 0) - (tagCounts.get(a.tag) ?? 0) || a.tag.localeCompare(b.tag),
      );
      list.replaceChildren(...order.map((item) => item.li));
    }
    highlight(shownItems()[0]);
  };

  const setActive = (tags: string[]) => {
    active = tags;
    writeUrl();
    renderChips();
    apply(true);
  };

  /** `fromInput` keeps the suggestions open for the next tag; a click elsewhere should not open them. */
  const add = (tag: string, fromInput = false) => {
    if (!known.has(tag) || active.includes(tag)) return;
    setActive([...active, tag]);
    if (!fromInput) return;
    input.value = "";
    apply(true);
    open();
  };

  const shownItems = () => items.filter((item) => !item.li.hidden);
  const highlight = (item?: (typeof items)[number]) => {
    for (const other of items) other.li.removeAttribute("aria-selected");
    item?.li.setAttribute("aria-selected", "true");
    item?.li.scrollIntoView({ block: "nearest" });
  };
  const open = () => {
    list.hidden = false;
    input.setAttribute("aria-expanded", "true");
  };
  const close = () => {
    list.hidden = true;
    input.setAttribute("aria-expanded", "false");
  };

  const move = (by: number) => {
    const shown = shownItems();
    if (!shown.length) return;
    const current = shown.findIndex((item) => item.li.hasAttribute("aria-selected"));
    const next = (current + by + shown.length * 2) % shown.length;
    highlight(shown[next]);
  };

  input.addEventListener("input", () => {
    apply();
    open();
  });
  input.addEventListener("focus", open);
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      open();
      move(e.key === "ArrowDown" ? 1 : -1);
    } else if (e.key === "Enter") {
      e.preventDefault();
      const selected = items.find((item) => item.li.hasAttribute("aria-selected"));
      if (selected && !selected.li.hidden) add(selected.tag, true);
    } else if (e.key === "Escape") {
      // Without this the browser clears the search input, whose `input` event reopens the list.
      e.preventDefault();
      if (!list.hidden) close();
      else if (input.value) {
        input.value = "";
        apply();
      } else input.blur();
    } else if (e.key === "Backspace" && input.value === "" && active.length) {
      setActive(active.slice(0, -1));
    }
  });
  list.addEventListener("click", (e) => {
    const li = e.target instanceof HTMLElement ? e.target.closest("li") : null;
    if (li) add(data(li, "tag"), true);
  });
  document.addEventListener("pointerdown", (e) => {
    if (e.target instanceof Node && !filter.contains(e.target)) close();
  });

  // Modifier-click on a post's tag adds it to the filter instead of navigating.
  document.addEventListener("click", (e) => {
    if (!(e.shiftKey || e.ctrlKey || e.metaKey) || !(e.target instanceof HTMLElement)) return;
    const chip = e.target.closest<HTMLElement>(".post .tags li[data-tag]");
    if (!chip) return;
    // Also for the page's own tag and ones already added, which `add` ignores:
    // opening them in a new window is never what the modifier was meant for here.
    e.preventDefault();
    add(data(chip, "tag"));
  });

  document.addEventListener("keydown", (e) => {
    const typing =
      e.target instanceof HTMLElement && e.target.closest("input, textarea, [contenteditable]");
    if (typing || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key.toLowerCase() !== "f") return;
    e.preventDefault();
    input.focus();
  });

  addEventListener("popstate", () => {
    readUrl();
    renderChips();
    apply(true);
  });

  readUrl();
  renderChips();
  apply(true);
  close();
  filter.dataset.ready = "";
}
