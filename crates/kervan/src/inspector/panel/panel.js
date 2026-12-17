// The inspector panel. Every value from an entry is written with textContent (or as a text
// node), never as HTML.
"use strict";

const API = "/_inspector/entries";
const $ = (id) => document.getElementById(id);
let selected = null;
let tab = "request";

function el(tag, attrs, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(attrs || {})) {
    if (value === null || value === undefined || value === false) continue;
    if (key === "class") node.className = value;
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else node.setAttribute(key, value);
  }
  for (const child of children.flat(3)) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child instanceof Node ? child : String(child));
  }
  return node;
}

const statusClass = (status) => `s${String(status)[0]}`;
const time = (at) => new Date(at).toLocaleTimeString([], { hour12: false });

function query() {
  const params = new URLSearchParams();
  for (const [key, value] of new FormData($("filters"))) if (value) params.set(key, value);
  return params.toString();
}

async function getJson(url) {
  const response = await fetch(url, { headers: { accept: "application/json" } });
  if (!response.ok) throw new Error(`${response.status}`);
  return response.json();
}

// ---- list ------------------------------------------------------------------------------------

function row(entry) {
  const meta = [`${entry.duration_ms} ms`, `${entry.queries} SQL`];
  return el("li", null,
    el("button", {
      type: "button",
      class: entry.id === selected ? "row selected" : "row",
      "data-id": entry.id,
      onclick: () => show(entry.id),
    },
      el("span", { class: "method" }, entry.method),
      el("span", { class: "path", title: entry.path }, entry.path),
      el("span", { class: `status ${statusClass(entry.status)}` }, entry.status),
      el("span", { class: "time" }, time(entry.at)),
      el("span", { class: "meta" },
        entry.warnings.length ? el("span", { class: "warn", title: entry.warnings.join("\n") }, "▲ warning") : null,
        entry.error ? el("span", { class: statusClass(entry.status) }, entry.error) : null,
        meta.map((m) => el("span", null, m))),
    ));
}

async function refresh() {
  try {
    const { entries } = await getJson(`${API}?${query()}`);
    $("rows").replaceChildren(...entries.map(row));
    $("count").textContent = entries.length ? `· ${entries.length}` : "";
    $("empty").hidden = entries.length > 0;
  } catch (error) {
    $("empty").hidden = false;
    $("empty").replaceChildren(el("p", { class: "empty-title" }, "Cannot load the entries"), el("p", null, `The server answered ${error.message}.`));
  }
}

// ---- highlighting (text nodes only) ----------------------------------------------------------

function jsonNodes(value, indent = "") {
  const inner = indent + "  ";
  if (value === null || typeof value === "boolean") return [el("span", { class: "j-lit" }, String(value))];
  if (typeof value === "number") return [el("span", { class: "j-num" }, String(value))];
  if (typeof value === "string") {
    return [el("span", { class: value === "[masked]" ? "j-mask" : "j-str" }, JSON.stringify(value))];
  }
  if (Array.isArray(value)) {
    if (!value.length) return ["[]"];
    const out = ["[\n"];
    value.forEach((item, i) => out.push(inner, ...jsonNodes(item, inner), i < value.length - 1 ? ",\n" : "\n"));
    return [...out, indent, "]"];
  }
  const keys = Object.keys(value);
  if (!keys.length) return ["{}"];
  const out = ["{\n"];
  keys.forEach((key, i) => out.push(inner, el("span", { class: "j-key" }, JSON.stringify(key)), ": ",
    ...jsonNodes(value[key], inner), i < keys.length - 1 ? ",\n" : "\n"));
  return [...out, indent, "}"];
}

const SQL_KEYWORDS = new Set(("SELECT FROM WHERE AND OR NOT IN IS NULL ORDER BY ASC DESC NULLS LAST FIRST LIMIT OFFSET " +
  "INSERT INTO VALUES UPDATE SET DELETE RETURNING JOIN LEFT INNER ON AS COUNT GROUP HAVING LIKE ILIKE DISTINCT " +
  "BEGIN COMMIT ROLLBACK EXISTS BETWEEN CASE WHEN THEN ELSE END TRUE FALSE").split(" "));

function sqlNodes(sql) {
  return sql.split(/("[^"]*"|`[^`]*`|\$\d+|\?|\b[A-Za-z_]+\b)/).map((part) => {
    if (/^["`]/.test(part)) return el("span", { class: "q-id" }, part);
    if (/^(\$\d+|\?)$/.test(part)) return el("span", { class: "q-ph" }, part);
    if (SQL_KEYWORDS.has(part.toUpperCase()) && /^[A-Za-z]+$/.test(part)) return el("span", { class: "q-kw" }, part);
    return part;
  });
}

function copyButton(text, label = "Copy", style = "copy") {
  const button = el("button", { type: "button", class: style }, label);
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(typeof text === "function" ? await text() : text);
      button.textContent = "Copied";
      button.classList.add("done");
    } catch {
      button.textContent = "Cannot copy";
    }
    setTimeout(() => { button.textContent = label; button.classList.remove("done"); }, 1600);
  });
  return button;
}

function codeBlock(label, nodes, text, extra) {
  return el("div", { class: "code" },
    el("div", { class: "code-head" }, el("span", null, label), el("span", { class: "right" }, extra, copyButton(text))),
    el("pre", null, nodes));
}

function body(value, label) {
  if (value === null) return el("p", { class: "note" }, "No body.");
  if (typeof value === "string" && value.startsWith("(")) return el("p", { class: "note" }, value);
  return codeBlock(label, jsonNodes(value), JSON.stringify(value, null, 2));
}

function pairs(list) {
  if (!list.length) return el("p", { class: "note" }, "None.");
  return el("table", { class: "kv" }, el("tbody", null,
    list.map(([key, value]) => el("tr", null, el("td", null, key),
      el("td", { class: value === "[masked]" ? "j-mask" : null }, typeof value === "string" ? value : JSON.stringify(value))))));
}

// ---- detail ----------------------------------------------------------------------------------

const TABS = {
  request: (e) => [
    e.request.query && Object.keys(e.request.query).length ? [el("h3", null, "Query"), pairs(Object.entries(e.request.query))] : null,
    el("h3", null, "Body"), body(e.request.body, "json · request body"),
    el("h3", null, "Headers"), pairs(e.request.headers),
  ],
  response: (e) => [
    el("h3", null, "Body"), body(e.response.body, "json · response body"),
    el("h3", null, "Headers"), pairs(e.response.headers),
  ],
  steps: (e) => e.steps.length
    ? el("ol", { class: "steps" }, e.steps.map((s) => el("li", null, el("span", { class: s.startsWith(">") ? "hook" : null }, s))))
    : el("p", { class: "note" }, "No handler ran: no route matched."),
  sql: (e) => [
    e.queries.length ? null : el("p", { class: "note" }, "No SQL ran."),
    e.queries.map((q, i) => codeBlock(`sql · #${i + 1}`, sqlNodes(q.sql), q.sql,
      el("span", { class: q.ok ? "query-meta" : "query-meta failed" }, q.ok ? `${q.duration_ms} ms` : `failed · ${q.duration_ms} ms`))),
    e.queries_dropped ? el("p", { class: "note" }, `${e.queries_dropped} more not kept.`) : null,
    el("p", { class: "note" }, "Values are bound as parameters and never recorded."),
  ],
  logs: (e) => [
    e.logs.length ? null : el("p", { class: "note" }, "No log lines."),
    e.logs.map((l) => el("div", { class: "log" },
      el("span", { class: `level ${l.level}` }, l.level), el("span", { class: "target", title: l.target }, l.target), el("span", { class: "message" }, l.message))),
    e.logs_dropped ? el("p", { class: "note" }, `${e.logs_dropped} more not kept.`) : null,
  ],
};

function render(entry) {
  const counts = { sql: entry.queries.length, logs: entry.logs.length, steps: entry.steps.length };
  const llm = () => fetch(`${API}/${entry.id}?format=llm`).then((r) => r.text());
  const error = entry.error;
  $("detail").replaceChildren(el("div", { class: "detail-inner" },
    el("p", { class: "eyebrow" }, `Request #${entry.id} · ${new Date(entry.at).toLocaleString()}`),
    el("h1", { class: "title" }, el("span", { class: "verb" }, entry.method), entry.path),
    el("div", { class: "facts" },
      el("span", { "data-label": "status" }, el("b", { class: statusClass(entry.status) }, entry.status)),
      el("span", { "data-label": "time" }, `${entry.duration_ms} ms`),
      el("span", { "data-label": "sql" }, entry.queries.length),
      el("span", { "data-label": "route" }, entry.route || "none matched"),
      copyButton(llm, "Copy for LLM", "llm")),
    error ? el("div", { class: "callout bad" },
      el("strong", null, error.code || "error"),
      error.message ? el("div", null, error.message) : null,
      error.detail ? el("code", null, error.detail) : null) : null,
    entry.warnings.map((w) => el("div", { class: "callout" }, el("strong", null, "warning"), el("code", null, w))),
    el("div", { class: "tabs", role: "tablist" }, Object.keys(TABS).map((name) =>
      el("button", { type: "button", role: "tab", "aria-selected": String(name === tab), class: name === tab ? "active" : null,
        onclick: () => { tab = name; history.replaceState(null, "", `#${entry.id}/${tab}`); render(entry); } },
        name, counts[name] ? el("span", { class: "n" }, counts[name]) : null))),
    TABS[tab](entry),
  ));
}

async function show(id) {
  selected = id;
  history.replaceState(null, "", `#${id}/${tab}`); // a link to this entry and tab
  for (const button of $("rows").querySelectorAll(".row")) button.classList.toggle("selected", button.dataset.id === String(id));
  try {
    render(await getJson(`${API}/${id}`));
  } catch {
    $("detail").replaceChildren(el("div", { class: "empty" }, el("p", { class: "empty-title" }, "This entry is gone"), el("p", null, "Only the newest entries are kept.")));
  }
}

// ---- wiring ----------------------------------------------------------------------------------

$("filters").addEventListener("input", refresh);
$("filters").addEventListener("submit", (event) => event.preventDefault());
$("clear").addEventListener("click", async () => {
  await fetch(API, { method: "DELETE" });
  selected = null;
  $("detail").replaceChildren(el("div", { class: "empty" }, el("p", { class: "empty-title" }, "Select a request"), el("p", null, "Its steps, SQL, logs and error appear here.")));
  history.replaceState(null, "", location.pathname);
  refresh();
});

// Live: each finished request reloads the list (once per animation frame at most). Without the
// stream (a proxy that buffers it, for example), the list is polled every 2 seconds.
let pending = false;
let poll = null;
function soon() {
  if (pending) return;
  pending = true;
  requestAnimationFrame(() => { pending = false; refresh(); });
}
const live = new EventSource("/_inspector/stream");
live.addEventListener("entry", soon);
live.addEventListener("open", () => {
  $("live").classList.add("on");
  $("live").textContent = "Live";
  clearInterval(poll);
  poll = null;
});
live.addEventListener("error", () => {
  $("live").classList.remove("on");
  $("live").textContent = "Polling";
  poll = poll || setInterval(refresh, 2000);
});
refresh();
// `#12/sql` opens entry 12 on its SQL tab.
const [linkedId, linkedTab] = location.hash.slice(1).split("/");
if (linkedTab in TABS) tab = linkedTab;
if (Number.isInteger(Number(linkedId)) && Number(linkedId) > 0) show(Number(linkedId));
