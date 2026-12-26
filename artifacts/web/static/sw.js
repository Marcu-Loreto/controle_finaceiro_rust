// Guarda somente ativos públicos. Páginas com dados nunca entram em cache.
const CACHE = "casa-v1";
const ASSETS = ["/static/app.css", "/static/app.js", "/static/icon-192.png", "/static/icon-512.png", "/static/offline.html"];
self.addEventListener("install", (e) => e.waitUntil(caches.open(CACHE).then((c) => c.addAll(ASSETS)).then(() => self.skipWaiting())));
self.addEventListener("activate", (e) => e.waitUntil(caches.keys().then((k) => Promise.all(k.filter((n) => n !== CACHE).map((n) => caches.delete(n)))).then(() => self.clients.claim())));
self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (e.request.method !== "GET" || url.origin !== location.origin) return;
  if (ASSETS.includes(url.pathname)) e.respondWith(fetch(e.request).catch(() => caches.match(url.pathname)));
  else if (e.request.mode === "navigate") e.respondWith(fetch(e.request).catch(() => caches.match("/static/offline.html")));
});
