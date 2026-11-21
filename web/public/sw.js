// kerpic service worker: makes the app installable and keeps thumbnails/previews on the
// device. It is not an offline mode: decisions and lists always come from the server.
//
// - the page ("/", client routes): network-first, so an upgraded kerpic shows at once;
//   the cached copy is only a fallback
// - /assets/* (content-hashed by Vite) and /api/thumb|preview/* (named by content hash):
//   cache-first, since they never change; images capped at MAX_IMAGES entries
// - icons, manifest: stale-while-revalidate
// - everything else under /api: straight to the network

const VERSION = 'v2';
const SHELL = `kerpic-shell-${VERSION}`;
const IMAGES = `kerpic-images-${VERSION}`;
const MAX_IMAGES = 2000;

self.addEventListener('install', (event) => {
  event.waitUntil(caches.open(SHELL).then((cache) => cache.addAll(['/'])).then(() => self.skipWaiting()));
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((k) => k !== SHELL && k !== IMAGES).map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener('fetch', (event) => {
  const { request } = event;
  if (request.method !== 'GET') return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;

  if (url.pathname.startsWith('/api/thumb/') || url.pathname.startsWith('/api/preview/')) {
    event.respondWith(cacheFirst(request, IMAGES));
  } else if (url.pathname.startsWith('/api/')) {
    return; // network only
  } else if (request.mode === 'navigate') {
    // Client-side routes all serve the app shell.
    event.respondWith(networkFirst(new Request('/')));
  } else if (url.pathname.startsWith('/assets/')) {
    event.respondWith(cacheFirst(request, SHELL));
  } else {
    event.respondWith(staleWhileRevalidate(request, event));
  }
});

async function networkFirst(request) {
  const cache = await caches.open(SHELL);
  try {
    const response = await fetch(request);
    if (response.ok) cache.put(request, response.clone());
    return response;
  } catch (e) {
    const hit = await cache.match(request);
    if (hit) return hit;
    throw e;
  }
}

async function cacheFirst(request, name) {
  const cache = await caches.open(name);
  const hit = await cache.match(request);
  if (hit) return hit;
  const response = await fetch(request);
  if (response.ok) {
    await cache.put(request, response.clone());
    if (name === IMAGES) trim(cache);
  }
  return response;
}

async function staleWhileRevalidate(request, event) {
  const cache = await caches.open(SHELL);
  const hit = await cache.match(request);
  const refresh = fetch(request)
    .then((response) => {
      if (response.ok) cache.put(request, response.clone());
      return response;
    })
    .catch(() => hit);
  if (hit) {
    event.waitUntil(refresh);
    return hit;
  }
  return refresh;
}

/** Keep the image cache under MAX_IMAGES entries, dropping the oldest first. */
async function trim(cache) {
  const keys = await cache.keys();
  for (const key of keys.slice(0, Math.max(0, keys.length - MAX_IMAGES))) await cache.delete(key);
}
