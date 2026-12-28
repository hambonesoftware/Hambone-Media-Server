# Chapter navigation and playback metadata

Authenticated `GET /api/media/{id}/probe` continues to return FFprobe's selected format/stream technical fields. When the local trusted FFprobe executable is configured, the response additionally contains:

```json
{
  "chapters": [
    { "title": "Opening", "start_ms": 0, "end_ms": 1250 },
    { "title": "Chapter 2", "start_ms": 1250, "end_ms": 4000 }
  ],
  "playback": {
    "hdr_transfer": "pq",
    "tone_mapping_supported": false,
    "bitmap_subtitle_streams": [],
    "bitmap_subtitles_supported": false
  }
}
```

The chapter timestamps are container chapter times in integral source-timeline milliseconds. A chapter selection is a normal playback seek, not a new arbitrary file/encoder command. For direct media, seek in source seconds. For progressive/incremental HLS that cannot seek locally to the requested source offset, use the existing bounded playback restart at the chapter start_ms. Do not persist the partial EVENT playlist duration as full source duration. Unusual containers with nonstandard edit-list/timestamp discontinuities may require separate source-timeline validation.

Only title and times, never raw chapter tags, IDs, arbitrary paths or metadata, are returned. Titles are plain untrusted text (render with textContent, not HTML), capped at 160 characters with control/bidi marks removed; missing titles use Chapter N. Up to 256 chapters; each start/end must be finite, nonnegative, ordered, nonoverlapping, positive-length, and no more than 24 hours. A known source duration bounds chapter endpoints (a <=250ms rounding discrepancy may be clamped). No chapter metadata, malformed list or unsupported timeline => empty list; format and stream inspection remain usable. A corrupt container/oversized FFprobe output may instead return the existing 422 inspection error.

The existing probe constraints stay in force: authenticated library/rating ACL, trusted configured executable, allowlisted local file demuxer and file-only protocol, MP4 reference restrictions, 2 concurrent probes, 15-second wall time, bounded allocation and 256KiB output. No client-controlled FFprobe options, arbitrary external resources, or media paths in response. [FFprobe documentation](https://ffmpeg.org/ffprobe.html) describes selected entries and chapter tags.

## HDR and image-based subtitle limitations

`playback.hdr_transfer` classifies the first non-attachment video stream's explicit transfer-characteristic tag: `pq` (SMPTE ST 2084), `hlg` (ARIB STD-B67), `sdr` (known SDR tags), or `unknown`. It is detection, **not** proof of HDR mastering, Dolby Vision/HDR10+ support, display output, or conversion. Some files lack trustworthy tags. Direct playback depends on native browser/device decoder, display, and operating-system capabilities. The default H.264/AAC conversion and HLS do not perform HDR to SDR tone mapping, so color/brightness may be incorrect on HDR sources. The separate opt-in CPU progressive tone-map mode is described in [HDR tone mapping](HDR-TONE-MAPPING.md). `tone_mapping_supported` only becomes true for a validated build and eligible source.

[FFmpeg's filter documentation](https://ffmpeg.org/ffmpeg-filters.html#tonemap) explains that the core tone mapping filters require appropriate linear-light conversion; filter availability varies by build. The optional mode uses validated filter availability, known color transfer/primaries/range and generated luma ramp tests. HLS/GPU tone mapping, other source formats and real display/mastering-specific colorimetric quality remain unverified/unimplemented.

`bitmap_subtitle_streams` lists detected image-based PGS, VobSub, DVB or XSUB stream index/codec only (max 32). Existing embedded subtitle extraction supports text formats such as SRT/ASS/WebVTT, not bitmap image conversion, burn-in, or OCR. The normal text track list excludes bitmap tracks, and direct extraction rejects them; use compatible native playback or a text sidecar. `bitmap_subtitles_supported:false` is explicit. [FFmpeg codecs documentation](https://ffmpeg.org/ffmpeg-codecs.html) distinguishes these bitmap formats.

## Reproducible verification

Run `cargo test --locked -p hambone-media-server --lib`; build the executable with `cargo build --locked -p hambone-media-server --bin hambone-media-server`; run `python tests/chapters_smoke.py` with installed FFmpeg/FFprobe and pexpect. The fixture muxes valid and overlapping FFmetadata chapters into generated MKV video, a tagged PQ 10-bit MP4 test pattern, and a tiny synthetic PGS clear-display composition into MKV. It verifies exact chapter times, title fallback, missing/overlapping list rejection, no unrelated tags/path in response, real transfer/bitmap stream **detection only**, blocked unsupported bitmap extraction, authenticated and rating/library-revoked access. No copyrighted source footage, actual HDR mastering, physical HDR display or bitmap rendering is claimed.
