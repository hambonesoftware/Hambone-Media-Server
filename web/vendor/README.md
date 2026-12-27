# Local browser playback dependency

hls.js light distribution 1.7.5, retrieved from the upstream npm release
https://www.npmjs.com/package/hls.js/v/1.7.5. The exact upstream minified file
is included unchanged, allowing offline/same-origin loading with no CDN
requests. Apache-2.0 plus upstream copyright notices (see sibling license
files). Source: https://github.com/video-dev/hls.js/tree/v1.7.5.
The npm tarball SHA-512 integrity was verified before extraction:
`sha512-QeE7+eC4fQ5LoeUbfg86tf6M5Nr9LMPMtRCRN42SsKM7AAKGjNULFFlWfKlNZDtBbFBmwQ8VM/pKIcx7TvNE5g==`.
SHA-256 of the exact embedded bundle:
`f7e2119b620b9e46b765e9fb85c4ef8a6295b07cf29b87907425103d76518a7f`.

The Rust server implements HLS job generation, auth, storage and transport.
hls.js is only the existing browser-side Media Source Extensions player.
No Jellyfin, Plex or Emby runtime dependency. The browser uses local
same-origin requests and disables worker/blob script execution; the
CSP permits blob media for MediaSource but not unsafe-eval scripts.
