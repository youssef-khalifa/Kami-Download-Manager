# Video and stream download, muxing and conversion findings

Target: Internet Download Manager 6.42.35.2, `C:\Program Files (x86)\Internet Download Manager`. Read-only static analysis with REA 6.10.1 (Ghidra 12.2); nothing was executed.
Binaries covered: `IDMan.exe` (32-bit MFC/C++, MAIN session), `idmvconv.dll`, `IDMVMPrs.dll` and, for the panel data, `IDMNetMon.dll` (MEDIA session, sha256 471387fe…, f9fe31b6…, 98631274…). `idmvs.dll` was not analysed.
Functions are unnamed, so each is identified by entry address. `0x40xxxx`-`0x76xxxx` = IDMan.exe. `0x100xxxxx` = the DLL named in the statement.
"+0xNNN" = field of the IDMan download object. Inside session code the same object is seen through a sub-structure whose offsets are 0x20 lower (stream type +0x354 is seen as +0x334).
Protected content is reported only as far as what the application does when it meets it.

## Evidence index

| evidence_id | tool | what it covers |
|---|---|---|
| ev_1d853de50397b0 | binary_overview (IDMan.exe) | 18,801 functions, 6,979 strings |
| ev_954e744bfcacf48d, ev_e9d9ee3d43ce1ba3 | search_strings (RTTI) | media class names in IDMan.exe |
| ev_b387a3d732c7a4c6, ev_565d76c9360cb51f | search_strings, xrefs | HLS tag literals 0x6b7104-0x6b724c and their users |
| ev_0cf25b729a6d9aa3, ev_35a11fbb7f24db22, ev_99c10cf3c0559ab6, ev_2b2a4133e9ff6381 | procedure_pseudo_code 0x5a0590, 0x59fd70, 0x59fa00, 0x59ff40 | IDMan playlist parser |
| ev_6add7e3989a0d545, ev_6b75a45262241eee, ev_548a16b7d490cd11, ev_80199a915cdb93f2, ev_6a1af150b02be2a7, ev_fe25ed65b9ad4145, ev_288d9e3aee013336 | procedure_pseudo_code | playlist helpers (byte range, append, trim, attributes) |
| ev_dc31d8ea6f2a360f | read_bytes 0x6b724c | end-of-list literal |
| ev_465d73ec12fb828c, ev_ecb4a787c032875f, ev_a5d8fecafa2799db, ev_18a7b891eb6b53eb, ev_443c5956c598a481, ev_253fc1b7eb89b64a, ev_ff16e556695fffae, ev_b26ca4ed2c0007d6 | xrefs, procedure_pseudo_code 0x570720, 0x55b4e0, 0x596cb0 | playlist to fragment list, manifest dispatch, connection count, callers |
| ev_17bc7b49affe1dda, ev_c50bdc45f1ad99a2, ev_5d878c7e33ee6af7, ev_098b684c2fd03b6e, ev_b835b24658d065b2, ev_55148d38d06ae41e | search_bytes, procedure_pseudo_code 0x5c2ae0, 0x427630, search_strings, xrefs | protected-content error and message |
| ev_8b11b18af1ff0dd5, ev_8d4b42e5fb7132fa, ev_27431056d3335d5d | search_bytes (IDMan.exe) | encryption box names |
| ev_a2568f3eda5db195, ev_dd06bd7e5d058313, ev_322478ad37fc11b7, ev_dcb4ab2cb4d8e910, ev_d14f1362e6fa3145, ev_84a4bab3b78c6556, ev_66f728a2d467c5c8, ev_1ebf7f9fb95b63ff | procedure_pseudo_code, xrefs | fragment list: create, append, save, load, mark done |
| ev_6554195149d85790, ev_ff6fb41e667fa9bc, ev_8a5ecb1aae7c6538, ev_7573d9cdf5503caa, ev_30a77e05ee42f51c, ev_9b9225ae7fbbcb09 | procedure_pseudo_code 0x58de00, 0x582b10, 0x594f50, 0x594da0, 0x561db0, 0x55fec0 | segment scheduling, failure, resume, assembly |
| ev_5e9c58b8c344837f, ev_077a0d652c14b13e, ev_700d83db6b0df0f2 | procedure_pseudo_code 0x55aa10, xrefs, 0x599cd0 | DASH entry, session start per stream type |
| ev_ef28efcc28b712cb, ev_b720cf82f650cbe6, ev_e0b186fa6c082e71, ev_748dc2f339f1582c, ev_d4f364b303719dea | xrefs | JSON-manifest and paired-stream literals |
| ev_a5456d6636ec3fe9, ev_371f0114bab13af3, ev_65d47ad5d20711dd, ev_982931bd93b81339, ev_ff179fcba561e961 | procedure_pseudo_code 0x427f10, 0x48aef0, 0x42b010, search_bytes | link intake, stream type writers |
| ev_b7fb3f4f1857b138, ev_690db25c1d6eee7f, ev_808b0712f76efbfe, ev_2e447daf015ec0f8, ev_80b25a0a123b0926 | search_bytes | readers of stream type and pair type |
| ev_d047c5d661970329, ev_09cf60844aee80ba, ev_83b82ce1d6ad5de6, ev_7135b71f7b8346d7, ev_89708a9042b4f284, ev_2a281d914f73383a | procedure_pseudo_code 0x5908f0, 0x597c90, 0x58ab90, 0x558d30, 0x597670, 0x5704a0 | response handling, audio start, JSON and segment-count streams |
| ev_7d5e6d9ff4a66c46, ev_1837e3642b06bbed, ev_8652be75b6ca1d4d, ev_4c1d058dca1591b2, ev_8e226a86008e6af1, ev_876d9416fa1a46f5, ev_4ad7d56bd0596bb7 | procedure_pseudo_code 0x4774e0, 0x477bb0, 0x4a3cb0, 0x5c9bf0, 0x595c70, xrefs, search_bytes | live streams |
| ev_49ea6ac0ba149aae, ev_d013ed2f2832c015, ev_6032627563186523 | procedure_pseudo_code 0x5c0400, 0x5baf50, 0x5d2a40 | finalise and mix decision tree, container detection |
| ev_63a44621dc318071, ev_3eeaf3812d65a6fe, ev_9d40a5982ce8f237, ev_2ecd32b036915a21, ev_32ce39e85ff18e72 | procedure_pseudo_code 0x5cf8c0, 0x5cf9a0, 0x5cf380, 0x5cf020, 0x5cf760 | TS mixer and TS scan |
| ev_947bb81dd5ecd3f7, ev_ca0fc568faf01cc3, ev_0efcfbfd5034bca3, ev_7c59caa601683b53, ev_80691d6bd6a92417, ev_94083b26cc3c505d, ev_914fb22d083b4f92, ev_03062ed429a51d1b | procedure_pseudo_code 0x5a6eb0-0x5a80c0 | wrappers around the MP4 code and idmvconv.dll |
| ev_a36e2c3ef0ebe5d0, ev_c25c4728d5912aae, ev_dad6f7c48d4fdfa4, ev_396bf83ffed059c0, ev_50eb35cede356c69, ev_79b23547cd05c4cc, ev_3eab17ba3766815c, ev_c74c3731fdb13d69, ev_6965c692dce7fffb | procedure_pseudo_code 0x5a6c30-0x5aaae0 | in-house MP4 rewriter and mixer |
| ev_f645251a9da3b78b, ev_8577ffade64a50c6, ev_983997061817ac4d, ev_90d1ae43b1a7b3cc, ev_014d1bd11caa8f2b, ev_86fffaf5ad073943, ev_254ffc824092e5f3, ev_193b53b8811806d0 | search_bytes (IDMan.exe) | MP4 boxes present |
| ev_1e6b2f428229f1f3, ev_707847860fd41434, ev_f4a6bb9b13ca6ee4, ev_5b94dc0acb883ef3, ev_45bab66be1a076ff, ev_a834fa68fb550740, ev_f6baf768631ef0fa, ev_bde5f8f590967ea8, ev_144d4cc41ccd619b, ev_2855ee9622be3e2d, ev_e34570ae8e7a3224, ev_22bfcf10c06292b7, ev_8ff12a7ff3833f1e | search_bytes (IDMan.exe) | codec, subtitle, event, chapter and tag names absent |
| ev_2ecd12c8d11a4920, ev_b4c8503b1c558d47 | search_strings (IDMan.exe) | idmvconv export names referenced and not referenced |
| ev_341ed2f3ff344002, ev_a0e9fa85d351a357, ev_4f1d0d572f207b76, ev_8a682af81bbdc825, ev_e5b1a04262ac8189, ev_b024593aa1babb09, ev_235a26ceb5cfb596, ev_0b4f2759b39c2ce9 | search_strings, read_function_instructions | extensions, media texts, quality labels, protocols, temp names, text table |
| ev_a2095aeceb412691, ev_134aad12d30c01b9, ev_a13208bc5ffb7ead, ev_0960cf47527bad85, ev_ac528506f0b39410, ev_1b4a86e5571c8127 | xrefs | users of live, not-mixed, mixing, conversion-error and panel-size texts |
| ev_1edcb368b3cd0a6e | search_strings | registry-style names about panel, video, conversion |
| ev_e920b439c764f909, ev_82a98996a210b962, ev_6836fc28e6099928, ev_fd753675057d8f1e, ev_4e4c99f162ea0cfc, ev_90491c303dcaacf9, ev_625bbd0a46531aae | procedure_pseudo_code 0x4428b0, 0x445190, 0x45b8b0, 0x5c6fd0, 0x4a7040, 0x404f20, 0x440e70 | file dialog, completion dialog, VP9 check, naming, progress window, panel size dialog, file info dialog |
| ev_6669196edcf84f04, ev_ec7f31d23a9dfc5d, ev_d0ddc7d1605de75f, ev_e3e62253efb962a4 | binary_overview, inspect_native_exports, search_strings (idmvconv.dll) | overview, 13 exports, texts, class names |
| ev_30d78b3900f20af7, ev_2724ffa8b45dde83, ev_f03e8d6ed08b2389, ev_4bd369adf1c41d35, ev_b33c0539f59ec73b, ev_a0b67417c634ac41 | procedure_pseudo_code (idmvconv.dll) | IsFormatSupported, IsFormatSupported2, allow-list |
| ev_4554a9377d845a63, ev_89b7298edfd1e46c, ev_46f5972ba45cc547, ev_7bb8b7d722bf0dc3 | procedure_pseudo_code, instructions | ConvertFlvToMp4, FLV codec labels |
| ev_9f868e4abf285d80, ev_3373417f62d18c2b, ev_b297e0df43ea3600 | procedure_pseudo_code | ConvertAACtoTS2 |
| ev_41bd1260678ce3b2, ev_3fdf65cc8462a8ff, ev_a0fe3a5c64e7876a, ev_332da4344f5e4280, ev_2ab15894927711f9, ev_d494d2b29c1aa0c4 | procedure_pseudo_code | TS operations of idmvconv.dll |
| ev_613c2a0d9d9b889c, ev_00021eeb89109559, ev_a383f000d78fe83b, ev_aa55dbebc6609cd9, ev_aaa33a68cd4f669c | procedure_pseudo_code, search | TS stream types and stream selection |
| ev_90275279ba70e5da, ev_a1df655368cd2c71, ev_925af72d9c20bfd1 | procedure_pseudo_code, instructions, xrefs | Matroska codec id map |
| ev_5ccd639390364fa1, ev_edb48cecbb837bea, ev_0d00fd64e3283707, ev_7ac144ee2ace0fd4, ev_6b3be5139876f7d1, ev_0b1bd0e867e988a3, ev_cd3c9d2743dde13b, ev_9ad77b0ecd0b7984, ev_f78675c39bfe8976 | procedure_pseudo_code, search_bytes | MKV mux, WebM normalise, -101 error, buffer size |
| ev_8f9b70d0f6ff6f13, ev_657ffd686e655cd7, ev_c90d9e94cacb3d9d, ev_cbc1ceab854cc29f, ev_490e0253f3d11fce, ev_104c140b352eda33, ev_2b07abacf276fbc1, ev_73686258c6f32cd8, ev_aa15776e212a7d0c, ev_aa61ffa49b5f7af8, ev_bdce283b0ee81618, ev_34abb1cfb1c11216 | search_bytes, procedure_pseudo_code | Matroska elements written and not written, tags, info |
| ev_80a4abe15d83836e, ev_cae96aebc3dea759, ev_5dad6cc665778f1f, ev_aec4aa8e8d91952d, ev_c2f7a4004865775e, ev_78b2003805969d26, ev_154b79d3b1e84cad, ev_3b5946579cb9c94e, ev_af625df9ca000f23, ev_0ff9f2d543b09293, ev_c6b77e5d2c4ce6cd, ev_039a73c25fff321e | search_bytes (idmvconv.dll) | codec, encryption and fragment-box names |
| ev_768d1d4ed7152420, ev_5d83cde0aa643e01 | inspect_native_exports, search_strings (IDMVMPrs.dll) | exports, MPD vocabulary |
| ev_d259a1bac04f262b, ev_2bc1fa3e34880366, ev_e24e4f3df0dec2cf, ev_e39062b7ddb467e0 | procedure_pseudo_code, instructions, read_bytes | Parse1, GetMPDParserInfo, method table 0x1003d958 |
| ev_23dfa1f1a2b4327a, ev_561762fe6437e49c, ev_883291a84d896af3, ev_6d5009509fc29506, ev_001b80ca7ce05348, ev_79a52cade5ef7ac7, ev_e24e54a022dd4ea6, ev_41047653094315cb, ev_ceb61332d3a09c3c | procedure_pseudo_code 0x10002340, 0x1000a8a0, 0x10009c30, 0x1000ab90, 0x1000ae40, 0x100020c0, 0x10009310, 0x1000a5e0, 0x100098e0 | track list, representation choice, segment expansion, item format |
| ev_dbca5585c7cbf3db, ev_2168a333b7256d63, ev_2bf7d627958f3075, ev_c569f6ac5447ab7c, ev_6d2717733c82befa, ev_9159721f76b7bf2e, ev_559c2d0172c08e92, ev_469b0124cd90704c | procedure_pseudo_code, xrefs | MPD element parsers, ContentProtection use |
| ev_a437b7b5a5ba23c8 | search_strings (IDMNetMon.dll) | panel labels, link prefixes, site rules, HLS tags |
| ev_0fa9a2a8138c4caa, ev_003d34cfb841a98c, ev_1a798b4c6de6323b, ev_cfaa0ccf377e377e, ev_71ca86dd4f044872, ev_c2bad074c7d846e2 | procedure_pseudo_code 0x1000e7d0, 0x1003a4e0, 0x1000db50, 0x10045450, 0x10042bb0, 0x10043f40 | panel items: HLS, DASH, HDS, YouTube |
| ev_80f420a69c2a9160, ev_2ff99cc48193b7d2, ev_bbdff1207f4306bc, ev_fb5db764f71f19b0, ev_7397edaa74c50bd2 | procedure_pseudo_code 0x1002b2a0, 0x1002be70, 0x1002c330, 0x1003b0e0, 0x100382c0 | panel-side HLS parser, parser DLL loading, scheme list |
| ev_6926ec01cda50468, ev_81cdf479473c4c1e, ev_97239505728b1ec7, ev_b357038df102ae79, ev_cbff4524a87eec53, ev_143306378202b47c, ev_fbc40c6e72732dd9, ev_b4f77db737f2b34d | xrefs (IDMNetMon.dll) | users of label texts and type lists |

## Observed

### Components
1. IDMan.exe carries its own media classes (RTTI): `CM3UParser` with MediaSegment, MediaPlaylist, MPLVariant and MasterPlaylist types, `CFragmentsList`, `CMp4Converter`, `CMp4DashReader`, `CSidxParser`, `CTSReader`, `CTSAVMixer`, `CTSOutBeffer`, `CPMTStream`, `CPMTNetworksPIDs`, plus AMF, `RTMPSession`, `MMSSession` and `HTTPSession` — search_strings, ev_954e744bfcacf48d, ev_e9d9ee3d43ce1ba3.
2. IDMan.exe names six idmvconv.dll operations: MuxMP4AndMKVToMKV, MuxMP4AndMKVToMKV_withProgress, MuxMKVAndMKVToMKV, MuxMKVAndMKVToMKV_withProgress, ConvertAACtoTS2, NormalizeWebmAudioStream_withProgress — search_strings, ev_2ecd12c8d11a4920.
3. idmvconv.dll exports 13 operations; ConvertFlvToMp4, ConvertTsToMp4, IsFormatSupported, IsFormatSupported2, MuxTSAndAACToTS, MuxTSandTStoMKV and MuxTSandTStoMP4 are exported but not named anywhere in IDMan.exe — inspect_native_exports ev_ec7f31d23a9dfc5d, search_strings ev_b4c8503b1c558d47.
4. The panel item logic (labels, HLS, DASH, HDS and site records) is in IDMNetMon.dll, not in IDMan.exe; a search for quality labels in IDMan.exe returned only "bitrate" — search_strings ev_a437b7b5a5ba23c8, ev_8a682af81bbdc825; item builders 0x1000e7d0 ev_0fa9a2a8138c4caa, 0x1003a4e0 ev_003d34cfb841a98c.
5. IDMNetMon.dll loads `IDMVMPrs.DLL` from its own folder on demand, calls `GetMPDParserInfo` once and keeps the value, and resolves `Parse1`; without `Parse1` the DLL is unloaded and DASH is unavailable — 0x1003b0e0, ev_fb5db764f71f19b0.

### Link intake and stream types
6. Media links reach IDMan with a private prefix that selects the stream type: `dhstoidm://` type 2 (HDS), `hlstoidm://` 8 (HLS), `hls2toidm://` intake value 0x100 that becomes type 8 plus pair type 8, `vimjson://` 0x800, `ytatoidm://` 4, `yta2toidm://` 4 with flag 0x10000, `yta3toidm://` 4 with flags 0x10000 and 0x20000, `yta5toidm://` 0x10, `mpdtoidm://` 0x40 (video plus audio), `mpdatoidm://` 0x80 (single track); the type is stored at +0x354 and the pair type at +0x34c — procedure_pseudo_code 0x427f10, ev_a5456d6636ec3fe9; writers ev_982931bd93b81339, ev_ff179fcba561e961.
7. A paired link creates two linked download objects: the video object points to the audio object (+0x340), the audio object points back (+0x350) and is marked as audio (+0x35a = 1) — 0x427f10, ev_a5456d6636ec3fe9.
8. Without a title the names are `video.%s` and `audio.%s`, and a generated-name flag is set — 0x427f10 ev_a5456d6636ec3fe9; literals 0x682830, 0x68283c ev_4f1d0d572f207b76.
9. For `videoplayback` links the intake removes the range, begin, len and ump query parameters so that the whole resource is requested, does not use the supplied size and ignores a text/plain MIME hint — 0x427f10, ev_a5456d6636ec3fe9.
10. For `mycdn.me` links with `&bytes=a-b` the intake sets type 0x20 (byte-range single file) and caps the first range at 0x200000 (2,097,152) bytes — 0x427f10, ev_a5456d6636ec3fe9.
11. Types 0x200 and 0x400 are segment-count streams: count and per-segment durations come from the Segment-Count and Segment-Durations-Ms fields (including the `(r=` repeat form) and fragments are requested with an `sq=` number — 0x597670 ev_89708a9042b4f284, 0x5704a0 ev_2a281d914f73383a.
12. Type 1 is a JSON fragment list with "fragments" or a "template" containing `$fragment$` — 0x55b4e0 ev_18a7b891eb6b53eb, 0x558d30 ev_7135b71f7b8346d7, 0x58ab90 ev_83b82ce1d6ad5de6.
13. Type 0x800 (Vimeo JSON with `init_segment`, `segments`, `bitrate`): the manifest is fetched by an internal sub-download to a temporary file, memory-mapped and parsed; log texts are "downloading jsmf", "parsing jsmf", "No selected audio streamID param", "Audio streamID not found", "Parse jsmf res=%ld"; the first fragment is then rewritten through `%s.tmpv0`, and "InitSegment parsing error" is logged on failure — 0x599cd0 ev_700d83db6b0df0f2; literals ev_ef28efcc28b712cb, ev_b720cf82f650cbe6, ev_e0b186fa6c082e71, ev_748dc2f339f1582c.
14. HDS (type 2): the panel side passes the manifest parts as `<bootstrapInfo>` and `<metadata>` text with the link, and IDMan parses those blocks at session start — 0x1000db50 ev_1a798b4c6de6323b, 0x599cd0 ev_700d83db6b0df0f2.
15. The response handler recognises application/x-mpegURL, application/vnd.apple.mpegurl and video/MP2T — 0x5908f0, ev_d047c5d661970329.

### HLS in the panel module (IDMNetMon.dll)
16. The master parser reads EXT-X-MEDIA with TYPE values AUDIO, VIDEO, SUBTITLES and CLOSED-CAPTIONS, yes/no attributes, AUTOSELECT and CHARACTERISTICS, and several further text attributes copied into a record, and reads EXT-X-STREAM-INF — 0x1002b2a0 ev_80f420a69c2a9160, 0x1002be70 ev_2ff99cc48193b7d2.
17. The media parser reads VERSION, TARGETDURATION, MEDIA-SEQUENCE, BYTERANGE, PROGRAM-DATE-TIME and DISCONTINUITY lines; any EXT-X-KEY line only sets one flag (the method is not parsed); the end-of-list literal is `EXT-X-ENDLIST` without `#`, compared as a whole line — 0x1002c330, ev_bbdff1207f4306bc.
18. The item type is the common file extension of the segment addresses (cleared when segments differ); accepted types are TS, MP4, M4V, M4A, AAC, MP3, AC3, EAC3, VTT and IMSC; anything else becomes TS; AAC/MP3/AC3/EAC3 give audio kind 2 and VTT/IMSC give kind 4 — 0x1000e7d0 ev_0fa9a2a8138c4caa, ev_fbc40c6e72732dd9, ev_b4f77db737f2b34d.
19. HLS labels are built from the rendition name in upper case, height as `%up`, bandwidth as `%u kbps`, and an optional `(%s)` marker — 0x1000e7d0, ev_0fa9a2a8138c4caa.
20. Runs of segment addresses with a common start are shortened to one address ending in `*` and registered with value 0x200 in the same table as the panel items — 0x1000e7d0, ev_0fa9a2a8138c4caa.
21. The same routine treats variants that differ only by a `redundant` query parameter on one named host as the same item — 0x1000e7d0, ev_0fa9a2a8138c4caa.

### HLS in IDMan.exe
22. The playlist text is split on line feed and every line goes to a master parser and a media parser — 0x5a0590, ev_0cf25b729a6d9aa3.
23. From EXT-X-STREAM-INF the parser keeps PROGRAM-ID, BANDWIDTH, CODECS, RESOLUTION and the AUDIO, VIDEO and SUBTITLES group names and takes the next non-comment line as the variant address — 0x59fa00 ev_99c10cf3c0559ab6, 0x59fd70 ev_35a11fbb7f24db22.
24. EXT-X-MEDIA only marks the document as a master playlist in IDMan.exe; its attributes are not read there — 0x59fd70, ev_35a11fbb7f24db22.
25. In a media playlist the parser reads VERSION, TARGETDURATION (floating point), MEDIA-SEQUENCE (64-bit), EXTINF, BYTERANGE and EXT-X-MAP (URI, BYTERANGE); PLAYLIST-TYPE, PROGRAM-DATE-TIME, ANVATO-SEGMENT-INFO and DISCONTINUITY are recognised but nothing is kept per segment — 0x59ff40, ev_2b2a4133e9ff6381.
26. An EXT-X-MAP segment is added to the list as a zero-duration segment, and the list is flagged fragmented MP4 when the extension of the map file is not `.ts` — 0x59ff40, ev_2b2a4133e9ff6381.
27. A byte range is length with optional offset; a missing offset defaults to the end of the previous range — 0x59f080, ev_6add7e3989a0d545.
28. The end-of-list literal in IDMan.exe is also `EXT-X-ENDLIST` without `#`, unlike the other tags — read_bytes 0x6b724c ev_dc31d8ea6f2a360f, 0x59ff40 ev_2b2a4133e9ff6381.
29. The conversion to fragments reads only the first-segment pointer, total duration, segment count, encrypted flag and fragmented-MP4 flag of the parsed playlist; it does not read the media sequence, the end flag or the variant list, and it has one call chain (0x596cb0, 0x55b4e0, 0x570720) started by session start routines 0x597c90 and 0x597670 — 0x570720 ev_ecb4a787c032875f, callers ev_b26ca4ed2c0007d6, ev_ff16e556695fffae.
30. Segment addresses are combined with InternetCombineUrlA; a segment address without `?` and `/` that is not http(s) gets the query string of the playlist address; a combined address of 10,240 characters or more is skipped without an error — 0x570720, ev_ecb4a787c032875f.
31. The number of connections becomes the smaller of the configured maximum and the fragment count, never below one — 0x596cb0, ev_253fc1b7eb89b64a.

### Segment scheduling, failure and resume
32. All segmented formats end in one `CFragmentsList`, a linked list with cumulative start time that eleven functions append to (HLS, DASH, JSON, HDS, segment-count and byte-range producers) — 0x56faf0 ev_a2568f3eda5db195, 0x56fca0 ev_dd06bd7e5d058313, callers ev_322478ad37fc11b7.
33. With a fragment list each connection handles one fragment at a time; the check for more work asks only whether unfinished fragments remain, and the routine that looks for a chunk to split is skipped when a fragment list exists — 0x594f50 ev_8a5ecb1aae7c6538, 0x594da0 ev_7573d9cdf5503caa.
34. When a fragment ends the connection logs "conn. %d dowload complete", marks the fragment done, goes to state 7, takes the next fragment, writes the new chunk record and restarts with the log "Reusing connection."; with no work left it goes to state 0xe — 0x582b10 ev_ff6fb41e667fa9bc, 0x58de00 ev_6554195149d85790; mark done 0x56f9a0 ev_66f728a2d467c5c8, ev_1ebf7f9fb95b63ff.
35. A fragment that fails part-way is not resumed inside: its bytes are subtracted from the session total, its estimated size contribution is removed, its file is reset and it starts again from the beginning of the fragment; only when the byte-range-file marker is set is the position kept — 0x58de00, ev_6554195149d85790.
36. For HLS a connection closed by the server (-4) restarts the fragment; for the last fragment, when the stored result is -4 and the next attempt ends with -3 after data arrived, the received length is taken as the fragment end and it is marked complete — 0x58de00, ev_6554195149d85790.
37. The fragment list is stored per download in the registry: f_templ, f_tfc, f_uf, f_td, f_uu and f_bumir, and per fragment `f%d` (24 bytes), `fn%d` (address), `fl%d` (16 bytes) and `fse%d` (16 bytes) — 0x56fa10 ev_dcb4ab2cb4d8e910, 0x56f710 ev_d14f1362e6fa3145, 0x56fd90 ev_84a4bab3b78c6556.
38. Every fragment has its own temporary file named first-file name plus the fragment number; on resume each file is opened and measured, and a fragment whose file cannot be read is set back to not done with the log "Err 2644" — 0x561db0, ev_30a77e05ee42f51c.
39. Assembly renames the first temporary file to the final name and appends the others in order — 0x55fec0, ev_9b9225ae7fbbcb09.
40. A byte-range single file (type 0x20) is converted to a fragment list after its first range arrives; failure is logged as "Error MakeSdxFrList %ld" — 0x5972d0 ev_8ed944acb2259e3f, 0x596cb0 ev_253fc1b7eb89b64a.

### Live streams
41. A download is marked live (+0x368) when a session ends with result 0x757d while no duration and no size are known; the session is then restarted in another mode; a later known duration clears the marker — 0x5c9bf0 ev_4c1d058dca1591b2 (only write of 1 to that field: ev_4ad7d56bd0596bb7).
42. Stopping or closing a running live download shows a Yes/No box titled "Live stream saving" that says the position cannot be resumed and asks to save the broadcast as a complete file; Yes sets +0xb04 and stops — 0x4774e0 ev_7d5e6d9ff4a66c46, 0x477bb0 ev_1837e3642b06bbed, 0x4a3cb0 ev_8652be75b6ca1d4d; texts 0x69686c, 0x696880 ev_a0e9fa85d351a357.
43. One routine reads a JSON block of at most 512,000 bytes (0x7d000) from the downloaded file and takes "duration", or treats "isLive" true as duration 0 — 0x595c70 ev_8e226a86008e6af1, ev_876d9416fa1a46f5.
44. The YouTube item builder returns no item when the player data contains "live" true — 0x10045450, ev_cfaa0ccf377e377e.

### DASH parser (IDMVMPrs.dll)
45. `Parse1(address, manifest text, selected id, mode, out object)` skips everything before the first `<`, parses the manifest and returns 1 with an object that has an eight-entry method table at 0x1003d958; on failure it returns 0 — ev_d259a1bac04f262b, ev_e39062b7ddb467e0.
46. Parsed vocabulary: MPD (type static/dynamic, availabilityStartTime, mediaPresentationDuration, minimumUpdatePeriod, timeShiftBufferDepth, Period, ProgramInformation, BaseURL, Location, Metrics); Period (start, duration, SegmentBase, SegmentList, SegmentTemplate, Subset, BaseURL, AdaptationSet); AdaptationSet (contentType, width/height/bandwidth limits, Accessibility, Role, Rating, Viewpoint, ContentComponent); Representation (bandwidth, qualityRanking, dependencyId, SubRepresentation); common attributes (width, height, frameRate, audioSamplingRate, mimeType, codecs, FramePacking, AudioChannelConfiguration, ContentProtection) — 0x100081c0 ev_dbca5585c7cbf3db, 0x10007ba0 ev_2168a333b7256d63, 0x10007620 ev_2bf7d627958f3075, 0x10007320 ev_c569f6ac5447ab7c, 0x10007120 ev_6d2717733c82befa, 0x10004d50 ev_559c2d0172c08e92.
47. Track list: for every period, adaptation set and representation the class comes from the start of the MIME type; only "audio" and "video" produce an item ("application" and all others produce none); the 0x30-byte item holds id, height (0 for audio), bandwidth, duration in seconds, next pointer, one byte for ContentProtection present, MIME type and codecs; it has no language, frame rate, channel or role field — 0x10002340, ev_23dfa1f1a2b4327a.
48. Mode 0 only lists tracks; any other mode also builds the segment lists — 0x10002340, ev_23dfa1f1a2b4327a.
49. Segment lists are built for the first period only (period index set to 0) — 0x10002340, ev_23dfa1f1a2b4327a.
50. In each adaptation set the representation whose id equals the selected id is taken; if a set has no match and no audio track is chosen yet, a representation is taken automatically (the last one listed) and kept when it is audio — 0x10002340 ev_23dfa1f1a2b4327a, 0x1000a8a0 ev_561762fe6437e49c.
51. Per track the initialisation segment comes first (SegmentBase initialisation with optional range, or the template's initialisation form), then at most 20,000 media segments — 0x1000ae40 ev_001b80ca7ce05348, 0x10002340 ev_23dfa1f1a2b4327a.
52. SegmentTemplate and SegmentList are supported with and without SegmentTimeline; timeline entries use t, d and r; an entry with a repeat value below zero produces no segment; without template and list one segment covers the whole period — 0x10009c30 ev_883291a84d896af3, 0x100069f0 ev_9159721f76b7bf2e.
53. Template identifiers handled: RepresentationID, Number, Bandwidth, Time — 0x10009310 ev_e24e54a022dd4ea6, 0x1000ab90 ev_6d5009509fc29506.
54. A segment item (0x28 bytes) holds address, range start, range end, duration and next; consecutive segments with the same address are merged into one item by extending the range and adding the duration — 0x100020c0, ev_79a52cade5ef7ac7.
55. `GetMPDParserInfo` returns a stored 64-bit constant (low part 0x180065); the panel reads the codecs field only when the kept value is at least 0x60 — ev_2bc1fa3e34880366, ev_e24e4f3df0dec2cf, 0x1003a4e0 ev_003d34cfb841a98c, 0x1003b0e0 ev_fb5db764f71f19b0.

### DASH in IDMan.exe and in the panel
56. IDMan takes the last `selected_id=` (or `%26selected_id=`) from the link, loads idmvmprs.dll and calls Parse1 in segment mode; it uses the third (video) and fourth (audio) method of the object: the object that owns an audio partner takes the video list, its partner the audio list, type 0x80 a single list — 0x55aa10 ev_5e9c58b8c344837f, 0x599cd0 ev_700d83db6b0df0f2, strings ev_5d878c7e33ee6af7.
57. Durations from the parser are divided by 1e9 (nanoseconds); contiguous ranges set f_bumir; the list is stored only when it has more than one fragment; no audio clears an output flag — 0x55aa10, ev_5e9c58b8c344837f.
58. Panel DASH items: container from the MIME sub-type (default MP4, or M4A for audio; one value TS/TSA; one value MKV/OGG; any other sub-type is used as the type name); an item is created only when that type passes a test against the panel type list (+0x11b0); the link is the manifest address plus `&selected_id=` (or `/&selected_id=`) and the representation id; audio-only items use the prefix mpdatoidm; the item carries the manifest text, duration, height and bandwidth — 0x1003a4e0, ev_003d34cfb841a98c.
59. Panel DASH labels: height as `%up`, "AV1" when codecs starts with av01 (no other codec is named), bandwidth as `%u kbps`; a trailing " generated by GPAC" is cut from the title — 0x1003a4e0, ev_003d34cfb841a98c.

### Panel data for other sources
60. The panel text set contains "video %ux%u, duration %u:%02u", "quality", "unknown format (%d)", "audio only", "video only" and "subtitles", kept in one table, with language files `Languages\IDM_*.LNG` selected by LanguageID — search_strings ev_a437b7b5a5ba23c8; table users ev_6926ec01cda50468, ev_81cdf479473c4c1e, ev_97239505728b1ec7, ev_b357038df102ae79, ev_cbff4524a87eec53, ev_143306378202b47c.
61. YouTube items take their label from a built-in format table; ` %u fps` is added only when the frame rate is below 24 or above 30; format parameters read include url, fps, drc, itag and clen; captionTracks entries are read for baseUrl and languageCode — 0x10045450 ev_cfaa0ccf377e377e, 0x10043f40 ev_c2bad074c7d846e2, 0x10042bb0 ev_71ca86dd4f044872.
62. Panel items carry a state value; an item is published only when the low 16 bits of the state (and a call parameter) are zero; 0x20 is set when the type is not in the panel type list — 0x10045450 ev_cfaa0ccf377e377e, 0x1003a4e0 ev_003d34cfb841a98c.
63. Minimum sizes for the panel are edited per extension in KB; mp3, wav, m4a, aac, ra, rm and wma use the audio text, every other extension the video text — 0x404f20 ev_90491c303dcaacf9; texts 0x694fa0, 0x695010 ev_4f1d0d572f207b76, ev_ac528506f0b39410, ev_1b4a86e5571c8127.
64. Panel related names in IDMan.exe: `DwnlPanel`, `DwnlSelPanel`, `PanelExceptionServers`, `PanelView`, `PanelMode`; dialogs CAddMinSizeForDownlPanelDlg, CExceptionsDownlPanelDlg, CEditBrowsersDwnlPanelDlg — search_strings ev_1edcb368b3cd0a6e, RTTI ev_954e744bfcacf48d.

### Protected content
65. IDMan.exe: when a media playlist has an EXT-X-KEY line it is marked as encrypted, the fragment list is not used and the download stops with error 0x7582; the key method is not examined — 0x59ff40 ev_2b2a4133e9ff6381, 0x570720 ev_ecb4a787c032875f, 0x596cb0 ev_253fc1b7eb89b64a (only place that sets 0x7582: ev_17bc7b49affe1dda).
66. The download list shows the first line of the protected-stream text for that error and a message box shows the whole text, which says IDM cannot download the stream for legal reasons and names "IDM Options -> General tab" as the place to turn the panel off for protected content; `rtmpe://` links are refused with the same message — 0x5c2ae0 ev_c50bdc45f1ad99a2, 0x427630 ev_b835b24658d065b2, callers ev_55148d38d06ae41e, text 0x697430 ev_5d878c7e33ee6af7.
67. DASH: the parser records for each representation whether ContentProtection is present at set or representation level; the panel creates such an item with state 0x10 by default, which is a state that is not published (item 62); the segment mode of the parser and the IDMan DASH entry do not read that byte — 0x10002340 ev_23dfa1f1a2b4327a, 0x1003a4e0 ev_003d34cfb841a98c, 0x55aa10 ev_5e9c58b8c344837f, xrefs ev_469b0124cd90704c.
68. The MP4 code in IDMan.exe has no comparison for the boxes encv, pssh and schm, and idmvconv.dll none for encv and pssh — search_bytes ev_8b11b18af1ff0dd5, ev_8d4b42e5fb7132fa, ev_27431056d3335d5d, ev_3b5946579cb9c94e, ev_af625df9ca000f23.

### Paired downloads
69. Pairs are two separate sessions: when the video session starts, an audio part that is new, stopped or failed and not already running is started ("Starting audio thread") in parallel; a finished audio part whose file is missing is started again — 0x597c90, ev_09cf60844aee80ba.
70. At finalise an unfinished audio part is started with message 0x1496 and the mix waits for it — 0x5c0400, ev_49ea6ac0ba149aae.

### Finalise, mix and output
71. One routine (0x5c0400) finalises media. A single fragmented-MP4 result (types 0x20, 0x80, 0x800 without audio, pair type 0x80, or HLS fragmented MP4) is rewritten as plain MP4 to `<file>.tmp`, which then replaces the original; the known duration is passed along — 0x5c0400 ev_49ea6ac0ba149aae, 0x5a70b0 ev_0efcfbfd5034bca3.
72. A pair is mixed in-house as MP4 plus MP4 first; when that fails and an input is not MP4 the download is flagged 0x10000 and the mix is repeated as Matroska — 0x5c0400, ev_49ea6ac0ba149aae.
73. On the Matroska route two WebM inputs use MuxMKVAndMKVToMKV; otherwise the MP4 side is first rewritten to plain MP4 (`.tmpa` or `.tmpv`) and MuxMP4AndMKVToMKV is used; a single DASH track (type 0x80) that is WebM or OGG is passed through NormalizeWebmAudioStream — 0x5c0400 ev_49ea6ac0ba149aae, 0x5a7330 ev_7c59caa601683b53, 0x5a7480 ev_80691d6bd6a92417.
74. The container of an input is decided from its first 8 bytes and FindMimeFromData on 256 bytes, with an own fallback on at most 10,000 bytes — 0x5baf50 ev_d013ed2f2832c015, 0x5d2a40 ev_6032627563186523.
75. HLS pair: two fragmented-MP4 inputs give MP4 and `.ts` becomes `.mp4`; two TS inputs are scanned and mixed to one TS; result -9 with an `.aac` input converts the audio with ConvertAACtoTS2 and mixes again; otherwise the audio is kept as `<name>_audio<ext>` with the "different format" message — 0x5c0400 ev_49ea6ac0ba149aae, 0x5cf8c0 ev_63a44621dc318071; text 0x693890 ev_a0e9fa85d351a357.
76. A single HLS download in TS stays `.ts` and only gets the TS scan pass — 0x5c0400 ev_49ea6ac0ba149aae, 0x5cf9a0 ev_3eeaf3812d65a6fe.
77. The TS scan reads 188-byte packets, needs a sync position within the first 1,024 bytes (otherwise -9), counts packets per program-table id and, when a second id exists, selects one id, renames the file to `<name>.tmp`, copies only that id's packets back and deletes the temporary file — 0x5cf020 ev_2ecd32b036915a21, 0x5cf760 ev_32ce39e85ff18e72, 0x5cf9a0 ev_3eeaf3812d65a6fe.
78. The TS mixer reads both inputs and writes packets in the order of their 64-bit time stamps, switching input when one passes the other; results are -101 output, -102 and -103 inputs cannot be opened, -2 and -3 input size, -5 output buffer, -7 and -8 read failure, -9 no sync or no program data in an input, -35 final write — 0x5cf380 ev_9d40a5982ce8f237, 0x5cf8c0 ev_63a44621dc318071.
79. Free space is checked before mixing; when the output cannot be created (-101) the mix is repeated in the temporary folder as `%s.result.tmp`; text "No space on drive with tmp folder" — 0x5c0400 ev_49ea6ac0ba149aae; names ev_b024593aa1babb09.
80. The in-house mixer copies all media data of the first input, then all of the second (no interleaving), writes `ftyp` (isom, iso2, avc1, mp41), `free`, `mdat` first and `moov` last; buffers are 6 MB (0x600000) for copying and 20,000,000 bytes for tables; errors -1 to -8 — 0x5a7730 ev_c25c4728d5912aae, 0x5aace0 ev_396bf83ffed059c0, 0x5a6c30 ev_a36e2c3ef0ebe5d0.
81. The MP4 reader handles top-level moof, sidx, mdat and moov (others skipped, 64-bit sizes) and trak, mvex and mvhd; sample entries are copied unchanged and no codec names (hvc1, hev1, vp09, av01, Opus, ac-3) occur — 0x5aa260 ev_79b23547cd05c4cc, 0x5aa0e0 ev_3eab17ba3766815c, ev_1e6b2f428229f1f3, ev_707847860fd41434, ev_f4a6bb9b13ca6ee4, ev_5b94dc0acb883ef3, ev_45bab66be1a076ff, ev_a834fa68fb550740.
82. No subtitle (wvtt, stpp, tx3g), event (emsg), user-data, chapter (chpl) or tag (ilst) box names occur in IDMan.exe — ev_f6baf768631ef0fa, ev_bde5f8f590967ea8, ev_144d4cc41ccd619b, ev_2855ee9622be3e2d, ev_e34570ae8e7a3224, ev_22bfcf10c06292b7, ev_8ff12a7ff3833f1e.
83. Progress is 0-1000 in a synchronous window message 0x2b4b; the progress window shows the mixing text, state 5, and disables two buttons on message 0x14ef — 0x5aa260 ev_79b23547cd05c4cc, 0x4a7040 ev_4e4c99f162ea0cfc, text ev_4f1d0d572f207b76.
84. When HLS is found to be fragmented MP4, message 0x14d5 makes the file dialog change `.ts` to `.mp4`, for a single stream or when both halves are fragmented MP4 — 0x4428b0 ev_e920b439c764f909, 0x596cb0 ev_253fc1b7eb89b64a.
85. For a Matroska pair (pair type 4 with flag 0x10000) whose name ends in `.mkv`, reply types WEBM, M4A, MP4 and M4V are accepted without changing the extension — 0x5c6fd0, ev_fd753675057d8f1e.
86. The completion dialog offers tips: no `.flv` association and no `bShTipFLVPlayer` value, no `.webm` association and no `bShTipWEBMPlayer` value, and no `bVP9Ch` value for a marked download — 0x445190, ev_82a98996a210b962.
87. A check for VP9 playback asks the DirectShow filter mapper for a decoder of video subtype VP90 and, if none is found, reads the program associated with a file type and that program's file date — 0x45b8b0, ev_6836fc28e6099928.
88. A search of IDMan.exe for setting names containing convert, MKV, MP4, TS, merge, mix, remux, quality or subtitle returned no setting for output format; only the tips of item 86, the panel names of item 64 and mux function names exist — search_strings, ev_1edcb368b3cd0a6e.

### idmvconv.dll operations (all outputs are container changes)
89. MuxMP4AndMKVToMKV(_withProgress): one MP4 plus one Matroska/WebM, output Matroska; it detects which input carries the audio — 0x1001b320, 0x1001b3e0 ev_5ccd639390364fa1, 0x1001a190 ev_7ac144ee2ace0fd4.
90. MuxMKVAndMKVToMKV(_withProgress): two Matroska/WebM inputs, output Matroska — 0x1001b380, 0x1001b6c0 ev_edb48cecbb837bea, 0x1001afe0 ev_6b3be5139876f7d1.
91. NormalizeWebmAudioStream_withProgress: rewrites one Matroska/WebM audio file — 0x1001b550 ev_0d00fd64e3283707, 0x1001ad30 ev_0b1bd0e867e988a3.
92. The `_withProgress` forms take a window handle, an id, a pointer for the last error, two inputs (one for normalise) and an output; result -1 on failure, -101 when the output cannot be created — ev_5ccd639390364fa1, ev_edb48cecbb837bea, ev_0d00fd64e3283707, ev_cd3c9d2743dde13b, 0x1001f670 ev_9ad77b0ecd0b7984.
93. ConvertAACtoTS2 wraps an AAC file into TS and reads the ID3 private frame `com.apple.streaming.transportStreamTimestamp` for the start time — ev_9f868e4abf285d80, 0x10002ea0 ev_3373417f62d18c2b, 0x1001de60 ev_b297e0df43ea3600.
94. ConvertFlvToMp4: FLV with video avc1 or vp60 and audio none, MP3 or AAC; otherwise returns false. IsFormatSupported (file) and IsFormatSupported2 (memory) test FLV codecs against .mp3, mp4a, avc1, vp60, mp4v and return 0 supported, 1 unsupported, 2 undetermined — ev_4554a9377d845a63, ev_89b7298edfd1e46c, ev_30d78b3900f20af7, ev_2724ffa8b45dde83, ev_f03e8d6ed08b2389, ev_4bd369adf1c41d35, ev_b33c0539f59ec73b, ev_a0b67417c634ac41.
95. FLV codec labels: audio id 10 mp4a, every other audio id .mp3; video id 7 avc1, 4 and 5 vp60, 2 flv1, others unknown — 0x10007130 ev_46f5972ba45cc547, 0x10007190 ev_7bb8b7d722bf0dc3.
96. ConvertTsToMp4, MuxTSandTStoMP4, MuxTSandTStoMKV and MuxTSAndAACToTS read TS through one loader; the two MP4 forms share one writer — ev_41bd1260678ce3b2, ev_3fdf65cc8462a8ff, ev_a0fe3a5c64e7876a, ev_d494d2b29c1aa0c4, ev_2ab15894927711f9, ev_332da4344f5e4280.
97. TS stream types known: 1 mp1v, 2 mp2v, 3 MP3, 4 and 0x0F mp2a, 0x10 mp4v, 0x11 and 0x1C mp4a, 0x1B avc1; 0x24 and 0x81 are not mapped; the first matching audio and the first matching video stream are taken — 0x1006f320 ev_613c2a0d9d9b889c, ev_00021eeb89109559, ev_a383f000d78fe83b.
98. Matroska codec ids written: mp4a A_AAC, .mp3 A_MPEG/L3, avc1 V_MPEG4/ISO/AVC, vp60 V_VP60, av01 V_AV1; other ids pass through unchanged — 0x10036400 ev_90275279ba70e5da, ev_a1df655368cd2c71, ev_925af72d9c20bfd1.
99. Matroska output holds EBML, Segment, SeekHead, Info, Tracks, Tags, Cluster and Cues; Chapters and Attachments ids are absent; the writing application is "IDMmkvlib0.1" — ev_8f9b70d0f6ff6f13, ev_657ffd686e655cd7, ev_490e0253f3d11fce, ev_2b07abacf276fbc1, ev_104c140b352eda33, ev_73686258c6f32cd8, ev_c90d9e94cacb3d9d, ev_cbc1ceab854cc29f, ev_aa15776e212a7d0c, ev_aa61ffa49b5f7af8, ev_34abb1cfb1c11216, ev_bdce283b0ee81618.
100. Each opened input gets a 52,428,800-byte (0x3200000) buffer — 0x1000f840, ev_f78675c39bfe8976.
101. idmvconv.dll has no names for tfhd, trun or sidx (no fragmented MP4 reader) and none for hvc1, hev1, vp09, Opus, ec-3 and ac-3; av01 is present — ev_0ff9f2d543b09293, ev_c6b77e5d2c4ce6cd, ev_039a73c25fff321e, ev_cae96aebc3dea759, ev_5dad6cc665778f1f, ev_aec4aa8e8d91952d, ev_c2f7a4004865775e, ev_78b2003805969d26, ev_154b79d3b1e84cad, ev_80a4abe15d83836e.

## Inferred

1. Quality is chosen before IDMan starts: the HLS code consumes only a segment list and DASH receives a selected id, so the panel module makes the choice — because Observed 4, 29, 56, 58.
2. A live or sliding HLS playlist is not refreshed: the list is parsed once per session start and neither the media sequence nor the end flag is used afterwards, so only segments listed at that moment are downloaded — because Observed 28, 29.
3. With the missing `#` a standard `#EXT-X-ENDLIST` line does not set the end flag in either parser; in IDMan.exe this has no visible effect because the flag is not used — because Observed 17, 28, 29.
4. Every conversion is a remux: MP4 sample entries are copied unchanged, idmvconv maps codec ids only, and no encoder or decoder function was seen — because Observed 81, 89-98.
5. The seven idmvconv exports that IDMan.exe does not name are unused by it (leftovers or used by another caller) — because Observed 2, 3.
6. Output container: MP4 when both inputs are MP4, Matroska when at least one is WebM, TS for HLS in TS, MP4 for HLS in fragmented MP4; the user cannot set it, because the choice follows the inputs and no setting name exists — because Observed 71-76, 84, 88.
7. Fragmented MP4 must be rewritten by IDMan.exe before Matroska muxing, because idmvconv.dll cannot read it — because Observed 73, 101.
8. DASH multi-period presentations (for example with inserted advertisements) yield only the first period, and open-ended timelines (`r=-1`) yield no segments from that entry — because Observed 49, 52.
9. DASH audio is the last representation of the first audio set by position, with no language or role choice; if a manifest lists audio in ascending bandwidth this is the highest one — because Observed 47, 50.
10. The `*` entries tie later segment requests to the playlist item so that single segments do not become separate panel items — because Observed 20 and the shared item table.
11. The TS scan handles streams with more than one program table (for example spliced advertising) by keeping a single one — because Observed 77 and the class name CPMTNetworksPIDs in Observed 1.
12. -9 from the TS mixer means one input is not a usable TS, which explains why it leads to the AAC conversion and then to a separate audio file — because Observed 75, 78.
13. The video and audio parts of a pair each keep their own connections, so a pair uses up to twice the configured number at once — because Observed 31, 69.
14. The item state 0x10 (protected DASH track) is what the option in the General tab controls — because Observed 62, 66, 67; the option's name was not found.

## Unknown

1. How the panel picks the audio rendition for `hls2toidm` and shows languages or subtitle tracks of HLS — settled by the producer of that prefix and 0x1002ab60 / 0x1003e370 in IDMNetMon.dll.
2. Panel item identity and lifetime: the key used to find an existing item, and when an item expires — settled by 0x1003e370 and the timers of IDMNetMon.dll (not read).
3. Which registry value holds the protected-content panel option of the General tab — settled by the options-page code in IDMan.exe or IDMNetMon.dll state at 0x1185.
4. Which session type returns 0x757d and what restart mode 2 does (RTMP, MMS or HTTP) — settled by the session vtables called from 0x5c9bf0.
5. How many segments a SegmentTemplate without timeline yields for a dynamic manifest, and whether the manifest is ever reloaded by IDMan — settled by 0x10009ad0 in IDMVMPrs.dll and a runtime capture.
6. What IDMan does when a signed or expiring media address fails (whether a new address is requested from the panel) — settled by the users of the expired-address texts near 0x6992d8 and 0x6993c8 (not traced).
7. Byte-range single file details: the sidx reader 0x55b030 and `CSidxParser` were not read (pseudocode saved as ev_6541177b0ae8f672).
8. Runtime behaviour of the mixers on real files (duration, seeking, A/V sync) — settled by a permitted runtime test.
9. Whether other IDM binaries call the seven unnamed idmvconv exports — settled by a string search in the remaining DLLs.
10. What idmvs.dll does (its name occurs in IDMan.exe) — settled by opening it in a static session.
11. Which IDMan setting, if any, limits the total connections of a pair — settled by the connection-limit code (owner: engine investigator).
12. Segment retry count and delay per fragment beyond the disconnect growth described by the engine investigator — settled by 0x5813a0 and 0x58de00 in full.

## Data the spec needs

| item | value | evidence |
|---|---|---|
| Stream type | +0x354: 1 JSON, 2 HDS, 4 paired MP4, 8 HLS, 0x10 pair (yta5), 0x20 byte-range single, 0x40 DASH pair, 0x80 DASH single, 0x200/0x400 segment count, 0x800 Vimeo JSON | ev_a5456d6636ec3fe9 |
| Pair type | +0x34c (4 paired, 8 HLS pair, 0x40/0x80 DASH, 0x800 JSON) | ev_a5456d6636ec3fe9, ev_09cf60844aee80ba |
| Flag word | +0x17c: 0x100 from panel, 0x8000 HDS, 0x10000 Matroska route, 0x20000 both WebM, 0x2000/0x40 generated name | ev_a5456d6636ec3fe9, ev_49ea6ac0ba149aae |
| Error 0x7582 | protected (encrypted) playlist | ev_253fc1b7eb89b64a |
| Live markers | +0x368 live, +0xb04 stop confirmed, result 0x757d | ev_4c1d058dca1591b2, ev_8652be75b6ca1d4d |
| Window messages | 0x14ef mixing started, 0x14d5/0x14d6 HLS is fMP4, 0x1496 start audio, 0x14a0 Matroska route, 0x2b4b progress | ev_49ea6ac0ba149aae, ev_4e4c99f162ea0cfc |
| Mix results | -101 output, -102/-103 inputs, -9 audio format, -1 to -8 MP4 mixer, -2 -3 -5 -7 -8 -35 TS mixer | ev_914fb22d083b4f92, ev_c25c4728d5912aae, ev_9d40a5982ce8f237 |
| Temporary names | `%s.tmp`, `%s.tmpa`, `%s.tmpv`, `%s.tmpv0`, `%s.result.tmp`, `<file>` + fragment number | ev_b024593aa1babb09, ev_30a77e05ee42f51c |
| Fragment registry | f_templ, f_tfc, f_uf, f_td, f_uu, f_bumir, f%d, fn%d, fl%d, fse%d | ev_dcb4ab2cb4d8e910, ev_d14f1362e6fa3145 |
| Limits | HLS combined address < 10,240 characters; connections = min(max, fragments); DASH 20,000 segments per track; JSON block 512,000 bytes; first range 2,097,152 bytes (type 0x20) | ev_ecb4a787c032875f, ev_253fc1b7eb89b64a, ev_23dfa1f1a2b4327a, ev_8e226a86008e6af1, ev_a5456d6636ec3fe9 |
| Buffers | 6 MB copy, 20,000,000-byte tables, 52,428,800 bytes per idmvconv input, 20,017,152-byte static data in idmvconv.dll | ev_c25c4728d5912aae, ev_a36e2c3ef0ebe5d0, ev_f78675c39bfe8976, ev_6669196edcf84f04 |
| HLS panel types | TS MP4 M4V M4A AAC MP3 AC3 EAC3 VTT IMSC (default TS); kinds 2 audio, 4 subtitle | ev_0fa9a2a8138c4caa |
| HLS tags read | EXTM3U, VERSION, TARGETDURATION, MEDIA-SEQUENCE, PLAYLIST-TYPE, KEY, MAP, EXTINF, BYTERANGE, DISCONTINUITY, PROGRAM-DATE-TIME, STREAM-INF, MEDIA | ev_2b2a4133e9ff6381, ev_35a11fbb7f24db22, ev_bbdff1207f4306bc |
| DASH track item | id, height, bandwidth, duration, protection-present byte, MIME type, codecs (0x30 bytes) | ev_23dfa1f1a2b4327a |
| DASH segment item | address, range start/end, duration ns, next (0x28 bytes); merged if same address | ev_79a52cade5ef7ac7 |
| DASH parser info | 64-bit constant, low 0x180065; codecs used from 0x60 | ev_e24e4f3df0dec2cf |
| Containers | MP4/M4A, TS/TSA, MKV/OGG (panel); MP4, MKV, TS (output) | ev_003d34cfb841a98c, ev_49ea6ac0ba149aae |
| TS stream types | 1, 2, 3, 4, 0x0F, 0x10, 0x11, 0x1B, 0x1C | ev_613c2a0d9d9b889c |
| MKV codec ids | A_AAC, A_MPEG/L3, V_MPEG4/ISO/AVC, V_VP60, V_AV1; others unchanged | ev_90275279ba70e5da |
| FLV allow-list | .mp3, mp4a, avc1, vp60, mp4v | ev_a0b67417c634ac41 |
| Tip settings | bShTipFLVPlayer, bShTipWEBMPlayer, bVP9Ch, bSaveLogs | ev_82a98996a210b962, ev_49ea6ac0ba149aae |
| Panel names | DwnlPanel, DwnlSelPanel, PanelExceptionServers, PanelView, PanelMode | ev_1edcb368b3cd0a6e |
| Output format setting | none found | ev_1edcb368b3cd0a6e |
| Extensions with audio text | mp3 wav m4a aac ra rm wma | ev_90491c303dcaacf9 |

## Weaknesses and gaps

1. Live HLS is a snapshot: no playlist refresh, no use of the media sequence (Observed 28, 29).
2. DASH keeps only the first period, so ad-supported or chaptered presentations are cut (Observed 49).
3. DASH open-ended timeline entries give no segments, and one track stops at 20,000 segments (Observed 51, 52).
4. DASH audio is picked by position; no language, role, channel or subtitle data reaches the panel (Observed 47, 50).
5. HLS alternate audio groups are not read by IDMan.exe, so track choice depends on the panel module alone (Observed 24).
6. Discontinuities are recognised but not used, so timestamps of spliced streams can jump (Observed 25, 76).
7. A failed segment always restarts from its beginning, and large segments are never split between connections (Observed 33, 35).
8. The last HLS fragment can be accepted short after a server-side close, so a damaged end is not reported (Observed 36).
9. Very long signed segment addresses are dropped silently at 10,240 characters (Observed 30).
10. Fragment state is written to the registry, up to four values per fragment, which is slow and grows with stream length (Observed 37).
11. The MP4 mix is not interleaved and ends with `moov`, so players must seek and the file is not streamable (Observed 80).
12. No chapters, metadata or subtitle tracks in MP4 or Matroska output (Observed 82, 99).
13. Output format is fixed by the inputs; the user cannot choose MP4, MKV or TS, and there is no post-download container conversion for TS even though the DLL can do it (Observed 3, 76, 88).
14. A format mismatch in a TS pair ends with two separate files (Observed 75).
15. TS code misses HEVC and AC-3; the Matroska map misses HEVC, VP9, Opus and AC-3 names (Observed 97, 98, 101).
16. FLV audio that is not AAC is labelled MP3, so other codecs produce wrong files (Observed 95).
17. 52 MB per input, 20 MB tables and 20 MB static data in a 32-bit process; two-input mixes cost well over 100 MB (Observed 80, 100).
18. Progress uses a synchronous window message from the worker, so a busy window slows the mix (Observed 83).
19. Protection handling is coarse: any HLS key line and any DASH protection element is treated the same, and the user sees only one general message (Observed 65, 66, 67).
20. DASH labels name only AV1; HEVC, VP9, Dolby and HDR are not labelled, and frame rate is shown only outside 24-30 (Observed 59, 61).
21. HDS, RTMP, MMS, FLV and VP60 code is kept alongside modern formats (Observed 1, 6, 94).
22. Live YouTube items are never offered (Observed 44).
