"use strict";
// Draws the state that the engine reports. Everything that comes from other devices goes in as text, never as HTML.
const { invoke } = window.__TAURI__.core;
const phone = /Android/.test(navigator.userAgent);
let S = null, page = "send", chosen = new Set(), files = [], modal = null;

const ICONS = {
  send: "M4 12 20 4l-5 16-3.5-6.5z", moves: "M7 4v13m0 0-3-3m3 3 3-3M17 20V7m0 0-3 3m3-3 3 3", clock: "M12 7v5l3 2M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0", shield: "M12 3 5 6v5c0 5 3 8 7 10 4-2 7-5 7-10V6zM9 12l2 2 4-4",
  gear: "M4 7h10M18 7h2M4 17h2M10 17h10M14 4.5v5M6 14.5v5", info: "M12 11v5M12 8h0M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0", phone: "M8 3h8a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM11 18h2",
  laptop: "M5 5h14v10H5zM3 19h18", file: "M7 3h7l4 4v14H7zM14 3v4h4", folder: "M3 6h6l2 2h10v11H3z", again: "M20 11a8 8 0 1 0-2 6M20 5v6h-6", x: "M6 6l12 12M18 6 6 18", pause: "M9 6v12M15 6v12", play: "M8 5l11 7-11 7z", up: "M12 19V6m0 0-6 6m6-6 6 6", star: "m12 4 2.4 5 5.6.7-4 3.9 1 5.4-5-2.7-5 2.7 1-5.4-4-3.9 5.6-.7z", text: "M5 6h14M12 6v13" };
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
const way = r => ({ local: "Local, " + ({ wifi: "Wi-Fi", ethernet: "Ethernet", usb: "USB", hotspot: "hotspot", loopback: "this computer" }[r.medium] ?? "same network"), internet: "Direct over the internet", relay: "Through a relay, encrypted" })[r.scope] ?? "";
const STATE = { queued: "Waits its turn", connecting: "Connecting", waiting: "Waits for an answer", running: "", paused: "Paused", reconnecting: "Connection lost, trying again", done: "Verified", declined: "Declined", cancelled: "Cancelled", failed: "Failed" };
const over = t => ["done", "declined", "cancelled", "failed"].includes(t.state);

let timer;
function toast(t) { const e = document.getElementById("toast"); e.textContent = t; e.className = "on"; clearTimeout(timer); timer = setTimeout(() => e.className = "", 4500); }
async function call(cmd, args, ok) { try { const r = await invoke(cmd, args); if (ok) toast(ok); await load(); return r; } catch (e) { toast(String(e)); } }

let loading = false, again = false;
async function load() {
  if (loading) { again = true; return; }
  loading = true;
  try { S = await invoke("state"); if (S.given.length) { files = S.given; page = "send"; await invoke("drop_given"); } else if (S.given_text) { const t = S.given_text; await invoke("drop_given"); textBox(t); } draw(); } catch (e) { toast(String(e)); }
  loading = false; if (again) { again = false; load(); }
}

// ---- pages
function device(d, extra) {
  return h("button.card.device" + (d.online ? "" : ".away"), extra, h("span.face", null, icon(kind(d.platform))),
    h("span", null, h("b", null, d.name), h("span.soft.cut", null, d.online ? `${system(d.platform)}, ${d.addrs[0]?.replace(/:\d+$/, "") ?? "nearby"}` : `${system(d.platform)}, away`)), d.trusted ? h("span.good", { title: "Paired" }, icon("shield")) : null);
}
const PAGES = {
  send: ["Send", "send", () => {
    const to = [...chosen].filter(id => S.devices.some(d => d.id === id)); chosen = new Set(to);
    const go = async () => { try { await invoke("send_files", { to, paths: files }); } catch (e) { return toast(String(e)); } files = []; chosen.clear(); page = "moves"; load(); };
    const pick = async folder => { const l = await call("pick", { folder }); if (l?.length) { files = [...new Set([...files, ...l])]; draw(); } };
    const clear = () => { if (phone) call("drop_files", { paths: files }); files = []; draw(); };
    const name = p => p.split(/[\\/]/).filter(Boolean).pop() ?? p;
    return [
      head("Send", h("button", { onclick: () => textBox() }, "Send text…"), h("button.icon", { title: "Look again", "aria-label": "Look for devices again", onclick: () => call("refresh", {}, "Looking for devices") }, icon("again"))),
      h("h2", null, "1. What"),
      h("div.drop" + (files.length ? ".full" : ""), null, files.length ? [icon("file"), h("div.fill", null, h("b", null, files.length === 1 ? name(files[0]) : `${files.length} files or folders`), h("span.soft.cut", null, files.map(name).slice(0, 6).join(", "))), h("button.bare", { onclick: clear }, "Clear")] : h("p.soft", null, phone ? "Choose here, or share from any other app" : "Drop files or folders here, or"), h("button", { onclick: () => pick(false) }, "Add files…"), h("button", { onclick: () => pick(true) }, "Add folder…")),
      h("h2", null, "2. To whom"),
      S.devices.length ? h("div.grid", null, S.devices.map(d => device(d, { "aria-pressed": String(chosen.has(d.id)), onclick: () => { chosen.has(d.id) ? chosen.delete(d.id) : chosen.add(d.id); draw(); } })))
        : h("div.card", null, h("b", null, S.config.discovery ? "Nobody nearby yet" : "Discovery is switched off"), h("p.soft", null, "Open Aether Share on the other device, in the same network. If it does not appear, or is somewhere else, pair with a code under Devices.")),
      h("div", { style: "margin-top:22px" }, h("button.main", { disabled: !files.length || !to.length, onclick: go }, to.length > 1 ? `Send to ${to.length} devices` : "Send")),
    ];
  }],
  moves: ["Transfers", "moves", () => {
    const l = [...S.transfers].reverse(), live = l.filter(t => !over(t)), ended = l.filter(over);
    return [head("Transfers"), h("p.soft", null, `Files arrive in ${S.config.downloads}`),
      live.length ? [h("h2", null, "Now"), h("div.card.list", null, live.map(move))] : h("div.card", { style: "margin-top:20px" }, h("b", null, "Nothing on its way"), h("p.soft", null, "Keep this open to receive.")),
      S.texts.length ? [h("h2", null, "Received text"), h("div.card.list", null, S.texts.map((t, i) => h("div.row", null, h("div.fill", null, h("span.soft", null, t.name), h("div.text", null, t.text)), h("button", { onclick: () => navigator.clipboard.writeText(t.text).then(() => toast("Copied")) }, "Copy"), h("button.icon.bare", { "aria-label": "Remove", onclick: () => call("drop_text", { index: i }) }, icon("x")))))] : null,
      ended.length ? [h("h2", null, "Ended"), h("div.card.list", null, ended.map(move))] : null];
  }],
  history: ["History", "clock", () => [
    head("History", S.history.length ? h("button", { onclick: () => call("clear_history", {}, "History cleared") }, "Clear") : null),
    S.history.length ? h("div.card.list", { style: "margin-top:18px" }, [...S.history].reverse().slice(0, 200).map(x => h("div.row", null, icon(x.incoming ? "moves" : "send"), h("div.fill", null, h("b.cut", null, x.title), h("span.soft.cut", null, `${x.incoming ? "From" : "To"} ${x.peer_name}, ${new Date(x.ended * 1000).toLocaleString()}${x.error ? ". " + x.error : ""}`)), h("span.num.soft", null, size(x.bytes)), h("span" + (x.state === "done" ? ".good" : ".bad"), null, STATE[x.state]), x.incoming && x.state === "done" && x.place ? h("button.icon", { title: "Open folder", "aria-label": "Open folder", onclick: () => call("open_folder", { path: x.place }) }, icon("folder")) : null))) : h("p.soft", { style: "margin-top:18px" }, "No transfers yet."),
  ]],
  devices: ["Devices", "shield", () => {
    const near = S.devices.filter(d => !d.trusted), own = S.peers.filter(p => p.trusted), out = S.peers.filter(p => p.blocked), at = h("input", { placeholder: "192.168.1.20", "aria-label": "IP address", onkeydown: e => e.key === "Enter" && ask() });
    const ask = async () => { const d = await call("ask_address", { address: at.value }); if (d) toast(`Found ${d.name}`); };
    const change = (p, c) => call("update_peer", { device: p.id, change: c });
    return [head("Devices", h("button", { onclick: joinBox }, "Enter a code…"), h("button.main", { onclick: invite }, "Show my code")),
      h("h2", null, "Paired"), own.length ? h("div.card.list", null, own.map(p => h("div.row", null, icon(kind(p.platform)), h("div.fill", null, h("b.cut", null, p.name), h("span.soft", null, system(p.platform))),
        h("label.soft", { style: "display:flex;gap:9px;align-items:center" }, "Accept without asking", h("input", { type: "checkbox", checked: p.auto_accept, onchange: e => change(p, { auto_accept: e.target.checked }) })),
        h("button.icon.bare" + (p.favorite ? ".warn" : ""), { title: "Favourite", "aria-label": "Favourite", "aria-pressed": String(p.favorite), onclick: () => change(p, { favorite: !p.favorite }) }, icon("star")),
        h("button", { onclick: async () => { const r = await call("check", { device: p.id }); if (r) toast(`${way(r)}, ${r.rtt_ms.toFixed(1)} ms`); } }, "Test"),
        h("button", { onclick: () => confirmBox(`Forget ${p.name}?`, "Running transfers with it end, and it has to pair again.", "Forget", () => call("forget", { device: p.id })) }, "Forget")))) : h("p.soft", null, "Pairing makes sure a device is the one you mean. It is needed for accepting files without asking."),
      h("h2", null, "Nearby, not paired"), near.length ? h("div.card.list", null, near.map(d => h("div.row", null, icon(kind(d.platform)), h("div.fill", null, h("b.cut", null, d.name), h("span.soft", null, system(d.platform))), h("button", { onclick: () => call("pair", { device: d.id }) }, "Pair"), h("button.bare", { onclick: () => change(d, { blocked: true }) }, "Block")))) : h("p.soft", null, "Nobody else."),
      out.length ? [h("h2", null, "Blocked"), h("div.card.list", null, out.map(p => h("div.row", null, h("b.fill", null, p.name), h("button", { onclick: () => change(p, { blocked: false }) }, "Unblock"))))] : null,
      h("h2", null, "Find by address"), h("div", { style: "display:flex;gap:8px" }, at, h("button", { onclick: ask }, "Find"))];
  }],
  settings: ["Settings", "gear", () => {
    const c = S.config, set = o => call("set_config", { config: { ...S.config, ...o } }, "Saved");
    const line = (t, note, ...x) => h("div.row", null, h("div.fill", null, h("b", null, t), note ? h("p.soft", null, note) : null), ...x);
    const pick = (label, v, l, f) => h("select", { "aria-label": label, onchange: e => f(e.target.value) }, l.map(([k, n]) => h("option", { value: k, selected: k === v }, n)));
    const field = (label, v, f, w = 170, type = "text") => h("input", { "aria-label": label, value: v, type, min: 0, style: `width:${w}px`, onchange: e => f(e.target.value) });
    const net = typeof c.internet === "object" ? "relay" : c.internet;
    return [head("Settings"),
      h("h2", null, "This device"), h("div.card.list", null, line("Name", "What others see", field("Name", c.name, v => set({ name: v }))),
        line("Found by others", "Announces this device in the local network and looks for others", h("input", { type: "checkbox", "aria-label": "Found by others", checked: c.discovery, onchange: e => set({ discovery: e.target.checked }) })),
        (([t, n]) => line(t, n, h("input", { type: "checkbox", "aria-label": t, checked: S.autostart, onchange: e => call("set_autostart", { on: e.target.checked }) })))(phone ? ["Always reachable", "Also when closed, and after the phone was switched on. Uses some battery"] : ["Start at login", "In the background, with a tray icon"]),
        line("Look", null, pick("Look", localStorage.look ?? "dark", [["dark", "Dark"], ["light", "Light"], ["system", "As the system"]], v => { localStorage.look = v; look(); }))),
      h("h2", null, "Files"), h("div.card.list", null, line("Folder", c.downloads, phone ? null : h("button", { onclick: async () => { const l = await invoke("pick", { folder: true }); if (l[0]) set({ downloads: l[0] }); } }, "Change…")),
        line("A file with this name exists", null, pick("Existing files", c.conflict, [["rename", "Keep both"], ["overwrite", "Replace it"], ["skip", "Keep the old one"]], v => set({ conflict: v })))),
      h("h2", null, "Connection"), h("div.card.list", null,
        line("Devices outside this network", net === "off" ? "Off. Nothing leaves the local network, and no server is contacted" : "Servers help to find the way. If there is no direct one, a relay passes on data it cannot read", pick("Internet", net, [["off", "Off"], ["public", "iroh's public servers"], ["relay", "My own relay…"]], v => v === "relay" ? relayBox(u => set({ internet: { relay: u } })) : set({ internet: v }))),
        line("Sending limit", "Megabytes a second, 0 for none", field("Limit", c.limit / 1e6, v => set({ limit: Math.round(Math.max(0, v) * 1e6) }), 90, "number")),
        line("Transfers at the same time", null, field("Transfers", c.parallel, v => set({ parallel: Math.max(1, +v | 0) }), 90, "number")),
        line("Port", "UDP. Also let 45711 and 5353 through the firewall", field("Port", c.port, v => set({ port: Math.min(65535, Math.max(0, +v | 0)) }), 90, "number")))];
  }],
  about: ["About", "info", () => [head("Aether Share"), h("div.card.list", { style: "margin-top:18px" }, [["Version", S.version], ["System", system(S.platform)], ["This device's id", S.id], ["Addresses", S.addresses.join("\n") || "no network"], ["Internet connections", S.config.internet === "off" ? "off" : "on"], ["Licence", "MIT or Apache-2.0"]].map(([a, b]) => h("div.row", null, h("span.soft", { style: "width:150px" }, a), h("span.fill.text", null, b)))), h("p.soft", { style: "margin-top:16px" }, "Data between devices is always encrypted. Files appear only after every byte was verified, and are never opened by this app.")]],
};
const head = (t, ...x) => h("header", null, h("h1", null, t), ...x);
function move(t) {
  const act = (n, label, f) => h("button.icon", { title: label, "aria-label": label, onclick: f }, icon(n)), run = !over(t), share = t.bytes ? t.bytes_done / t.bytes : over(t) ? 1 : 0;
  const what = t.state === "running" ? [`${size(t.speed)}/s`, left(t.seconds_left), way(t.route)] : [t.error ?? STATE[t.state], over(t) ? "" : way(t.route)];
  return h("div.row", null, icon(t.incoming ? "moves" : "send"), h("div.fill", null, h("div", { style: "display:flex;gap:10px" }, h("b.cut", { style: "flex:1" }, t.title), h("span.soft.num", null, run && t.bytes ? `${size(t.bytes_done)} of ${size(t.bytes)}` : size(t.bytes))),
    run ? h("div.bar" + (t.state === "running" ? "" : ".still"), { role: "progressbar", "aria-valuenow": Math.round(share * 100) }, h("i", { style: `transform:scaleX(${share})` })) : null,
    h("div.cut.num" + (t.state === "done" ? ".good" : t.state === "failed" ? ".bad" : ".soft"), null, [`${t.incoming ? "From" : "To"} ${t.peer_name}`, t.files > 1 ? `${t.files_done} of ${t.files} files` : "", ...what].filter(Boolean).join(" · ")), run && t.current && t.files > 1 ? h("div.soft.cut", null, t.current) : null),
    t.state === "queued" ? act("up", "Send this next", () => call("first", { transfer: t.id })) : null,
    t.state === "running" ? act("pause", "Pause", () => call("pause", { transfer: t.id, on: true })) : t.state === "paused" ? act("play", "Go on", () => call("pause", { transfer: t.id, on: false })) : null,
    run ? act("x", "Cancel", () => call("cancel", { transfer: t.id })) : t.incoming && t.state === "done" && t.place ? act("folder", "Open folder", () => call("open_folder", { path: t.place })) : null);
}

// ---- boxes
function box(...kids) { return h("div.box", { role: "dialog", "aria-modal": "true" }, ...kids); }
function open(b) { modal = b; draw(); (b.querySelector("input,textarea") ?? b.querySelector("button"))?.focus(); }
function close() { modal = null; draw(); }
const bottom = (...x) => h("div.end", null, ...x);
function confirmBox(t, note, yes, f) { open(box(h("h1", null, t), h("p.soft", null, note), bottom(h("button", { onclick: close }, "Keep"), h("button.main", { onclick: () => { close(); f(); } }, yes)))); }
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
  const known = S.peers.some(p => p.id === t.peer && p.trusted), a = (accept, folder = null) => call("answer", { transfer: t.id, accept, folder });
  return ["o" + t.id, () => box(h("h1", null, `${t.peer_name} wants to send`), h("p", null, h("b.cut", null, t.title), h("span.soft", null, t.files ? `${t.files} ${t.files === 1 ? "file" : "files"}, ${size(t.bytes)}` : "")), known ? h("p.good", { style: "margin-top:10px" }, "Paired device") : h("p.warn", { style: "margin-top:10px" }, "Not paired: this could be anybody using that name."),
    bottom(h("button", { onclick: () => a(false) }, "Decline"), t.files && !phone ? h("button", { onclick: async () => { const l = await invoke("pick", { folder: true }); if (l[0]) a(true, l[0]); } }, "Save in…") : null, h("button.main", { onclick: () => a(true) }, "Accept")))];
}

// ---- drawing
let asked = null, drawn = "";
function draw() {
  if (!S) return;
  const live = S.transfers.filter(t => !over(t)).length;
  const keep = document.activeElement?.closest("nav")?.tagName;
  document.getElementById("nav").replaceChildren(h("div.me", null, h("b", null, S.config.name), h("span.soft", null, S.config.discovery ? "Visible nearby" : "Hidden")), ...Object.entries(PAGES).map(([k, [n, i]]) => h("button", { id: "nav-" + k, title: n, ...(k === page ? { "aria-current": "page" } : {}), onclick: () => { page = k; draw(); } }, icon(i), h("span", null, n), k === "moves" && live ? h("span.n", null, live) : null)));
  if (keep) document.getElementById("nav-" + page)?.focus();
  // Somebody is typing: do not take the field away under their hands
  const m = document.getElementById("page"), busy = m.contains(document.activeElement) && /INPUT|SELECT|TEXTAREA/.test(document.activeElement.tagName) && document.activeElement.type !== "checkbox";
  if (!busy || drawn !== page) { const at = drawn === page ? m.scrollTop : 0, f = [...m.querySelectorAll("button,input")].indexOf(document.activeElement); m.replaceChildren(...PAGES[page][2]().flat().filter(Boolean)); m.scrollTop = at; if (f >= 0) m.querySelectorAll("button,input")[f]?.focus({ preventScroll: true }); drawn = page; }
  const q = question(), l = document.getElementById("layer");
  if (q) { if (asked !== q[0]) { asked = q[0]; const b = q[1](); l.replaceChildren(b); b.querySelector("button")?.focus(); } }
  else { asked = null; if (modal) { if (l.firstChild !== modal) l.replaceChildren(modal); } else l.replaceChildren(); }
}
function look() {
  document.documentElement.dataset.look = localStorage.look ?? "dark";
  if (phone) { const m = getComputedStyle(document.body).backgroundColor.match(/\d+/g).map(Number); invoke("bars", { light: m[0] > 128, colour: "#" + m.slice(0, 3).map(x => x.toString(16).padStart(2, "0")).join("") }); }
}
matchMedia("(prefers-color-scheme: light)").addEventListener("change", look);
/** The phone's back button: false if there is nothing to go back to */
window.__back = () => { if (asked) return true; if (modal) { close(); return true; } if (page !== "send") { page = "send"; draw(); return true; } return false; };
document.addEventListener("keydown", e => {
  if (e.key === "Escape" && modal && !asked) return close();
  const k = Object.keys(PAGES)[+e.key - 1]; if (e.ctrlKey && k) { page = k; draw(); e.preventDefault(); }
});
let soon = null;
window.__TAURI__.event.listen("change", e => { const x = e.payload; if (x?.event === "problem") toast(x.data); if (x?.event === "paired") { close(); toast(x.data.ok ? `${x.data.name} is paired` : `Not paired with ${x.data.name}`); } soon ??= setTimeout(() => { soon = null; load(); }, 60); });
look(); load();
