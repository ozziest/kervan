// The code comparison on the home page: sizes the ledger bars, then grows the bars once they
// scroll into view. Without this script every bar is shown at full size.
(() => {
  const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  for (const bar of document.querySelectorAll(".lbar[data-w]")) {
    bar.style.width = `${Number(bar.dataset.w) * 1.4}px`;
  }
  const blocks = document.querySelectorAll("[data-reveal]");
  if (reduce || !("IntersectionObserver" in window)) return;
  const observer = new IntersectionObserver((entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      entry.target.classList.add("is-visible");
      observer.unobserve(entry.target);
    }
  }, { threshold: 0.25 });
  for (const block of blocks) {
    block.classList.add("will-reveal");
    observer.observe(block);
  }
})();
