"use strict";
// Public immutable shell assets only; bump release when shell changes.
const CACHE="hambone-client-shell-v1.0.0-2";
const SHELL="/client/";
const ASSETS=[SHELL,"/client/app.js","/client/style.css","/client/manifest.webmanifest","/client/icon-192.png","/client/icon-512.png","/client/apple-touch-icon.png"];
const allowed=new Set(ASSETS);
self.addEventListener("install",event=>event.waitUntil((async()=>{
  const cache=await caches.open(CACHE);
  await Promise.all(ASSETS.map(async path=>{
    const request=new Request(path,{credentials:"omit",cache:"reload"});
    const response=await fetch(request);
    if(!response.ok||response.redirected)throw Error("Public shell asset unavailable");
    await cache.put(path,response);
  }));
  await self.skipWaiting();
})()));
self.addEventListener("activate",event=>event.waitUntil((async()=>{
  for(const key of await caches.keys())if(key.startsWith("hambone-client-shell-")&&key!==CACHE)await caches.delete(key);
  await self.clients.claim();
})()));
self.addEventListener("fetch",event=>{
  const request=event.request,url=new URL(request.url);
  // Never intercept API, media, artwork, credentials, other origins, queries or ranges.
  if(request.method!=="GET"||url.origin!==self.location.origin||url.search||request.headers.has("Range"))return;
  if(request.mode==="navigate"&&(url.pathname===SHELL||url.pathname==="/client/index.html")){
    event.respondWith(fetch(request).catch(async()=>{const cached=await caches.match(SHELL,{cacheName:CACHE});return cached||Response.error();}));
    return;
  }
  if(!allowed.has(url.pathname)||url.pathname===SHELL)return;
  event.respondWith((async()=>{
    const cached=await caches.match(url.pathname,{cacheName:CACHE});
    return cached||fetch(request);
  })());
});
