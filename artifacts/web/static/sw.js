// Guarda somente ativos públicos. Páginas com dados, APIs e respostas privadas nunca entram em cache.
// A versão é preenchida pelo servidor a partir do conteúdo dos arquivos abaixo.
const CACHE = "casa-__VERSION__";
const ASSETS = ["/static/app.css", "/static/app.js", "/static/icon-192.png", "/static/icon-512.png",
  "/static/offline.html", "/static/unconfirmed.html"];
// Falhas de gateway (túnel ou servidor desligado).
const DOWN = [502, 503, 504, 520, 521, 522, 523, 524, 530];

self.addEventListener("install", (e) => e.waitUntil(
  caches.open(CACHE).then((c) => c.addAll(ASSETS.map((u) => new Request(u, { cache: "reload" }))))));
// A versão nova só assume quando a pessoa toca em "Atualizar" (não interrompe um lançamento).
self.addEventListener("message", (e) => { if (e.data === "skip-waiting") self.skipWaiting(); });
self.addEventListener("activate", (e) => e.waitUntil(
  caches.keys().then((keys) => Promise.all(keys.filter((n) => n.startsWith("casa-") && n !== CACHE).map((n) => caches.delete(n))))
    .then(() => self.clients.claim())));

const fallback = (name) => caches.open(CACHE).then((c) => c.match(name));

async function navigate(request) {
  const read = request.method === "GET";
  try {
    const response = await fetch(request);
    if (DOWN.includes(response.status)) return fallback(read ? "/static/offline.html" : "/static/unconfirmed.html");
    return response;
  } catch {
    // Num envio, o servidor pode ter gravado antes de a conexão cair: não afirmar nem que sim nem que não.
    return fallback(read ? "/static/offline.html" : "/static/unconfirmed.html");
  }
}

self.addEventListener("fetch", (e) => {
  const url = new URL(e.request.url);
  if (url.origin !== location.origin) return;
  if (e.request.mode === "navigate") e.respondWith(navigate(e.request));
  else if (e.request.method === "GET" && ASSETS.includes(url.pathname)) {
    e.respondWith(fetch(e.request).catch(() => fallback(url.pathname)));
  }
});
