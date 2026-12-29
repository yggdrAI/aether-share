"use strict";
// Gives the page what Tauri gives it on the desktop, so that app.js is the same everywhere
(() => {
  const waiting = new Map(), listeners = [];
  let count = 0;
  const invoke = (cmd, args) => new Promise((ok, no) => { waiting.set(++count, [ok, no]); Host.invoke(count, cmd, JSON.stringify(args ?? {})); });
  window.__reply = (id, a) => { const w = waiting.get(id); waiting.delete(id); if (w) "error" in a ? w[1](a.error) : w[0](a.ok); };
  window.__event = payload => listeners.forEach(f => f({ payload }));
  window.__TAURI__ = { core: { invoke }, event: { listen: (_, f) => { listeners.push(f); } } };
  Object.defineProperty(navigator, "clipboard", { value: { writeText: text => invoke("copy", { text }), readText: () => invoke("paste") } });

  /** Shows the camera until it sees an invitation; null if the person gives up */
  window.scanCode = async into => {
    const stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: "environment", width: { ideal: 1280 }, height: { ideal: 720 } } });
    const video = document.createElement("video"), canvas = document.createElement("canvas"), pen = canvas.getContext("2d", { willReadFrequently: true });
    video.className = "camera"; video.muted = true; video.playsInline = true; video.srcObject = stream;
    into.replaceChildren(video);
    try {
      await video.play();
      while (into.isConnected) {
        await new Promise(r => setTimeout(r, 120));
        const k = Math.min(1, 720 / Math.min(video.videoWidth, video.videoHeight)), w = Math.round(video.videoWidth * k), h = Math.round(video.videoHeight * k);
        if (!w || !h) continue;
        canvas.width = w; canvas.height = h; pen.drawImage(video, 0, 0, w, h);
        const p = pen.getImageData(0, 0, w, h).data, light = new Uint8Array(w * h);
        for (let i = 0; i < light.length; i++) light[i] = (p[4 * i] * 3 + p[4 * i + 1] * 6 + p[4 * i + 2]) / 10;
        let s = ""; for (let i = 0; i < light.length; i += 32768) s += String.fromCharCode(...light.subarray(i, i + 32768));
        const code = await invoke("scan", { width: w, data: btoa(s) });
        if (code) return code;
      }
      return null;
    } finally { stream.getTracks().forEach(t => t.stop()); }
  };
})();
