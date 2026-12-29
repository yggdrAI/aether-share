// Installs the Windows setup, opens the app as a person would, and lets it receive a file. Only for machines that are thrown away.
//   node scripts/try-windows.mjs setup.exe aether-share.exe
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { randomBytes } from "node:crypto";
import { tmpdir } from "node:os";
import { join } from "node:path";
const [setup, cli] = process.argv.slice(2), sleep = ms => new Promise(r => setTimeout(r, ms));
const T = mkdtempSync(join(tmpdir(), "aether-")), P = n => join(T, n);
const until = async (what, f, s = 60) => { for (let i = 0; i < s * 2; i++) { const r = await Promise.resolve().then(f).catch(() => null); if (r) return r; await sleep(500); } throw Error("waited in vain for " + what); };

execFileSync(setup, ["/S"], { stdio: "inherit" });
const app = join(process.env.LOCALAPPDATA, "Aether Share", "aether-share-desktop.exe");
for (const [n, port] of [["app", 46710], ["cli", 46720]]) { mkdirSync(P(n)); mkdirSync(P(n + "-in")); writeFileSync(join(P(n), "config.json"), JSON.stringify({ name: n, downloads: P(n + "-in"), port, organize: { on: true, rules: [{ name: "Films", on: true, folder: "Films/{year}", endings: ["bin"] }] } })); }
// WebView2 does not listen to environment variables when it runs as administrator, as it does on GitHub; to this it does
execFileSync("reg", ["add", "HKLM\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments", "/v", "aether-share-desktop.exe", "/d", "--remote-debugging-port=9222", "/f"]);
const w = spawn(app, [], { stdio: "inherit", env: { ...process.env, AETHER_SHARE_DATA: P("app") } });
w.on("exit", c => { console.log("the app ended:", c); process.exit(1); });
const page = await until("the window", async () => (await (await fetch("http://127.0.0.1:9222/json")).json()).find(t => t.type === "page"));
const ws = new WebSocket(page.webSocketDebuggerUrl), open = new Map(); let n = 0;
await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
ws.onmessage = m => { const d = JSON.parse(m.data); open.get(d.id)?.(d.result); };
const js = async expression => { const r = await new Promise(ok => { open.set(++n, ok); ws.send(JSON.stringify({ id: n, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } })); }); if (r.exceptionDetails) throw Error(JSON.stringify(r.exceptionDetails)); return r.result.value; };
await until("the page", () => js("!!S && document.getElementById('page').innerText.includes('To whom')"));
console.log("The window shows:", JSON.stringify(await js("document.getElementById('page').innerText")));

writeFileSync(P("film.bin"), randomBytes(100_000_000));
const code = await js("invoke('invite').then(r => r.code)");
const s = spawn(cli, ["--data", P("cli"), "send", code, P("film.bin")], { stdio: "inherit" });
const sent = new Promise(ok => s.on("exit", ok));
// The question is on the screen: press its button
await until("the question", () => js("(() => { const b = [...document.querySelectorAll('#layer button')].find(b => b.textContent.startsWith('Accept')); b?.click(); return !!b; })()"));
if (await sent !== 0) throw Error("sending failed");
if (!readFileSync(P("film.bin")).equals(readFileSync(join(P("app-in"), "Films", String(new Date().getFullYear()), "film.bin")))) throw Error("the file differs");
await js("page = 'files', load()"); await until("the list of files", () => js("document.getElementById('page').innerText.includes('film.bin')")); await sleep(1500);
execFileSync("powershell", ["-NoProfile", "-Command", "Add-Type -A System.Windows.Forms,System.Drawing; $b=[Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object Drawing.Bitmap $b.Width,$b.Height; [Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save('" + join(process.cwd(), "windows.png") + "')"], { stdio: "inherit" });
console.log("Installed, opened, and received 100 MB that are identical, sorted and listed.");
process.exitCode = 0; w.removeAllListeners("exit"); w.kill(); setTimeout(() => process.exit(0), 500);
