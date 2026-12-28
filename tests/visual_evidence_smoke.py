"""Require intact screenshot evidence for actual desktop/phone fixture workflows."""
import os
from pathlib import Path
import struct
import zlib

folder=Path(os.environ["HMS_VISUAL_DIR"])
expected={
  "desktop-login-1440":(1440,900),
  "desktop-home-1440":(1440,900),
  "desktop-home-768":(768,1024),
  "desktop-home-390":(390,844),
  "desktop-detail-1440":(1440,900),
  "desktop-collections-1440":(1440,900),
  "desktop-settings-1440":(1440,900),
  "desktop-series-1440":(1440,900),
  "pwa-home-390":(390,844),
  "pwa-detail-390":(390,844),
  "pwa-collections-390":(390,844),
  "pwa-player-390":(390,844),
  "pwa-series-390":(390,844),
  "desktop-fast-stream-1440":(1440,900),
  "pwa-fast-stream-390":(390,844),
  "desktop-provider-review-1440":(1440,900),
  "desktop-family-permission-1440":(1440,900),
  "desktop-music-1440":(1440,900),
  "desktop-photo-1440":(1440,900),
  "pwa-music-390":(390,844),
  "pwa-photo-390":(390,844),
  "desktop-download-policy-1440":(1440,900),
  "pwa-download-detail-390":(390,844),
  "desktop-duplicates-1440":(1440,900),
  "pwa-duplicates-390":(390,844),
  "desktop-playback-recovery-1440":(1440,900),
  "desktop-chapters-1440":(1440,900),
  "desktop-fast-chapter-1440":(1440,900),
  "pwa-playback-recovery-390":(390,844),
  "pwa-chapters-390":(390,844),
  "desktop-hdr-option-1440":(1440,900),
  "desktop-hdr-active-1440":(1440,900),
  "pwa-hdr-option-390":(390,844),
}
for name,size in expected.items():
    path=folder/(name+".png")
    payload=path.read_bytes()
    assert 1024<len(payload)<20*1024*1024,(name,len(payload))
    assert payload[:8]==b"\x89PNG\r\n\x1a\n",name
    assert payload[12:16]==b"IHDR" and struct.unpack(">II",payload[16:24])==size,(name,size)
    i=8;ended=False
    while i+12<=len(payload):
        length=struct.unpack_from(">I",payload,i)[0]
        chunk=payload[i+4:i+8+length]
        assert i+12+length<=len(payload),name
        assert zlib.crc32(chunk)==struct.unpack_from(">I",payload,i+8+length)[0],name
        i+=12+length
        if chunk[:4]==b"IEND":
            ended=True;break
    assert ended and i==len(payload),name
print(f"PASS: {len(expected)} actual browser screenshot files captured at expected viewport dimensions with validated PNG integrity; human visual review remains separate")
