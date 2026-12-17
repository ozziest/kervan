// The side menu on small screens, its scroll position across pages, and the "On this page"
// highlight.
"use strict";

(function () {
  // Each page is a full load, so the side menu would start at the top again. Keep where it was
  // scrolled for this tab; without a saved place (a link from elsewhere), show the current page.
  const sidebar = document.getElementById("sidebar");
  const key = "kervan-sidebar-scroll";
  if (sidebar) {
    let saved = null;
    try {
      saved = sessionStorage.getItem(key);
    } catch (_) {}
    if (saved !== null) {
      sidebar.scrollTop = Number(saved) || 0;
    } else {
      const current = sidebar.querySelector("[aria-current='page']");
      // Only the menu moves, not the page.
      if (current) sidebar.scrollTop = current.offsetTop - sidebar.clientHeight / 2;
    }
    const remember = function () {
      try {
        sessionStorage.setItem(key, String(sidebar.scrollTop));
      } catch (_) {}
    };
    sidebar.addEventListener("click", function (event) {
      if (event.target.closest("a")) remember();
    });
    window.addEventListener("pagehide", remember);
  }

  const toggle = document.querySelector("[data-menu-toggle]");
  if (toggle) {
    toggle.addEventListener("click", function () {
      const open = document.body.classList.toggle("menu-open");
      toggle.setAttribute("aria-expanded", open ? "true" : "false");
    });
    document.addEventListener("keydown", function (event) {
      if (event.key === "Escape" && document.body.classList.contains("menu-open")) {
        document.body.classList.remove("menu-open");
        toggle.setAttribute("aria-expanded", "false");
        toggle.focus();
      }
    });
  }

  const links = Array.from(document.querySelectorAll(".toc a[href^='#']"));
  if (!links.length || !("IntersectionObserver" in window)) return;

  const byId = new Map();
  links.forEach(function (link) {
    const heading = document.getElementById(decodeURIComponent(link.hash.slice(1)));
    if (heading) byId.set(heading, link);
  });

  const visible = new Set();
  function update() {
    let current = null;
    byId.forEach(function (link, heading) {
      if (visible.has(heading) && !current) current = link;
    });
    if (!current) return;
    links.forEach(function (link) {
      link.classList.toggle("active", link === current);
    });
  }

  const observer = new IntersectionObserver(
    function (entries) {
      entries.forEach(function (entry) {
        if (entry.isIntersecting) visible.add(entry.target);
        else visible.delete(entry.target);
      });
      update();
    },
    { rootMargin: "-80px 0px -60% 0px" }
  );
  byId.forEach(function (_, heading) {
    observer.observe(heading);
  });
  if (links[0]) links[0].classList.add("active");
})();
