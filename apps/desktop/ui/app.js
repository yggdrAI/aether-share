"use strict";
// Draws the state that the engine reports. Everything that comes from other devices goes in as text, never as HTML.
const { invoke } = window.__TAURI__.core;
const phone = /Android/.test(navigator.userAgent);
let S = null, page = "send", chosen = new Set(), files = [], modal = null;

const ICONS = {
  send: "M4 12 20 4l-5 16-3.5-6.5z", moves: "M7 4v13m0 0-3-3m3 3 3-3M17 20V7m0 0-3 3m3-3 3 3", clock: "M12 7v5l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0", shield: "M12 3 5 6v5c0 5 3 8 7 10 4-2 7-5 7-10V6zM9 12l2 2 4-4",
  gear: "M4 7h10M18 7h2M4 17h2M10 17h10M14 4.5v5M6 14.5v5", info: "M12 11v5M12 8h0M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0", phone: "M8 3h8a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM11 18h2",
  laptop: "M5 5h14v10H5zM3 19h18", file: "M7 3h7l4 4v14H7zM14 3v4h4", folder: "M3 6h6l2 2h10v11H3z", again: "M20 11a8 8 0 1 0-2 6M20 5v6h-6", x: "M6 6l12 12M18 6 6 18", pause: "M9 6v12M15 6v12", play: "M8 5l11 7-11 7z", up: "M12 19V6m0 0-6 6m6-6 6 6", star: "m12 4 2.4 5 5.6.7-4 3.9 1 5.4-5-2.7-5 2.7 1-5.4-4-3.9 5.6-.7z", text: "M5 6h14M12 6v13", down: "M12 5v13m0 0-6-6m6 6 6-6", check: "m5 12.5 4.5 4.5L19 7.5", search: "M10.5 17a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13zM20 20l-4.8-4.8", more: "M4.5 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0zM11 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0zM17.5 12a1 1 0 1 0 2 0 1 1 0 1 0-2 0z", sort: "M4 6h16M4 12h10M4 18h5M18 11v8m0 0-2.5-2.5M18 19l2.5-2.5",
  image: "M4 5h16v14H4zM4 16l4.5-4.5L13 16l3-3 4 4M15 9h.01", film: "M4 5h16v14H4zM8 5v14M16 5v14M4 9.7h4M4 14.3h4M16 9.7h4M16 14.3h4", music: "M9 18V6l10-2v12M9 18a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0zM19 16a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z", archive: "M4 4h16v5H4zM5.5 9v11h13V9M10 13h4", app: "M12 3 4 7.5v9L12 21l8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9" };
function icon(n) { const s = document.createElementNS("http://www.w3.org/2000/svg", "svg"), p = document.createElementNS(s.namespaceURI, "path"); s.setAttribute("viewBox", "0 0 24 24"); s.setAttribute("class", "i"); s.setAttribute("aria-hidden", "true"); p.setAttribute("d", ICONS[n]); s.append(p); return s; }
function h(tag, props, ...kids) {
  const [name, ...cls] = tag.split("."), e = document.createElement(name); e.className = cls.join(" ");
  for (const [k, v] of Object.entries(props ?? {})) if (k.startsWith("on")) e.addEventListener(k.slice(2), v); else if (k in e && k !== "list") e[k] = v; else e.setAttribute(k, v);
  e.append(...kids.flat().filter(x => x !== null && x !== undefined && x !== false)); return e;
}
const size = b => { let u = 0; while (b >= 1000 && u < 4) { b /= 1000; u++; } return b.toFixed(u ? 1 : 0) + " " + ["B", "kB", "MB", "GB", "TB"][u]; };
const left = s => s === null ? "" : s < 60 ? `${Math.ceil(s)} s left` : s < 3600 ? `${Math.ceil(s / 60)} min left` : `${(s / 3600).toFixed(1)} h left`;
const kind = p => ["android", "ios"].includes(p) ? "phone" : "laptop";
const system = p => ({ linux: "Linux", windows: "Windows", android: "Android", macos: "macOS", ios: "iOS" })[p] ?? p;
const way = r => ({ local: "Local, " + ({ wifi: "Wi-Fi", ethernet: "Ethernet", usb: "USB cable", bluetooth: "Bluetooth", wifi_direct: "Wi-Fi Direct", vpn: "VPN", hotspot: "hotspot", loopback: "this computer" }[r.medium] ?? "same network"), internet: "Direct over the internet", relay: "Through a relay, encrypted" })[r.scope] ?? "";
const STATE = { queued: "Waits its turn", connecting: "Connecting", waiting: "Waits for an answer", running: "", paused: "Paused", reconnecting: "Connection lost, trying again", done: "Verified", declined: "Declined", cancelled: "Cancelled", failed: "Failed" };
const over = t => ["done", "declined", "cancelled", "failed"].includes(t.state);

let timer;
function toast(t) { const e = document.getElementById("toast"); e.textContent = t; e.className = "on"; clearTimeout(timer); timer = setTimeout(() => e.className = "", 4500); }
async function call(cmd, args, ok) { try { const r = await invoke(cmd, args); if (ok) toast(ok); await load(); return r; } catch (e) { toast(String(e)); } }

let loading = false, again = false;
async function load() {
  if (loading) { again = true; return; }
  loading = true;
  try { S = await invoke("state"); if (S.given.length) { files = S.given; page = "send"; await invoke("drop_given"); } else if (S.given_text) { const t = S.given_text; await invoke("drop_given"); textBox(t); } draw(); } catch (e) { S ? toast(String(e)) : broken(String(e)); }
  loading = false; if (again) { again = false; load(); }
}

/** The engine did not start: there is nothing else to show */
function broken(why) { document.getElementById("page").replaceChildren(h("div.card.none", { role: "alert" }, h("b", null, "Aether Share could not start"), h("p.soft", null, why), h("div.acts", null, h("button.main", { onclick: () => { load(); loadItems(); } }, "Try again")))); }

// ---- pages
const head = (t, note, ...x) => h("header", null, h("div", null, h("h1", null, t), note ? h("p", null, note) : null), ...x);
const tile = (i, cls = "") => h("span.tile" + (cls ? "." + cls : ""), { "aria-hidden": "true" }, icon(i));
const none = (i, t, note, ...x) => h("div.card.none", { style: "margin-top:18px" }, tile(i), h("b", null, t), h("p.soft", null, note), x.length ? h("div.acts", null, ...x) : null);
const step = (n, t, on) => h("h2", null, h("span.step" + (on ? ".on" : ""), { "aria-hidden": "true" }, on ? "✓" : n), t);
const to = p => () => { page = p; draw(); document.getElementById("page").scrollTop = 0; };
const base = p => p.split(/[\\/]/).filter(Boolean).pop() ?? p;
const dir = p => p.replace(/[\\/][^\\/]*$/, "") || "/";
/** As people know it: Android's own beginning says nothing to anybody */
const nice = p => p.replace(/^\/storage\/emulated\/0\//, "");
const when = s => new Date(s * 1000).toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
const many = (n, one, more = one + "s") => `${n} ${n === 1 ? one : more}`;
const act = (n, label, f, cls = "") => h("button.icon" + cls, { title: label, "aria-label": label, onclick: f }, icon(n));
const tick = (label, on, f) => h("input", { type: "checkbox", "aria-label": label, checked: on, onchange: e => f(e.target.checked) });
const options = (label, v, l, f) => h("select", { "aria-label": label, onchange: e => f(e.target.value) }, l.map(([k, n]) => h("option", { value: k, selected: k === v }, n)));
const chip = (label, on, f) => h("button", { "aria-pressed": String(on), onclick: f }, label);
const KINDS = { photo: ["Photos", "image"], video: ["Videos", "film"], music: ["Music", "music"], document: ["Documents", "file"], archive: ["Archives", "archive"], app: ["Apps", "app"], folder: ["Folders", "folder"], other: ["Other", "file"] };
const config = (o, ok = "Saved") => call("set_config", { config: { ...S.config, ...o } }, ok);

function device(d, extra) {
  return h("button.card.device" + (d.online ? "" : ".away"), extra, tile(kind(d.platform)),
    h("span", null, h("b.cut", null, d.name), h("span.soft.cut.small", null, [d.trusted ? "Paired" : "Not paired", system(d.platform), d.online ? "" : "away"].filter(Boolean).join(" · "))), h("span.tick", { "aria-hidden": "true" }, icon("check")));
}

// ---- received files
let past = { text: "", way: "", shown: 100 };
let items = [], shown = 100, find = { text: "", what: "", from: "", days: "0", rule: "" };
async function loadItems() { try { items = await invoke("items"); } catch (e) { toast(String(e)); } if (page === "files" || page === "sorting") draw(true); }
function matches(i) {
  const words = find.text.toLowerCase().split(/\s+/).filter(Boolean), all = [i.name, i.peer_name, i.category ?? "", KINDS[i.what][0], i.path].join("\n").toLowerCase(), day = new Date(); day.setHours(0, 0, 0, 0);
  return words.every(w => all.includes(w)) && (!find.what || i.what === find.what) && (!find.from || i.peer === find.from) && (!find.rule || i.category === find.rule) && (find.days === "0" || i.received * 1000 >= day - (find.days - 1) * 864e5);
}
const openItem = i => call("open_item", { item: i.id }), reveal = i => call("reveal_item", { item: i.id });
function file(i) {
  const tags = [i.missing ? h("span.tag.warn", null, "Not there any more") : null, i.same_as ? h("span.tag", { title: "The content is identical to something received before" }, "Received before") : null, i.category ? h("span.tag.good", null, i.category) : null, i.note ? h("span.tag.warn", null, "Not sorted") : null];
  return h("div.row.file", null, tile(KINDS[i.what][1], i.what), h("div.fill", null, h("button.name", { title: "Details of " + i.name, onclick: () => details(i) }, h("b.cut", null, i.name),
    h("span.meta", null, h("span.num", null, i.what === "folder" ? `${many(i.files, "file")}, ${size(i.bytes)}` : size(i.bytes)), h("span", null, "from " + i.peer_name), h("span", null, when(i.received)), ...tags), h("span.soft.cut.small", { title: i.path }, "in " + nice(dir(i.path))))),
    h("div.acts", null, i.opens ? h("button", { "aria-label": "Open " + i.name, onclick: () => openItem(i) }, "Open") : null, i.missing ? null : act("folder", "Show in its folder", () => reveal(i)), act("more", "Details and more for " + i.name, () => details(i))));
}
function details(i) {
  const fact = (k, v) => v ? [h("dt", null, k), h("dd", null, v)] : [], same = i.same_as && items.find(x => x.id === i.same_as);
  open(box(h("h1", null, i.name), i.missing ? h("p.warn", null, "It was moved, renamed or deleted outside of this app.") : i.what === "app" ? h("p.warn", null, "This can run or install something, so it is not opened from here. Only use it if you expected it.") : null,
    h("dl.facts", null, ...fact("Kind", KINDS[i.what][0]), ...fact("Size", i.what === "folder" ? `${many(i.files, "file")}, ${size(i.bytes)}` : size(i.bytes)), ...fact("From", i.peer_name), ...fact("Received", when(i.received)), ...fact("Saved in", nice(dir(i.path))), ...fact("Sorted by", i.category), ...fact("Not sorted", i.note?.replace(/^Not sorted: /, "")), ...fact("Same content as", same && `${same.name}, received ${when(same.received)}`)),
    bottom(h("button", { onclick: close }, "Close"), h("button.danger", { onclick: () => removeBox(i) }, "Remove…"), i.before && !i.missing ? h("button", { onclick: () => { close(); call("put_back", { item: i.id }, "Put back to where it was"); } }, "Put back") : null,
      i.missing ? null : h("button", { onclick: () => moveBox(i) }, "Move…"), i.missing ? null : h("button", { onclick: () => reveal(i) }, "Show in folder"), i.opens ? h("button.main", { onclick: () => openItem(i) }, "Open") : null)));
}
function moveBox(i) {
  const known = [...new Set([...S.config.organize.rules.map(r => r.folder).filter(f => !f.includes("{")), ...Object.values(KINDS).map(k => k[0]).slice(0, 5)])];
  const go = async folder => { close(); const p = await call("move_item", { item: i.id, folder }); if (p) toast(`Now in ${nice(dir(p))}`); };
  const f = h("input.wide", { list: "folders", placeholder: "Trips/Italy", onkeydown: e => e.key === "Enter" && f.value.trim() && go(f.value) });
  open(box(h("h1", null, `Move ${i.name}`), h("p.soft", null, "If the name is taken there, this one gets a number. Nothing is overwritten."), h("label.field", null, "Folder", f, h("span.soft.small", null, `Inside ${nice(i.root)}. It is made if it does not exist.`)), h("datalist", { id: "folders" }, known.map(k => h("option", { value: k }))),
    bottom(h("button", { onclick: close }, "Cancel"), phone ? null : h("button", { onclick: async () => { const l = await invoke("pick", { folder: true }); if (l[0]) go(l[0]); } }, "Somewhere else…"), h("button.main", { onclick: () => f.value.trim() ? go(f.value) : toast("A folder is needed") }, "Move"))));
}
function removeBox(i) {
  const go = (del, said) => { close(); call("remove_item", { item: i.id, delete: del }, said); };
  open(box(h("h1", null, `Remove ${i.name}?`), h("p.soft", null, i.missing ? "It is gone already. This takes it off the list." : `Take it off this list only, or also delete the ${i.what === "folder" ? "whole folder with everything in it" : "file"} from this device. Deleting cannot be undone, and there is no trash.`),
    bottom(h("button", { onclick: close }, "Cancel"), i.missing ? null : h("button.danger", { onclick: () => go(true, "Deleted") }, "Delete for good"), h("button.main", { onclick: () => go(false, "Off the list" + (i.missing ? "" : "; the file stays")) }, "Off the list"))));
}

// ---- sorting
const PARTS = { "{type}": "its kind", "{device}": "the sender's name", "{year}": "the year", "{month}": "the month", "{day}": "the day" };
/** What a rule does, in a sentence */
function explain(r) {
  const names = r.devices.map(id => S.peers.find(p => p.id === id)?.name ?? items.find(i => i.peer === id)?.peer_name ?? "a forgotten device");
  const what = r.kinds.length ? r.kinds.map(k => KINDS[k][0]).join(", ") : "Everything";
  return [what, r.endings.length ? `ending in ${r.endings.map(e => "." + e).join(", ")}` : "", r.contains ? `with “${r.contains}” in the name` : "", names.length ? `from ${names.join(" or ")}` : "", r.kinds.length ? "go to" : "goes to"].filter(Boolean).join(" ");
}
/** Fits whatever comes, so that no rule after it has a turn */
const takesAll = r => r.on && !r.kinds.length && !r.devices.length && !r.endings.length && !r.contains.trim();
/** Rules for something special come before those for everything */
const insert = (l, r) => { const n = takesAll(r) ? -1 : l.findIndex(takesAll); l.splice(n < 0 ? l.length : n, 0, r); return l; };
const example = f => { const d = new Date(), two = n => String(n).padStart(2, "0"), v = { "{type}": "Photos", "{device}": S.peers[0]?.name ?? "Anna's phone", "{year}": d.getFullYear(), "{month}": two(d.getMonth() + 1), "{day}": two(d.getDate()) }; return f.split(/[\\/]/).filter(p => p.trim()).map(p => p.trim().replace(/\{\w+\}/g, m => v[m] ?? m)).join("/"); };
const blank = o => ({ name: "", on: true, folder: "", kinds: [], devices: [], endings: [], contains: "", ...o });
const IDEAS = [["photo", "Photos"], ["document", "Documents"], ["video", "Videos"], ["archive", "Archives"], ["music", "Music"]].map(([k, n]) => blank({ name: n, folder: n, kinds: [k] })).concat(blank({ name: "By device", folder: "From {device}" }), blank({ name: "By month", folder: "{year}/{month}" }));
const saveRules = (rules, ok, o = {}) => config({ organize: { ...S.config.organize, rules, ...o } }, ok);
function ruleBox(r, at = -1) {
  r = structuredClone(r); const senders = new Map([...S.peers.filter(p => p.trusted).map(p => [p.id, p.name]), ...items.map(i => [i.peer, i.peer_name])]);
  const flip = (l, x) => l.includes(x) ? l.splice(l.indexOf(x), 1) : l.push(x), say = h("p.hint", { role: "status" }), tell = () => say.textContent = r.folder.trim() ? `${explain(r)} ${example(r.folder)}` : "Say in which folder it belongs.";
  const chips = (l, all) => all.map(([k, n]) => { const b = chip(n, l.includes(k), () => { flip(l, k); b.setAttribute("aria-pressed", String(l.includes(k))); tell(); }); return b; });
  const folder = h("input.wide", { value: r.folder, placeholder: "Photos/{year}", oninput: e => { r.folder = e.target.value; tell(); } }); tell();
  const save = () => { r.name = r.name.trim() || r.folder.trim(); if (!r.folder.trim()) return toast("A folder is needed"); const l = [...S.config.organize.rules]; at >= 0 ? l[at] = r : takesAll(r) ? l.push(r) : l.unshift(r); close(); saveRules(l, "Rule saved"); };
  const b = box(h("h1", null, at < 0 ? "New rule" : "Change this rule"), h("p.soft", null, "What you leave empty does not matter to the rule."),
    h("label.field", null, "Category name", h("input.wide", { value: r.name, placeholder: "Holiday photos", oninput: e => r.name = e.target.value })),
    h("fieldset", null, h("legend", null, "Kinds"), h("div.chips", null, chips(r.kinds, Object.entries(KINDS).map(([k, v]) => [k, v[0]])))),
    senders.size ? h("fieldset", null, h("legend", null, "Sent by"), h("div.chips", null, chips(r.devices, [...senders]))) : null,
    h("label.field", null, "Endings", h("input.wide", { value: r.endings.join(", "), placeholder: "pdf, docx", oninput: e => { r.endings = e.target.value.split(/[\s,;]+/).map(x => x.replace(/^\./, "")).filter(Boolean); tell(); } })),
    h("label.field", null, "Words in the name", h("input.wide", { value: r.contains, placeholder: "invoice", oninput: e => { r.contains = e.target.value; tell(); } })),
    h("label.field", null, "Goes to the folder", folder), h("div.chips", { style: "margin-top:9px" }, Object.entries(PARTS).map(([k, n]) => h("button", { "aria-label": `Add ${n} to the folder`, onclick: () => { folder.value = r.folder = r.folder + (r.folder && !r.folder.endsWith("/") ? "/" : "") + k; tell(); } }, "+ " + n))),
    say, bottom(h("button", { onclick: close }, "Cancel"), h("button.main", { onclick: save }, "Save rule")));
  b.classList.add("broad"); open(b);
}
/** Nothing is added before the person saw it, and changed it if they like */
function ideasBox() {
  const have = S.config.organize.rules, l = IDEAS.filter(i => !have.some(r => r.name === i.name)).map(r => ({ r: structuredClone(r), on: r.kinds.length > 0 && r.name !== "Music", n: items.filter(i => !r.kinds.length || r.kinds.includes(i.what)).length }));
  const add = () => { const n = l.filter(x => x.on && x.r.folder.trim()).map(x => x.r); if (!n.length) return toast("Nothing is chosen"); close(); saveRules(n.reduce(insert, [...have]), `${many(n.length, "rule")} added`); };
  const b = box(h("h1", null, "Suggestions"), h("p.soft", null, "Choose what makes sense to you, and change the folders if you like. Files move only after you switch sorting on, or sort them by hand."),
    h("div.card.list", null, l.map(x => h("div.row", null, tick(x.r.name, x.on, v => x.on = v), h("div.fill", null, h("b", null, x.r.name), h("p.soft.small", null, x.n ? `${x.n} received so far` : "None received yet")), h("input", { "aria-label": `Folder for ${x.r.name}`, value: x.r.folder, style: "width:180px", oninput: e => x.r.folder = e.target.value })))),
    bottom(h("button", { onclick: close }, "Cancel"), h("button.main", { onclick: add }, "Add the chosen ones")));
  b.classList.add("broad"); open(b);
}
async function sortBox() {
  const l = await call("preview", { rules: S.config.organize.rules }); if (!l) return;
  if (!l.length) return toast("Everything is where the rules want it");
  const off = new Set(), root = S.config.downloads;
  const go = async () => { const ids = l.map(m => m.id).filter(i => !off.has(i)); close(); if (!ids.length) return; toast("Sorting"); const r = await call("sort", { ids }); if (r) { toast(`${many(r.moved, "item")} sorted` + (r.problems.length ? `, ${r.problems.length} stayed` : "")); if (r.problems.length) open(box(h("h1", null, "Some stayed where they are"), h("p.text.soft", null, r.problems.join("\n")), bottom(h("button.main", { onclick: close }, "Close")))); } };
  const b = box(h("h1", null, `Sort ${many(l.length, "item")}?`), h("p.soft", null, "This is what will move. Take out what should stay. Each one can be put back later."),
    h("div.card.list", null, l.map(m => h("label.row", null, tick(m.name, true, v => v ? off.delete(m.id) : off.add(m.id)), h("div.fill", null, h("b.cut", null, m.name), h("span.soft.cut.small", { title: m.to }, `${m.rule}: to ${m.to.startsWith(root) ? m.to.slice(root.length + 1) : m.to}`))))), bottom(h("button", { onclick: close }, "Cancel"), h("button.main", { onclick: go }, "Move them")));
  b.classList.add("broad"); open(b);
}

// ---- new versions
let later = "";
const news = () => S.update.release, installs = { setup: "Installs and starts again by itself. Your settings and paired devices stay.", appimage: "Replaces this AppImage and starts again. The old one stays next to it with “.old” at the end.", apk: "Android asks you once more. The first time, it opens a setting first: allow Aether Share there, then come back.", deb: "Opens the package in your system's installer, which asks for your password.", rpm: "Opens the package in your system's installer, which asks for your password." };
const install = () => { const v = news().version; confirmBox(`Install ${v}?`, installs[S.package], "Install", async () => { if (await call("install_update") !== undefined && ["deb", "rpm"].includes(S.package)) toast("If no installer opened, use the download page"); }, "Not now"); };
/** On top of every page, once a new version waits, until "Later" */
function updateBar() {
  const r = news(), ready = S.update.now.step === "ready"; if (!r || page === "about" || phone && page === "settings" || later === r.version || !ready && r.size) return null;
  return h("div.card.new", { role: "status" }, tile("up"), h("div.fill", null, h("b", null, ready ? `Version ${r.version} is ready to install` : `Version ${r.version} is available`), h("p.soft.small", null, ready ? "Downloaded and verified. Settings and paired devices stay." : `You have ${S.version}.`)),
    h("div.acts", null, h("button.bare", { onclick: () => { later = r.version; draw(true); } }, "Later"), h("button", { onclick: to(phone ? "settings" : "about") }, "What is new"), ready ? h("button.main", { onclick: install }, "Update…") : null));
}
/** The part of the notes that is about this version, as text: lists and bold words, nothing else */
function notes(t) {
  const bold = l => l.split(/\*\*(.+?)\*\*/).map((x, i) => i % 2 ? h("b", null, x) : x.replace(/\*(.+?)\*/g, "$1").replaceAll("`", "")).filter(x => x !== "");
  const l = t.split(/^### /m)[0].split("\n").map(l => l.trim()).filter(Boolean);
  return l.length ? l.map(l => /^[-*] /.test(l) ? h("p.point", null, ...bold(l.slice(2))) : h("p", null, ...bold(l))) : "No notes were written.";
}
function updateCard() {
  const u = S.update, r = u.release, s = u.now.step, all = r?.size, site = h("button", { onclick: () => call("open_page") }, "Open the download page");
  return h("div.card", { style: phone ? "" : "margin-top:18px" }, h("div.row", { style: "padding:0;border:0" }, tile(r ? "up" : "check", r ? "" : "done"), h("div.fill", { role: "status" }, h("b", null, r ? `Version ${r.version} is available` : s === "checking" ? "Looking for a new version" : u.checked ? "This is the newest version" : "Version " + S.version), h("p.soft.small", null, r ? `You have ${S.version}.${r.published ? " Released " + new Date(r.published).toLocaleDateString([], { dateStyle: "medium" }) + "." : ""}${all && s !== "ready" ? " " + size(all) + " to download." : ""}` : u.checked ? `${S.version}, checked ${when(u.checked)}` : "Not checked yet")),
      h("button", { disabled: s === "checking" || s === "loading", onclick: () => call("check_update") }, s === "checking" ? "Checking…" : "Check now")),
    s === "failed" ? h("div.hint", { role: "alert" }, h("div.fill", null, h("b.bad", null, "That did not work"), h("p.soft", null, u.now.why + ". Nothing was changed. Try again, or get it from the download page."))) : null,
    r ? [h("h2", null, "What is new"), h("div.notes", { tabIndex: 0, role: "region", "aria-label": "Release notes" }, notes(r.notes))] : null,
    s === "loading" ? [h("div.bar", { role: "progressbar", "aria-label": "Download", "aria-valuenow": Math.round(100 * u.now.done / (all || 1)) }, h("i", { style: `transform:scaleX(${u.now.done / (all || 1)})` })), h("p.soft.num", null, `${size(u.now.done)} of ${size(all)}`)] : null,
    r ? h("div.acts", { style: "margin-top:16px" }, s === "ready" ? h("button.main", { onclick: install }, "Install…") : all && s !== "loading" ? h("button.main", { onclick: () => call("load_update") }, s === "failed" ? "Try again" : "Download") : null, site, s === "ready" ? h("span.good", null, "Downloaded, signature verified") : !all ? h("span.soft", null, "This installation has no package of its own. Get the new one from the download page.") : null) : s === "failed" ? site : null,
    h("label.row", { style: "padding:16px 0 0" }, h("div.fill", null, h("b", null, "Update automatically"), h("p.soft.small", null, `Looks once a day and downloads what is new${phone ? ", but not over mobile data" : ""}. You decide when to install it. GitHub sees your IP address.`)), tick("Update automatically", S.config.auto_update, on => config({ auto_update: on }))));
}

// Name, icon, content, and what it belongs to if the phone's bar has no room for it
const PAGES = {
  send: ["Send", "send", () => {
    const list = [...chosen].filter(id => S.devices.some(d => d.id === id)), names = list.map(id => S.devices.find(d => d.id === id).name); chosen = new Set(list);
    const go = async () => { try { await invoke("send_files", { to: list, paths: files }); } catch (e) { return toast(String(e)); } files = []; chosen.clear(); page = "moves"; load(); };
    const pick = async folder => { const l = await call("pick", { folder }); if (l?.length) { files = [...new Set([...files, ...l])]; draw(); } };
    const clear = () => { if (phone) call("drop_files", { paths: files }); files = []; draw(); };
    const add = [h("button" + (files.length ? "" : ".main"), { onclick: () => pick(false) }, files.length ? "Add more…" : "Choose files…"), h("button", { onclick: () => pick(true) }, files.length ? "Add folder…" : "Choose a folder…")];
    return [
      head("Send", "Straight to the other device, encrypted all the way", h("button", { onclick: () => textBox() }, "Send text…")),
      step(1, "What", files.length),
      files.length ? h("div.drop.full", null, tile("file"), h("div.fill", null, h("b.cut", null, files.length === 1 ? base(files[0]) : many(files.length, "file or folder", "files or folders")), files.length > 1 ? h("span.soft.cut.small", null, files.map(base).slice(0, 6).join(", ")) : h("span.soft.small", null, "Ready to send")), h("button.bare", { onclick: clear }, "Clear"), ...add)
        : h("div.drop", null, h("div.say", null, tile("up"), h("b", null, phone ? "Choose what to send" : "Drop files or folders here"), h("p.soft", null, phone ? "Or share it from any other app" : "Or choose them")), ...add),
      h("div", { style: "display:flex;align-items:end" }, step(2, "To whom", list.length), h("span", { style: "flex:1" }), act("again", "Look for devices again", () => call("refresh", {}, "Looking for devices"), ".bare")),
      S.devices.length ? h("div.grid", null, S.devices.map(d => device(d, { "aria-pressed": String(chosen.has(d.id)), onclick: () => { chosen.has(d.id) ? chosen.delete(d.id) : chosen.add(d.id); draw(); } })))
        : h("div.card.none", null, tile("phone"), h("b", null, S.config.discovery ? "Nobody nearby yet" : "Finding devices is switched off"), h("p.soft", null, "Open Aether Share on the other device, in the same network. If it does not appear, or is somewhere else, pair with a code."), h("div.acts", null, h("button", { onclick: invite }, "Show my code"), h("button", { onclick: joinBox }, "Enter a code…"))),
      h("div.go" + (files.length || list.length ? "" : ".idle"), null, h("div.fill", null, h("b.cut", null, !files.length ? "Choose something to send" : !list.length ? "Choose a device" : `To ${names.join(", ")}`), h("span.soft.cut.small", null, !files.length ? "Then a device" : files.length === 1 ? base(files[0]) : many(files.length, "file or folder", "files or folders"))), h("button.main.big", { disabled: !files.length || !list.length, onclick: go }, list.length > 1 ? `Send to ${list.length}` : "Send")),
    ];
  }],
  moves: ["Transfers", "moves", () => {
    const l = [...S.transfers].reverse(), live = l.filter(t => !over(t)), ended = l.filter(over);
    return [head("Transfers", live.length ? `${live.length} on the way` : "What is on its way, and how it ended", h("button", { onclick: to("history") }, "History")),
      live.length ? [h("h2", null, "Now"), h("div.card.list", null, live.map(move))] : ended.length ? null : none("moves", "Nothing on its way", "Keep this open to receive. Files are saved in " + nice(S.config.downloads), h("button.main", { onclick: to("send") }, "Send something")),
      S.texts.length ? [h("h2", null, "Received text"), h("div.card.list", null, S.texts.map((t, i) => h("div.row", null, tile("text"), h("div.fill", null, h("span.soft.small", null, "From " + t.name), h("div.text", null, t.text)), h("button", { onclick: () => navigator.clipboard.writeText(t.text).then(() => toast("Copied")) }, "Copy"), act("x", "Remove this text", () => call("drop_text", { index: i }), ".bare"))))] : null,
      ended.length ? [h("h2", null, "Ended"), h("div.card.list", null, ended.map(move))] : null];
  }],
  files: ["Files", "folder", () => {
    const list = h("div", { "aria-live": "off" }), from = new Map(items.map(i => [i.peer, i.peer_name])), rules = [...new Set(items.map(i => i.category).filter(Boolean))], kinds = Object.keys(KINDS).filter(k => items.some(i => i.what === k));
    if (!kinds.includes(find.what)) find.what = ""; if (!from.has(find.from)) find.from = ""; if (!rules.includes(find.rule)) find.rule = "";
    const fill = () => {
      const l = items.filter(matches), any = Object.entries(find).some(([k, v]) => v && !(k === "days" && v === "0"));
      list.replaceChildren(...(l.length ? [h("p.soft.small", { role: "status", style: "margin:0 0 9px 2px" }, any ? `${l.length} of ${items.length}` : many(items.length, "item")), h("div.card.list", null, l.slice(0, shown).map(file)), l.length > shown ? h("div.none", null, h("button", { onclick: () => { shown += 100; fill(); } }, "Show more")) : ""]
        : [none("search", "Nothing fits", "Try fewer words, or another filter.", h("button", { onclick: () => { find = { text: "", what: "", from: "", days: "0", rule: "" }; draw(true); } }, "Show everything"))]));
    };
    const set = (k, v) => { find[k] = v; shown = 100; draw(true); }; if (items.length) fill();
    return [head("Files", "Everything you received, and where it is now", h("button.with", { onclick: to("sorting") }, icon("sort"), S.config.organize.on ? "Sorting is on" : "Sorting…")),
      items.length ? [h("div.find", null, h("input", { type: "search", id: "find", placeholder: "Name, sender or folder", "aria-label": "Search received files", value: find.text, oninput: e => { find.text = e.target.value; shown = 100; fill(); } }),
          from.size > 1 ? options("Sender", find.from, [["", "Any sender"], ...from], v => set("from", v)) : null, options("When", find.days, [["0", "Any time"], ["1", "Today"], ["7", "Last 7 days"], ["30", "Last 30 days"], ["365", "Last year"]], v => set("days", v)), rules.length ? options("Category", find.rule, [["", "Any category"], ...rules.map(r => [r, r])], v => set("rule", v)) : null),
        kinds.length > 1 ? h("div.chips", { role: "group", "aria-label": "Kind" }, chip("All", !find.what, () => set("what", "")), kinds.map(k => chip(KINDS[k][0], find.what === k, () => set("what", find.what === k ? "" : k)))) : null, list]
        : none("folder", "Nothing received yet", "What others send you is listed here, and saved in " + nice(S.config.downloads), h("button", { onclick: to("devices") }, "Pair a device"))];
  }],
  sorting: ["Sorting", "sort", () => {
    const o = S.config.organize, r = o.rules, swap = (i, j) => { const l = [...r]; [l[i], l[j]] = [l[j], l[i]]; saveRules(l, "Order changed"); };
    return [head("Sorting", "Rules that put received files into folders", h("button", { onclick: to("files") }, "Back to files")),
      h("label.card.row", { style: "margin-top:18px;padding:17px" }, tile("sort"), h("div.fill", null, h("b", null, "Sort new files when they arrive"), h("p.soft.small", null, !r.length ? "Needs a rule first" : o.on ? "The first rule that fits decides. What fits none stays in the main folder." : "Off: files stay where they arrive")), h("input", { type: "checkbox", "aria-label": "Sort new files when they arrive", checked: o.on, disabled: !r.length && !o.on, onchange: e => saveRules(r, e.target.checked ? "New files are sorted from now on" : "New files stay where they arrive", { on: e.target.checked }) })),
      h("h2", null, "Rules", h("span", { style: "flex:1" }), r.length ? h("button", { onclick: ideasBox }, "Suggestions…") : null, h("button", { onclick: () => ruleBox(blank()) }, "New rule…")),
      r.length ? h("div.card.list", null, r.map((x, i) => h("div.row", null, tick(`Use the rule ${x.name}`, x.on, on => saveRules(r.map((y, j) => j === i ? { ...y, on } : y), on ? "Rule is on" : "Rule is off")), h("div.fill", null, h("b", null, `${i + 1}. ${x.name}`), h("p.soft.small", null, explain(x) + " ", h("b", null, example(x.folder))), x.on && r.slice(0, i).some(takesAll) ? h("p.small.warn", null, `Has no turn: rule ${r.findIndex(takesAll) + 1} takes everything. Move this one up`) : null),
          h("div.acts", null, i ? act("up", `Move ${x.name} up`, () => swap(i, i - 1), ".bare") : null, h("button", { "aria-label": `Change the rule ${x.name}`, onclick: () => ruleBox(x, i) }, "Change…"), act("x", `Delete the rule ${x.name}`, () => confirmBox(`Delete the rule ${x.name}?`, "Files that it sorted stay where they are.", "Delete", () => saveRules(r.filter((_, j) => j !== i), "Rule deleted", r.length === 1 ? { on: false } : {})), ".bare")))))
        : none("sort", "No rules yet", "Start with suggestions such as photos, documents, videos and archives, or write your own by kind, sender, date or name.", h("button.main", { onclick: ideasBox }, "See suggestions…")),
      r.length && items.length ? h("div.card.row", { style: "margin-top:16px;padding:17px" }, h("div.fill", null, h("b", null, "Files that are here already"), h("p.soft.small", null, "Shows first what would move, and where to")), h("button", { onclick: sortBox }, "Review and sort…")) : null,
      h("p.soft.small", { style: "margin-top:18px" }, "Sorting only moves a file after it has arrived and was verified. Its content is never changed. If a name is taken, the file gets a number. A folder that you pick for one transfer is always respected.")];
  }, "files"],
  history: ["History", "clock", () => {
    const all = [...S.history].reverse(), list = h("div"), ways = [["", "All"], ["in", "Received"], ["out", "Sent"], ["bad", "Not completed"]];
    const fits = x => past.text.toLowerCase().split(/\s+/).every(w => `${x.title}\n${x.peer_name}`.toLowerCase().includes(w)) && (!past.way || (past.way === "bad" ? x.state !== "done" : x.incoming === (past.way === "in")));
    const entry = x => h("div.row", null, tile(x.incoming ? "down" : "up", x.state === "done" ? "done" : x.state === "failed" ? "failed" : "other"), h("div.fill", null, h("b.cut", null, x.title), h("span.meta", null, h("span", null, `${x.incoming ? "From" : "To"} ${x.peer_name}`), h("span", null, when(x.ended)), h("span.num", null, size(x.bytes))), x.error ? h("p.small.bad", null, x.error) : null), h("span.tag" + (x.state === "done" ? ".good" : ".warn"), null, STATE[x.state]), x.incoming && x.state === "done" && x.place ? act("folder", `Open the folder of ${x.title}`, () => call("open_folder", { path: x.place })) : null);
    const fill = () => {
      const l = all.filter(fits);
      list.replaceChildren(...(l.length ? [h("p.soft.small", { role: "status", style: "margin:0 0 9px 2px" }, l.length < all.length ? `${l.length} of ${all.length}` : many(l.length, "transfer")), h("div.card.list", null, l.slice(0, past.shown).map(entry)), l.length > past.shown ? h("div.none", null, h("button", { onclick: () => { past.shown += 100; fill(); } }, "Show more")) : ""]
        : [none("search", "Nothing fits", "Try fewer words, or another filter.", h("button", { onclick: () => { past = { text: "", way: "", shown: 100 }; draw(true); } }, "Show everything"))]));
    };
    if (all.length) fill();
    return [head("History", "The last 1000 transfers, and how they ended", all.length ? h("button", { onclick: () => confirmBox("Clear the history?", "Files, and the list of received files, stay as they are.", "Clear", () => call("clear_history", {}, "History cleared")) }, "Clear…") : null),
      all.length ? [h("div.find", null, h("input", { type: "search", id: "find", placeholder: "File or device", "aria-label": "Search the history", value: past.text, oninput: e => { past.text = e.target.value; past.shown = 100; fill(); } })),
        h("div.chips", { role: "group", "aria-label": "Which transfers" }, ways.map(([k, n]) => chip(n, past.way === k, () => { past.way = k; past.shown = 100; draw(true); }))), list]
        : none("clock", "No transfers yet", "Every transfer is noted here, with how it ended.")];
  }, "moves"],
  devices: ["Devices", "shield", () => {
    const near = S.devices.filter(d => !d.trusted), own = S.peers.filter(p => p.trusted), out = S.peers.filter(p => p.blocked), at = h("input", { placeholder: "192.168.1.20", "aria-label": "IP address", onkeydown: e => e.key === "Enter" && ask() });
    const ask = async () => { const d = await call("ask_address", { address: at.value }); if (d) toast(`Found ${d.name}`); };
    const change = (p, c) => call("update_peer", { device: p.id, change: c }), on = id => S.devices.some(d => d.id === id && d.online);
    return [head("Devices", "Pairing makes sure a device is the one you mean", h("button", { onclick: joinBox }, "Enter a code…"), h("button.main", { onclick: invite }, "Show my code")),
      h("h2", null, "Paired"), own.length ? h("div.card.list", null, own.map(p => h("div.row", null, tile(kind(p.platform)), h("div.fill", null, h("b.cut", null, p.name), h("span.meta", null, h("span", null, system(p.platform)), h("span.tag" + (on(p.id) ? ".good" : ""), null, on(p.id) ? "Nearby" : "Away"))),
        h("div.acts", null, h("label.soft.auto", null, "Accept without asking", h("input", { type: "checkbox", checked: p.auto_accept, onchange: e => change(p, { auto_accept: e.target.checked }) })),
        h("button.icon.bare" + (p.favorite ? ".warn" : ""), { title: "Favourite", "aria-label": `${p.name} is a favourite`, "aria-pressed": String(p.favorite), onclick: () => change(p, { favorite: !p.favorite }) }, icon("star")),
        h("button", { "aria-label": `Test the connection to ${p.name}`, onclick: async () => { const r = await call("check", { device: p.id }); if (r) toast(`${way(r)}, ${r.rtt_ms.toFixed(1)} ms`); } }, "Test"),
        h("button", { "aria-label": `Forget ${p.name}`, onclick: () => confirmBox(`Forget ${p.name}?`, "Running transfers with it end, and it has to pair again.", "Forget", () => call("forget", { device: p.id })) }, "Forget…"))))) : none("shield", "No paired devices", "Show a code here and scan it with the other device. Only paired devices can send without asking."),
      h("h2", null, "Nearby, not paired"), near.length ? h("div.card.list", null, near.map(d => h("div.row", null, tile(kind(d.platform), "other"), h("div.fill", null, h("b.cut", null, d.name), h("span.soft.small", null, system(d.platform))), h("button", { "aria-label": `Pair with ${d.name}`, onclick: () => call("pair", { device: d.id }) }, "Pair"), h("button.bare", { "aria-label": `Block ${d.name}`, onclick: () => change(d, { blocked: true }) }, "Block")))) : h("p.soft", null, "Nobody else."),
      out.length ? [h("h2", null, "Blocked"), h("div.card.list", null, out.map(p => h("div.row", null, h("b.fill.cut", null, p.name), h("button", { "aria-label": `Unblock ${p.name}`, onclick: () => change(p, { blocked: false }) }, "Unblock"))))] : null,
      h("h2", null, "Find by address"), h("div.acts", null, at, h("button", { onclick: ask }, "Find")), h("h2", null, "Not in the same Wi-Fi?"), h("div.card", null, h("div.row", { style: "padding:0" }, h("div.fill", null, h("b", null, "Hotspot, cable, Bluetooth and more"), h("p.soft.small", null, "What to switch on for each")), h("button", { onclick: waysBox }, "Show how…")))];
  }],
  settings: ["Settings", "gear", () => {
    const c = S.config, line = (t, note, ...x) => h("div.row", null, h("div.fill", null, h("b", null, t), note ? h("p.soft.small.text", null, note) : null), ...x);
    const field = (label, v, f, w = 170, type = "text") => h("input", { "aria-label": label, value: v, type, min: 0, style: `width:${w}px`, onchange: e => f(e.target.value) });
    const net = typeof c.internet === "object" ? "relay" : c.internet, root = "/storage/emulated/0/Download/";
    return [head("Settings", null, h("button", { onclick: to("about") }, "About")), phone ? [h("h2", null, "Updates"), updateCard()] : null,
      h("h2", null, "This device"), h("div.card.list", null, line("Name", "What others see", field("Name", c.name, v => config({ name: v }))),
        line("Found by others", "Announces this device in the local network and looks for others", tick("Found by others", c.discovery, on => config({ discovery: on }))),
        (([t, n]) => line(t, n, tick(t, S.autostart, on => call("set_autostart", { on }))))(phone ? ["Always reachable", "Also when closed, and after the phone was switched on. Uses some battery"] : ["Start at login", "In the background, with a tray icon"]),
        line("Look", null, options("Look", localStorage.look ?? "dark", [["dark", "Dark"], ["light", "Light"], ["system", "As the system"]], v => { localStorage.look = v; look(); }))),
      h("h2", null, "Received files"), h("div.card.list", null,
        phone ? line("Folder", "Inside Download", field("Folder inside Download", c.downloads.startsWith(root) ? c.downloads.slice(root.length) : c.downloads, v => { const f = v.split("/").map(p => p.trim()).filter(p => p && p !== "." && p !== "..").join("/"); f ? config({ downloads: root + f }, "New files go to Download/" + f) : toast("A folder is needed"); }))
          : line("Folder", c.downloads, h("button", { onclick: async () => { const l = await invoke("pick", { folder: true }); if (l[0]) config({ downloads: l[0] }, "New files go there"); } }, "Change…")),
        line("Sorting", c.organize.on ? `${many(c.organize.rules.filter(r => r.on).length, "rule")} in use` : "Off. Files stay where they arrive", h("button", { onclick: to("sorting") }, "Rules…")),
        line("If a name is taken", { rename: "The new file gets a number", overwrite: "The new file gets the name, the old one gets a number", skip: "The new file is not saved" }[c.conflict], options("If a name is taken", c.conflict, [["rename", "Number the new one"], ["overwrite", "Number the old one"], ["skip", "Skip the new one"]], v => config({ conflict: v })))),
      h("h2", null, "Connection"), h("div.card.list", null,
        line("Devices outside this network", net === "off" ? "Off. Transfers stay in the local network, and no server is contacted for them" : "Servers help to find the way. If there is no direct one, a relay passes on data it cannot read", options("Devices outside this network", net, [["off", "Off"], ["public", "iroh's public servers"], ["relay", "My own relay…"]], v => v === "relay" ? relayBox(u => config({ internet: { relay: u } })) : config({ internet: v }))),
        line("Sending limit", "Megabytes a second, 0 for none", field("Sending limit in megabytes a second", c.limit / 1e6, v => config({ limit: Math.round(Math.max(0, v) * 1e6) }), 90, "number")),
        line("Transfers at the same time", null, field("Transfers at the same time", c.parallel, v => config({ parallel: Math.max(1, +v | 0) }), 90, "number")),
        line("Port", "UDP. Also let 45711 and 5353 through the firewall", field("Port", c.port, v => config({ port: Math.min(65535, Math.max(0, +v | 0)) }), 90, "number")))];
  }],
  about: ["About", "info", () => [head("Aether Share", "Files from device to device, without a cloud"), phone ? null : updateCard(),
    h("h2", null, "This installation"), h("div.card", null, h("dl.facts", { style: "margin:0" }, ...[["Version", S.version], ["System", system(S.platform)], ["This device's id", S.id], ["Addresses", S.addresses.join(", ") || "No network"], ["Internet connections", S.config.internet === "off" ? "Off" : "On"], ["Licence", "MIT or Apache-2.0"]].flatMap(([a, b]) => [h("dt", null, a), h("dd", null, b)]))),
    h("p.soft.small", { style: "margin-top:16px" }, "Data between devices is always encrypted. Files appear only after every byte was verified, and nothing is opened by itself.")], "settings"],
};
function move(t) {
  const run = !over(t), share = t.bytes ? t.bytes_done / t.bytes : over(t) ? 1 : 0;
  const what = t.state === "running" ? [`${size(t.speed)}/s`, left(t.seconds_left), way(t.route)] : [t.state === "done" ? (t.incoming ? "Received and verified" : "Sent and verified") : t.error ?? STATE[t.state], run ? way(t.route) : ""];
  return h("div.row", null, tile(t.state === "done" ? "check" : t.incoming ? "down" : "up", t.state === "done" ? "done" : t.state === "failed" ? "failed" : ""), h("div.fill", null, h("div", { style: "display:flex;gap:10px" }, h("b.cut", { style: "flex:1" }, t.title), h("span.soft.num", null, run && t.bytes ? `${Math.floor(share * 100)}% of ${size(t.bytes)}` : size(t.bytes))),
    run ? h("div.bar" + (t.state === "running" ? "" : ".still"), { role: "progressbar", "aria-label": t.title, "aria-valuemin": 0, "aria-valuemax": 100, "aria-valuenow": Math.round(share * 100) }, h("i", { style: `transform:scaleX(${share})` })) : null,
    h("div.num.small" + (t.state === "done" ? ".good" : t.state === "failed" ? ".bad" : ".soft"), null, [`${t.incoming ? "From" : "To"} ${t.peer_name}`, t.files > 1 && run ? `${t.files_done} of ${t.files} files` : "", ...what].filter(Boolean).join(" · ")), run && t.current && t.files > 1 ? h("div.soft.cut.small", null, t.current) : null, t.state === "failed" && !t.incoming ? h("p.soft.small", null, "Send the same files again to go on; what has arrived is kept.") : null),
    h("div.acts", null, t.state === "queued" ? act("up", "Send this next", () => call("first", { transfer: t.id })) : null,
      t.state === "running" ? act("pause", "Pause", () => call("pause", { transfer: t.id, on: true })) : t.state === "paused" ? act("play", "Go on", () => call("pause", { transfer: t.id, on: false })) : null,
      run ? act("x", "Cancel", () => call("cancel", { transfer: t.id })) : t.incoming && t.state === "done" && t.place ? [h("button", { onclick: () => { find = { text: "", what: "", from: "", days: "0", rule: "" }; to("files")(); } }, "See files"), act("folder", "Open its folder", () => call("open_folder", { path: t.place }))] : null));
}

// ---- ways to connect
const WAYS = [["laptop", "Same Wi-Fi or router", "Nothing to do. Devices with Aether Share open find each other. Guest networks often keep devices apart; use another way there."],
  ["phone", "The phone's hotspot", "Switch the hotspot on in the phone's settings, and join it with the other device. No internet is needed."],
  ["file", "USB cable to a phone", "Connect the cable, then switch on USB tethering in the phone's settings, under Hotspot and tethering."],
  ["moves", "Network cable between two computers", "Connect both. If they do not appear within a minute, set IPv4 to “link-local” in the network settings of both."],
  ["shield", "Bluetooth", "Slow, for small files. Pair the devices in the system's settings, switch on Bluetooth tethering on the phone, then connect to the phone's network from the computer."],
  ["search", "By address or VPN", "Enter the other device's address below. It is shown there under About, This installation."],
  ["send", "Somewhere else in the world", "Switch on devices outside this network in the settings of both, then pair with a code once."]];
const waysBox = () => { const b = box(h("h1", null, "Ways to connect"), h("p.soft", null, "Aether Share uses any network both devices are in. A transfer shows which way it takes."), h("div.card.list", null, WAYS.map(([i, t, n]) => h("div.row", null, tile(i), h("div.fill", null, h("b", null, t), h("p.soft.small", null, n))))), bottom(h("button.main", { onclick: close }, "Close"))); b.classList.add("broad"); open(b); };

// ---- boxes
let from = null;
/** A key that is still down, and whether it opened the box: then it must not press a button in there as well */
let down = false, stale = false;
for (const t of ["keydown", "keypress", "keyup"]) addEventListener(t, e => {
  if (e.key !== "Enter" && e.key !== " ") return;
  if (stale) { e.preventDefault(); e.stopImmediatePropagation(); }
  down = t !== "keyup"; if (!down) stale = false;
}, true);
addEventListener("blur", () => { down = stale = false; });
function box(...kids) { return h("div.box", { role: "dialog", "aria-modal": "true", "aria-label": kids[0].textContent }, ...kids); }
function open(b) { stale = down; modal ??= (from = document.activeElement?.getAttribute("aria-label") ?? document.activeElement?.textContent, b); modal = b; draw(); (b.querySelector("input:not([type=checkbox]),textarea") ?? b.querySelector(".end button.main") ?? b.querySelector("button"))?.focus(); }
/** The focus goes back to the button that opened it; the page may have been drawn again since */
function close() { modal = null; draw(true); if (from) [...document.querySelectorAll("#page button")].find(b => (b.getAttribute("aria-label") ?? b.textContent) === from)?.focus({ preventScroll: true }); from = null; }
const bottom = (...x) => h("div.end", null, ...x);
function confirmBox(t, note, yes, f, no = "Cancel") { open(box(h("h1", null, t), h("p.soft", null, note), bottom(h("button", { onclick: close }, no), h("button.main", { onclick: () => { close(); f(); } }, yes)))); }
const far = () => S.config.internet !== "off";
const farNote = again => far() ? null : h("div.hint", null, h("span.fill", null, "Is the other device in another network or city? Both need internet connections. Public servers then see your IP address, never your files."), h("button", { onclick: async () => { await call("set_config", { config: { ...S.config, internet: "public" } }, "Internet connections are on"); again(); } }, "Switch on"));
async function invite() { if (far()) toast("Preparing a code"); const r = await call("invite"); if (r) open(box(h("h1", null, "Pair with a code"), h("p.soft", null, "Scan it with the other device, or copy it over. It works once, for five minutes." + (far() && !r.everywhere ? " No server answers, so it works in the same network only." : "")), farNote(invite), h("img.qr", { alt: "QR code", src: "data:image/svg+xml," + encodeURIComponent(r.svg) }), bottom(h("button", { onclick: () => navigator.clipboard.writeText(r.code).then(() => toast("Copied")) }, "Copy"), h("button.main", { onclick: close }, "Done")))); }
function asking(t, note, field, yes, f) { open(box(h("h1", null, t), h("p.soft", { style: "margin-bottom:14px" }, note), field, bottom(h("button", { onclick: close }, "Cancel"), h("button.main", { onclick: () => { close(); f(field.value.trim()); } }, yes)))); }
const join = code => { toast("Connecting"); return call("join", { code }, "Paired"); };
const joinBox = () => open(box(h("h1", null, "Enter a code"), h("p.soft", { style: "margin-bottom:14px" }, "The other device shows it under Devices, Show my code."), farNote(joinBox), h("textarea", { "aria-label": "Code" }),
  bottom(h("button", { onclick: close }, "Cancel"), window.scanCode ? h("button", { onclick: scanBox }, "Scan…") : null, h("button.main", { onclick: () => { const code = modal.querySelector("textarea").value; close(); join(code); } }, "Pair"))));
async function scanBox() {
  const view = h("div", null); open(box(h("h1", null, "Scan the code"), view, bottom(h("button", { onclick: close }, "Cancel"))));
  try { const code = await window.scanCode(view); if (code) { close(); join(code); } } catch (e) { close(); toast(e.name === "NotAllowedError" ? "The camera is not allowed. You can paste the code instead" : "No camera: " + e.message); }
}
const relayBox = f => asking("Your own relay", "Address of an iroh relay server.", h("input", { "aria-label": "Relay", placeholder: "https://relay.example.org", style: "width:100%" }), "Use", f);
function textBox(text = "") {
  if (!S.devices.length) return toast("Nobody to send text to yet");
  const t = h("textarea", { "aria-label": "Text", value: text }), to = h("select", { "aria-label": "Device" }, S.devices.map(d => h("option", { value: d.id }, d.name)));
  open(box(h("h1", null, "Send text"), t, h("div", { style: "margin-top:12px" }, to), bottom(h("button", { onclick: close }, "Cancel"), h("button", { onclick: async () => { try { t.value = await navigator.clipboard.readText(); } catch { toast("The clipboard cannot be read here; paste with Ctrl+V"); } } }, "Paste"), h("button.main", { onclick: () => { if (!t.value || !to.value) return toast("Text and a device are needed"); close(); call("send_text", { to: [to.value], text: t.value }, "On its way"); } }, "Send"))));
}
// What another device asks comes before everything else
function question() {
  const p = S.pairs[0]; if (p) { const a = ok => call("answer_pair", { device: p.id, ok }); return ["p" + p.id + p.code, () => box(h("h1", null, `Pair with ${p.name}?`), h("p.soft", null, "Only if the other device shows the same digits."), h("div.code.num", null, p.code.slice(0, 3) + " " + p.code.slice(3)), bottom(h("button", { onclick: () => a(false) }, "They differ"), h("button.main", { onclick: () => a(true) }, "They are the same")))]; }
  const t = S.transfers.find(t => t.incoming && t.state === "waiting"); if (!t) return null;
  const known = S.peers.some(p => p.id === t.peer && p.trusted), a = (accept, folder = null) => { if (accept) page = "moves"; call("answer", { transfer: t.id, accept, folder }); };
  return ["o" + t.id, () => box(h("h1", null, `${t.peer_name} wants to send`), h("p", null, h("b.cut", null, t.title), h("span.soft", null, t.files ? `${t.files} ${t.files === 1 ? "file" : "files"}, ${size(t.bytes)}` : "")), known ? h("p.good", { style: "margin-top:10px" }, "Paired device") : h("p.warn", { style: "margin-top:10px" }, "Not paired: this could be anybody using that name."), t.files ? h("p.soft.small", { style: "margin-top:10px" }, `Goes to ${nice(S.config.downloads)}${S.config.organize.on ? ". Your rules then sort it" : ""}`) : null,
    bottom(h("button", { onclick: () => a(false) }, "Decline"), t.files && !phone ? h("button", { onclick: async () => { const l = await invoke("pick", { folder: true }); if (l[0]) a(true, l[0]); } }, "Save in…") : null, h("button.main", { onclick: () => a(true) }, "Accept")))];
}

// ---- drawing
let asked = null, drawn = "";
/** `now`: also while somebody is in a field of the page */
function draw(now) {
  if (!S) return;
  const live = S.transfers.filter(t => !over(t)).length, nav = document.getElementById("nav"), m = document.getElementById("page"), was = document.activeElement;
  const keep = was?.closest("nav")?.tagName, there = PAGES[page][3], wide = innerWidth > 680;
  const entry = ([k, [n, i, , of]]) => h("button" + (of ? ".minor" : ""), { id: "nav-" + k, ...(k === page || k === there && !wide ? { "aria-current": "page" } : {}), onclick: to(k) }, icon(i), h("span", null, n), k === "moves" && live ? h("span.n", { "aria-label": `${live} running` }, live) : (k === "about" || k === "settings" && !wide) && news() ? h("span.n", { "aria-label": "New version" }, "1") : null);
  nav.replaceChildren(h("div.me", null, h("span.mark", { "aria-hidden": "true" }, icon("send")), h("span", null, h("b", null, S.config.name), h("span.soft.small", null, S.config.discovery ? "Visible nearby" : "Hidden"))), ...Object.entries(PAGES).filter(([k]) => k !== "sorting").map(entry));
  if (keep) document.getElementById("nav-" + page)?.focus();
  // Somebody is typing: do not take the field away under their hands
  const busy = !now && m.contains(was) && /INPUT|SELECT|TEXTAREA/.test(was.tagName) && was.type !== "checkbox";
  if (!busy || drawn !== page) {
    const same = drawn === page, at = same ? m.scrollTop : 0, all = () => [...m.querySelectorAll("button,input,select")], label = e => e?.getAttribute("aria-label") ?? e?.textContent, old = all(), f = same ? old.indexOf(was) : -1, mark = f >= 0 && was.id === "find" ? was.selectionStart : null;
    m.replaceChildren(...[updateBar(), ...PAGES[page][2]()].flat(3).filter(Boolean)); m.scrollTop = at; drawn = page;
    // The same button, even if others came or went before it; never a different one in its place
    const l = f >= 0 ? all() : [], e = label(l[f]) === label(was) ? l[f] : l.find(x => label(x) === label(was)) ?? (l.length === old.length ? l[f] : null); e?.focus({ preventScroll: true }); if (mark !== null && e?.id === "find") e.setSelectionRange(mark, mark);
  }
  const q = question(), l = document.getElementById("layer");
  if (q) { if (asked !== q[0]) { asked = q[0]; stale = down; const b = q[1](); l.replaceChildren(b); b.querySelector("button")?.focus(); } }
  else { asked = null; if (modal) { if (l.firstChild !== modal) l.replaceChildren(modal); } else l.replaceChildren(); }
  nav.inert = m.inert = !!l.firstChild; // the keyboard stays in the box
}
function look() {
  const l = localStorage.look ?? "dark"; document.documentElement.dataset.look = l === "system" ? (matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark") : l;
  if (phone) { const m = getComputedStyle(document.body).backgroundColor.match(/\d+/g).map(Number); invoke("bars", { light: m[0] > 128, colour: "#" + m.slice(0, 3).map(x => x.toString(16).padStart(2, "0")).join("") }); }
}
matchMedia("(prefers-color-scheme: light)").addEventListener("change", look);
/** The phone's back button: false if there is nothing to go back to */
window.__back = () => { if (asked) return true; if (modal) { close(); return true; } if (page !== "send") { page = PAGES[page][3] ?? "send"; draw(); return true; } return false; };
document.addEventListener("keydown", e => {
  if (e.key === "Escape" && modal && !asked) return close();
  const k = Object.keys(PAGES).filter(k => k !== "sorting")[+e.key - 1]; if (e.ctrlKey && k) { page = k; draw(); e.preventDefault(); }
});
let soon = null;
window.__TAURI__.event.listen("change", e => { const x = e.payload; if (x?.event === "problem") toast(x.data); if (x?.event === "paired") { close(); toast(x.data.ok ? `${x.data.name} is paired` : `Not paired with ${x.data.name}`); } if (!x?.event || x.event === "items") loadItems(); soon ??= setTimeout(() => { soon = null; load(); }, 60); });
look(); load(); loadItems();
