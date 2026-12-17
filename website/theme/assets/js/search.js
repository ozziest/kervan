// ⌘K search over search-index.json; its URL is on the dialog (data-search-index).
// Results are built with DOM calls, never innerHTML.
"use strict";

(function () {
  const dialog = document.querySelector("[data-search]");
  if (!dialog) return;
  const input = dialog.querySelector("input");
  const list = dialog.querySelector("[data-search-results]");
  const count = dialog.querySelector("[data-search-count]");
  const LIMIT = 12;

  let index = null;
  let results = [];
  let selected = 0;

  function load() {
    if (index) return Promise.resolve(index);
    return fetch(dialog.getAttribute("data-search-index"))
      .then(function (response) {
        return response.json();
      })
      .then(function (entries) {
        index = entries.map(function (entry) {
          return Object.assign({}, entry, {
            title: entry.t.toLowerCase(),
            heading: entry.h.toLowerCase(),
            text: entry.x.toLowerCase(),
          });
        });
        return index;
      });
  }

  function score(entry, terms) {
    let total = 0;
    for (const term of terms) {
      let best = 0;
      if (entry.heading.includes(term)) best = entry.heading.startsWith(term) ? 9 : 7;
      if (entry.title.includes(term)) best = Math.max(best, entry.title.startsWith(term) ? 10 : 8);
      if (!best && entry.text.includes(term)) best = 1;
      if (!best) return 0;
      total += best;
    }
    return total + (entry.h ? 0 : 0.5);
  }

  function search(query) {
    const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (!terms.length || !index) return [];
    return index
      .map(function (entry) {
        return { entry: entry, score: score(entry, terms) };
      })
      .filter(function (hit) {
        return hit.score > 0;
      })
      .sort(function (a, b) {
        return b.score - a.score;
      })
      .slice(0, LIMIT)
      .map(function (hit) {
        return hit.entry;
      });
  }

  // Appends `text` to `parent`, wrapping every query term in <mark>.
  function highlight(parent, text, terms) {
    if (!terms.length) {
      parent.textContent = text;
      return;
    }
    const escaped = terms.map(function (term) {
      return term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    });
    const pattern = new RegExp("(" + escaped.join("|") + ")", "ig");
    text.split(pattern).forEach(function (part, i) {
      if (!part) return;
      if (i % 2 === 1) {
        const mark = document.createElement("mark");
        mark.textContent = part;
        parent.appendChild(mark);
      } else {
        parent.appendChild(document.createTextNode(part));
      }
    });
  }

  function element(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text) node.textContent = text;
    return node;
  }

  function render() {
    const terms = input.value.toLowerCase().split(/\s+/).filter(Boolean);
    list.replaceChildren();
    count.textContent = terms.length ? results.length + " result" + (results.length === 1 ? "" : "s") : "";
    if (terms.length && !results.length) {
      list.appendChild(element("p", "search-empty", "No results for “" + input.value.trim() + "”"));
      return;
    }
    const groups = [
      ["Pages", results.filter((r) => !r.h)],
      ["Sections", results.filter((r) => r.h)],
    ];
    let position = 0;
    groups.forEach(function ([label, items]) {
      if (!items.length) return;
      list.appendChild(element("p", "search-group", label));
      items.forEach(function (entry) {
        const link = element("a", "search-result");
        link.href = entry.u;
        link.id = "search-result-" + position;
        link.setAttribute("role", "option");
        link.setAttribute("aria-selected", position === selected ? "true" : "false");
        link.dataset.position = String(position);

        link.appendChild(element("span", "search-icon", entry.h ? "#" : "≡"));
        const body = element("span", "search-text");
        const title = element("span", "search-title");
        highlight(title, entry.h || entry.t, terms);
        body.appendChild(title);
        body.appendChild(element("span", "search-path", entry.h ? entry.s + " › " + entry.t : entry.s));
        if (entry.x) {
          const snippet = element("span", "search-snippet");
          highlight(snippet, entry.x, terms);
          body.appendChild(snippet);
        }
        link.appendChild(body);
        list.appendChild(link);
        position += 1;
      });
    });
    const active = list.querySelector("[aria-selected='true']");
    if (active) {
      input.setAttribute("aria-activedescendant", active.id);
      active.scrollIntoView({ block: "nearest" });
    }
  }

  // Pages come first on screen, so the keyboard order is pages first too.
  function refresh() {
    const found = search(input.value);
    results = found.filter((r) => !r.h).concat(found.filter((r) => r.h));
    selected = 0;
    render();
  }

  function open() {
    if (dialog.open) return;
    dialog.showModal();
    input.select();
    load().then(refresh);
  }

  input.addEventListener("input", function () {
    load().then(refresh);
  });

  input.addEventListener("keydown", function (event) {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!results.length) return;
      const step = event.key === "ArrowDown" ? 1 : -1;
      selected = (selected + step + results.length) % results.length;
      render();
    } else if (event.key === "Enter") {
      const target = results[selected];
      if (target) {
        event.preventDefault();
        dialog.close();
        window.location.href = target.u;
      }
    }
  });

  list.addEventListener("mousemove", function (event) {
    const link = event.target.closest(".search-result");
    if (!link || Number(link.dataset.position) === selected) return;
    selected = Number(link.dataset.position);
    render();
  });

  list.addEventListener("click", function (event) {
    if (event.target.closest(".search-result")) dialog.close();
  });

  dialog.addEventListener("click", function (event) {
    if (event.target === dialog) dialog.close();
  });

  document.addEventListener("click", function (event) {
    if (event.target.closest("[data-search-open]")) open();
  });

  document.addEventListener("keydown", function (event) {
    const typing = /^(INPUT|TEXTAREA|SELECT)$/.test(document.activeElement.tagName);
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
      event.preventDefault();
      dialog.open ? dialog.close() : open();
    } else if (event.key === "/" && !typing && !dialog.open) {
      event.preventDefault();
      open();
    }
  });
})();
