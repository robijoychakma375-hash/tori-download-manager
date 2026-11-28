# GATE 38.5: HLS AND DASH SEGMENTED TRANSFER

**Document Version:** 1.0.0  
**Status:** Approved & Verified  
**Scope:** HLS VOD, MPEG-DASH Static Transfers, DRM Rejection, SSRF Defense, and Gate 38.6 Muxing Staging  

---

## 1. HLS VOD Transfer Architecture

The `HlsTransferCoordinator` handles HTTP Live Streaming (HLS) Video-On-Demand content:
1. **Master Playlist Resolution:** Fetches and parses multivariant playlists, selecting the optimal video variant based on user bandwidth or format preferences.
2. **Media Playlist Traversal:** Sequences segments (`#EXTINF`), resolves relative segment URLs against the effective base URL, and detects initialization headers (`#EXT-X-MAP`).
3. **Byte-Range Segments:** Parses `#EXT-X-BYTERANGE:length@offset` tags, requesting exact ranges from consolidated media containers.
4. **Discontinuity Handing:** Tracks `#EXT-X-DISCONTINUITY` boundaries, ensuring timestamp and decoder transitions are flagged for the muxing stage.
5. **Bounded Concurrency:** Limits concurrent segment fetches to `MAX_HLS_CONCURRENT_SEGMENTS = 4` to prevent server throttling and out-of-order segment memory bloat.

---

## 2. MPEG-DASH Static Transfer Architecture

The `DashTransferCoordinator` manages static MPEG-DASH MPD streaming:
1. **MPD Manifest Parsing:** Traverses XML Periods, AdaptationSets, and Representations.
2. **Segment Addressing:** Supports both `SegmentTemplate` (with `$Number$`, `$Time$`, and `$RepresentationID$` substitution) and explicit `SegmentList` addressing.
3. **Initialization Segment:** Fetches and caches track initialization segments (`init.mp4` / `init.m4s`) prior to media segments.
4. **Track Separation:** Dedicated separate download sessions for video and audio tracks, writing to isolated staging files:
   - Video track: `<part_dir>/staging_video_<task_id>.m4s`
   - Audio track: `<part_dir>/staging_audio_<task_id>.m4s`
   - Premature direct publication is strictly prohibited. Final muxed container publication is deferred to Gate 38.6 FFmpeg processing.

---

## 3. Segment Security and DRM Enforcement

### Strict Per-Segment SSRF Validation
Because HLS and DASH manifests originate from untrusted external servers, every segment URL must pass `validate_url_with_policy`:
- Private IPv4 ranges (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16) blocked.
- Loopback (127.0.0.1/8, ::1) blocked.
- Cloud metadata service (`169.254.169.254`) blocked.
- Protocol restricted strictly to `http` and `https`.

### DRM & Protected Content Rejection
TORI Download Manager strictly complies with DRM and copy-protection boundaries:
- HLS encryption methods such as `SAMPLE-AES`, FairPlay (`com.apple.streamingkeydelivery`), and Widevine are detected and rejected at parse time.
- DASH `ContentProtection` elements specifying DRM schemes (e.g. `urn:uuid:edef8ba9-79d6-4ace-a3c8-27dcd51d21ed`) trigger immediate rejection with clear user-facing messaging:
  `"TORI does not bypass DRM or unauthorized encryption."`
