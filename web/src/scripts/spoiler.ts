document.addEventListener("click", (e) => {
  if (e.target instanceof Element) e.target.closest(".spoiler")?.classList.add("revealed");
});
