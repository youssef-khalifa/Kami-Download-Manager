# Teardown: Internet Download Manager 6.42.35.2

| | |
|---|---|
| **Target** | Internet Download Manager 6.42.35.2 for Windows, installed at `C:\Program Files (x86)\Internet Download Manager`; main program `IDMan.exe`, SHA-256 `dd1b3abfde664d54e000355504d6d07cee0c45f088cfb8f8eedcae093f1e650d`, 32-bit x86 |
| **Question** | How do its download engine, browser capture, video and stream handling, and queues / scheduler / interface work, in enough detail to design an original, improved download manager? |
| **Date** | 2026-11-25 (the target was examined on 2026-11-24 and 2026-11-25) |
| **Authorization** | Asked this run: the user states Tonec, the vendor, gave permission, after being shown clause 1 of the shipped licence (which forbids reverse engineering and derivative works) |
| **Outcome** | Build something similar, and evolve it. A build flow takes this document as its spec, never decompiled source |
| **Target kind** | native (Windows PE, 32-bit) plus browser-extension packages |
| **Method** | REA 6.10.1 with Ghidra 12.2, **static analysis only**: nothing was run, modified or contacted |
| **Tools used** | open_binary, binary_overview, list_strings, search_strings, search_bytes, search_procedures, resolve_containing_procedure, procedure_pseudo_code, procedure_callers, procedure_callees, procedure_assembly, read_function_instructions, inspect_native_instruction, read_bytes, xrefs, find_xrefs_to_name, inspect_pe_imports, inspect_pe_resources, inspect_pe_certificates, inspect_native_exports, inspect_binary_hardening, inspect_byte_entropy, inspect_desktop_application, inspect_artifact, extract_artifact, analyze_javascript_application, inspect_analysis_view, trace_application_feature, trace_javascript_semantics |
| **Out of scope** | Registration, serials, licence and trial logic, update-server integrity, anti-tamper code; personal data; any way around DRM |

**How to read it.** Items are numbered by area: P product, E engine, B browser extension, N native capture, M media, Q queues, U interface, I inferred, K unknown, W openings. Observed items end with a citation `*[finding ids | REA tool evidence id]*`. The finding id is the numbered item in the detailed notes, which sit in [notes/](notes/) beside this file (`A` engine, `B1` extension, `B2` native capture, `C` media, `D` queues and interface); the evidence id is the REA record it came from. The notes are for traceability (they give function addresses); a build works from this document alone. The full evidence (which contains decompiled code and must not be used for building) stays outside this project in `D:\tools\rea\evidence`; an index of every cited record is in `D:\tools\rea\evidence\cited-index.tsv`.

**Limits of the evidence.** One Windows build; one extension package set; static reading only, so anything that depends on servers, timing or site pages is described as code, not as measured behaviour. REA could not complete a semantic pass on the extension's `background.js` (resource limit), so claims about that file rest on reading the hash-verified extracted file. The 64-bit monitor library's message handlers do not decompile, so message behaviour was read on its 32-bit build.

## Observed

### Product shape (P)

**P1.** The program is a 32-bit native x86 MFC application, `IDMan.exe` (18,801 functions and 6,979 strings found by the analysis). The install folder holds 189 files: 8 executables, 31 DLLs, 5 driver binaries (x86, x64 and ARM64), 7 browser-extension packages, 82 language files, 23 tip files, a type library and help files. *[binary_overview ev_1d853de50397; inspect_desktop_application ev_a475d001c76c]*

**P2.** Networking is the program's own Winsock stack; WinINet is used only for URL and cookie helpers. 14 DLLs are imported. *[inspect_pe_imports ev_8329a472fbad]*

**P3.** The interface is Win32 resources: 105 dialogs, 2 menus, 3 toolbars, 174 bitmaps, 37 string blocks and one HTML resource. *[inspect_pe_resources ev_0b37ba73395d]*

**P4.** Build hardening: address-space randomisation and no-execute are on, control-flow guard is off. A vendor code signature is present (presence only; validity was not tested). *[inspect_binary_hardening ev_672346ba44a4; inspect_pe_certificates ev_66e76583592c]*

**P5.** Names searched for and **not** found in IDMan.exe's string inventory (string search only; the helper DLLs were not included): Metalink, BitTorrent, magnet links; WebDAV, SFTP, SSH, rclone; JSON-RPC, web interface, remote control; QUIC, HTTP/2, HTTP/3, Alt-Svc; SHA-256/512, checksum, CRC32 (only one web address mentions sha256); FFmpeg, libav, yt-dlp; Widevine, PlayReady, FairPlay, ClearKey; Dropbox and OneDrive ("Google Drive" does occur). *[search_strings ev_40920f2aa736; search_strings ev_277c65ed275c; search_strings ev_f755b3fd27c7; search_strings ev_b182954f5a44; search_strings ev_a951a5428da1]*

**P6.** The same searches show no media-tool or DRM names and only one cloud-storage name. Accessibility support is limited to the MFC and ATL accessibility proxies and the OLEACC import; no UI Automation name occurs. *[search_strings ev_c31d6ff70894; search_strings ev_ea37a97b224d; search_strings ev_58845956ef7e; search_strings ev_6607ba17bb84]*

### Download engine (E)

#### Connections and splitting

**E1.** One download is one session object driven by one thread. That thread services every socket of the download in a single `select()` loop whose socket sets are capped at 128 entries. Each HTTP session pre-allocates 32 connection objects. *[A1 A2 | procedure_pseudo_code ev_37d880090f9c; procedure_pseudo_code ev_562ec7af3199; procedure_pseudo_code ev_09cf60844aee; procedure_pseudo_code ev_700d83db6b0d]*

**E2.** The connection limit comes from the user default `MaxConnectionsNumber` (8 when the value is missing; the dialog offers 1, 2, 4, 8, 16, 24, 32) or from a per-server exception list keyed by protocol plus host, where `*` wildcards are allowed. 32 is a hard cap in the code. *[A3 A4 A5 A6 D71 | procedure_pseudo_code ev_634abe6a9ee5; procedure_pseudo_code ev_cb939051debe; procedure_callers ev_e539014ac301; procedure_pseudo_code ev_df1cb71da307]*

**E3.** Connection budget = remaining bytes / 10,240, limited by the user maximum and by 32. When 10,240 bytes or fewer remain, the budget is the number of stored chunks, or 1. A per-session flag lowers the cap to 4 (protocol type 2) or 8 (others). Time-based streaming types estimate their size as duration x 10,000. *[A7 | procedure_pseudo_code ev_7240dc29f0b3]*

**E4.** Start and ramp-up: after the first accepted reply the engine opens min(2, budget) connections, or as many as needed to re-attach stored chunks. It then adds a batch whenever every active connection is already receiving data and more than 1 second has passed since the last batch; each batch doubles the count, clipped to the budget (the first step does not wait). An alternative step table (2 to 3, 4 to 6, 6 to 8) exists behind a flag. *[A8 A9 A10 A11 | procedure_pseudo_code ev_700d83db6b0d; procedure_pseudo_code ev_562ec7af3199; procedure_pseudo_code ev_09cf60844aee]*

**E5.** A speed limit changes the ramp: at most 2 connections at the start, 1 connection at 3,072 B/s or less, and no further batches once the best speed reached 85 % of the limit. *[A9 A10 | procedure_pseudo_code ev_700d83db6b0d; procedure_pseudo_code ev_562ec7af3199]*

**E6.** Split rule: the incomplete chunk with the most missing bytes is cut in half; the new connection takes the second half and the old chunk's end moves to one byte before it. Minimum chunk size is 11,680 bytes, or 116,800 bytes when the link is fast (mean receive gap under 1.1 and speed above 116,800 B/s). A split is refused when fewer than 23,363 bytes are missing. *[A12 A13 A14 A15 A16 | procedure_pseudo_code ev_8a5ecb1aae7c; procedure_pseudo_code ev_bad813006bc1; procedure_pseudo_code ev_0a5d6fad572e; procedure_pseudo_code ev_8a3ba6ec862f]*

**E7.** Early-file placement: the first ordinary split starts at the smaller of the midpoint and start + 10 x (bytes received + 11,680). One special case makes the first split the tail of the file (last 23,360 or 11,680 bytes) and another places a chunk at the ZIP central directory offset. *[A17 A18 A19 | procedure_pseudo_code ev_0a5d6fad572e; procedure_pseudo_code ev_87f892c70f1d]*

**E8.** A finished connection tries, in order: to absorb the next contiguous chunk and keep reading the same socket if that chunk's connection has received fewer than 65 bytes; to take a new split through a **new** TCP connection (the old socket is closed); or to start a racing copy of a stalled peer's remaining range, where the first of the two that delivers data wins. *[A22 A24 A25 A26 | procedure_pseudo_code ev_a95dcbf08cd9; procedure_pseudo_code ev_d2211b655310; procedure_pseudo_code ev_ff6fb41e667f]*

**E9.** A peer counts as stalled after 2 s without data when no split is possible, otherwise only beyond an adaptive threshold (mean + 3 standard deviations of measured gaps, with separate statistics for receive gaps and reply gaps). *[A23 | procedure_pseudo_code ev_7573d9cdf550; procedure_pseudo_code ev_86d9893ea0fc]*

**E10.** When the first reply has no size, the host is not a googleusercontent.com host, the reply is not chunked and more than one connection is allowed, a second connection probes with `Range: bytes=0-`; a total or a length with the same content type switches multi-connection mode on. *[A27 | procedure_pseudo_code ev_09cf60844aee; procedure_pseudo_code ev_d9ab29b4e00e]*

#### Resume

**E11.** Resume capability is a three-state value: unknown, yes (after a 206), no. It becomes "no" after a 200 reply to a ranged request, `Accept-Ranges: none`, a seam mismatch, repeated overlap mismatches, start-of-file matches, or more than 20 failed attempts while unknown. With "no", only one connection is used. *[A28 A29 A30 | procedure_pseudo_code ev_5624f58b7bea; procedure_pseudo_code ev_700d83db6b0d; procedure_pseudo_code ev_7632b0bec05b]*

**E12.** A fresh download's first GET carries no Range. Other requests use the open-ended form `Range: bytes=N-`; a bounded form (end + 64 bytes) is used only under a per-download flag. *[A31 | procedure_pseudo_code ev_13e6014bc91f; procedure_pseudo_code ev_7072fa011d6b]*

**E13.** The engine never sends `If-Range`; that literal appears only in a list of browser header names. *[A32 | procedure_pseudo_code ev_13e6014bc91f; read_bytes ev_cf01f954cdd5]*

**E14.** Resume check on the first connection: the total size must equal the stored one (two special 206 cases are accepted, otherwise one retry with another setting, then failure); the content type must match up to `;` with listed exceptions; a changed Last-Modified raises a Yes/No question only if data exists, the ignore option is off, the download is not a media fragment and the URL has no query string. In all other cases the partial data simply continues. *[A34 A35 A36 A38 | procedure_pseudo_code ev_d047c5d66197; procedure_pseudo_code ev_8b45bc7462b4; search_strings ev_7d60c936a8ff]*

**E15.** Resume check on additional connections: Content-Range start must be present; a total more than 1 byte above the known size is rejected; a total more than 1 byte below it is accepted only when the ETag equals the stored one or none is known; a difference of 1 byte is accepted. *[A39 | procedure_pseudo_code ev_d9ab29b4e00e]*

**E16.** Content-based integrity checks: the last 64 bytes of a stored chunk are requested again and must match (two mismatches per session are repaired by truncating, the third disables resume); at its end a chunk compares up to 64 bytes with the start of the next chunk's file; the beginning of each later chunk is compared with the first 2,048 bytes of the file to catch servers that ignore Range (re-probe 48 bytes further on). *[A41 A42 A43 | procedure_pseudo_code ev_d3f2dc3e36a4; procedure_pseudo_code ev_d43da18c6a45; procedure_pseudo_code ev_f27c99d80322]*

**E17.** Unattended downloads can be interrupted by Yes/No boxes: changed date, data corruption (box suppressed after 5 openings), "server does not support transfer restarts", 403 on an expired link, restart in mid-download. A "no prompt" flag skips them and picks a fixed answer. *[A36 A44 A45 A46 A53 | procedure_pseudo_code ev_8b45bc7462b4; procedure_pseudo_code ev_c88c1b19171e; procedure_pseudo_code ev_700d83db6b0d; procedure_pseudo_code ev_b86a399331b7]*

**E18.** If the stored chunk lengths already add up to the stored size, no request is sent and assembly starts. A full restart closes the file, erases every chunk, zeroes the counters and asks again from byte 0. *[A33 A37 | procedure_pseudo_code ev_700d83db6b0d; xrefs ev_6e8891f67689; procedure_pseudo_code ev_d047c5d66197]*

**E19.** Link-refresh ladder when a resumed download gets 403, 404 or a different file: (1) the originally captured URL with its own cookies, credentials and POST data; (2) fresh cookies, then step 1 again; (3) download the owner page and accept a link only if exactly one candidate matches; (4) try from byte 0. A candidate counts as "the same file" when its size is equal or exactly one byte smaller, with a few looser cases. *[A47 A48 A49 A50 A51 A52 | procedure_pseudo_code ev_ce5ce87763ae; procedure_pseudo_code ev_700d83db6b0d; procedure_pseudo_code ev_2e60d279cd0c; procedure_pseudo_code ev_5752cc501e48; procedure_pseudo_code ev_87238587ec47]*

#### Failures, timeouts, status codes

**E20.** Timeouts: connect, reply, TLS and idle 30 s each (idle 300 s when resume is impossible, 90 s in an audit step after more than 2 restarts); the very first reply may take 60 s; 300 s without any byte ends the loop. *[A68 | procedure_pseudo_code ev_09cf60844aee; procedure_pseudo_code ev_6554195149d8]*

**E21.** Reconnect delay grows by 2 s per disconnect up to 30 s and resets when data arrives; connect-type failures of the first connection are retried at once up to 5 times for resumed downloads and not at all for new ones. *[A54 A55 A69 | procedure_pseudo_code ev_700d83db6b0d; procedure_pseudo_code ev_e458f6036c7e]*

**E22.** Status handling: 200 and 206 succeed; 301, 302, 303, 307, 308 redirect; 304, 401/407, 402, 403, 404, 416 and 508 have their own outcomes; **every other status, including 429 and 503, becomes one generic error** and the program contains no `Retry-After` string. *[A83 A84 A85 | procedure_pseudo_code ev_ce1b71af254a]*

#### State on disk and in the registry

**E23.** All download state is in the registry under `HKCU\Software\DownloadManager\<id>`: URL parts, user, referer, cookies, user agent, POST data, sizes, dates, category, queue, status and about 15 flag-like values. *[A60 D11 D12 | procedure_pseudo_code ev_f9f1b1b20a57; procedure_pseudo_code ev_cd574b1e0b51]*

**E24.** The chunk list is a registry subkey with one 16-byte record per chunk: chunk id, next chunk id, start position. The end is derived from the next record. Progress is not stored; it is the length of the chunk's temporary file. A missing record `0` means there is nothing to resume. Extra records mark racing copies, key-frame data and bytes to skip. A split writes its two records (the new chunk and the old chunk's changed pointer) at once. *[A20 A56 A57 A58 A59 | procedure_pseudo_code ev_0a5d6fad572e; procedure_pseudo_code ev_d2211b655310; procedure_pseudo_code ev_00ffb34d74fb]*

**E25.** While running, downloaded bytes and speed are written about every 2.5 s. Temporary files live under the user's temporary path in a per-download folder; an optional log is deleted after success unless logging is kept on. *[A61 A63 | procedure_pseudo_code ev_49d8dcfd5235; procedure_pseudo_code ev_23d485005af9; xrefs ev_12cb9b8a0221; xrefs ev_ec975592fcbf]*

**E26.** Each chunk has its own temporary file; one receive call asks for at most 11,680 bytes and writes them synchronously. No preallocation was found in the I/O functions read; open files are flushed about every 40 s, only when the rate is under 512,000 B/s. *[A64 A65 A66 | procedure_pseudo_code ev_384b98b4dd02; procedure_pseudo_code ev_1a48a5bee85a; procedure_pseudo_code ev_09cf60844aee]*

**E27.** gzip, deflate and brotli bodies are decoded while writing; the brotli decoder aborts above 16 MiB of output. *[A67 | procedure_pseudo_code ev_7ea91c35998e; procedure_pseudo_code ev_83b82ce1d6ad]*

**E28.** Assembly renames the first chunk to the final name and **appends all others** in order (up to 6 MiB per read), deleting each chunk and moving the list pointer so an interrupted assembly can continue. A sharing violation is retried up to 50 times 200 ms apart. *[A74 A75 A76 A77 | procedure_pseudo_code ev_9b9225ae7fbb; procedure_pseudo_code ev_433dc457f6e5]*

**E29.** Disk space: free space must cover size + 10 % - already downloaded; files above 2 GiB and 4 GiB are tested against FAT and FAT32; on a write error the missing bytes + 10 % are compared with the free space. *[A72 A73 | procedure_pseudo_code ev_d7dd210e1fc8; read_function_instructions ev_5b75410008bf; procedure_pseudo_code ev_45a93e1e6910]*

#### Speed control

**E30.** Limiter: after each `select()` pass the thread sleeps long enough to bring the measured rate down to the limit, up to 12 s. The rate is per process with a per-download override (value and on/off mode stored with the download). *[A79 A80 | procedure_pseudo_code ev_09cf60844aee; procedure_pseudo_code ev_2a8cbc896b46; procedure_pseudo_code ev_6dbb5a632e92]*

**E31.** The speed shown is the measured speed plus 10 %, clipped to the limit. About every 2.5 s the byte count is reported to the main window; an answer of -1 makes the download thread sleep 100 ms and ask again. *[A81 | procedure_pseudo_code ev_23d485005af9]*

**E32.** Byte quota: "no more than M megabytes every H hours" with a warning option; the program uses 98 % of the MB value. *[A82 D37 D38 | procedure_pseudo_code ev_5611eea105d0; inspect_pe_resources ev_0b37ba73395d]*

#### Protocols and security

**E33.** HTTP/1.1 only: no ALPN, `h2` or HTTP/2 string exists. FTP supports REST, PASV and PORT; no EPSV, EPRT, AUTH TLS, PROT or MLSD string exists. Separate classes exist for MMS and RTMP. *[A88 A93 A96 A97 | procedure_pseudo_code ev_13e6014bc91f; procedure_pseudo_code ev_3397f8659efc; procedure_pseudo_code ev_e1ff5d3f463b; search_strings ev_ab9dfa96c25b]*

**E34.** FTP keeps the old size when the RETR reply size, or that size plus the restart offset, equals the stored one, and restarts without asking when the server date changed and the ignore option is off; FTP opens its other connections in one batch instead of a ramp. *[A94 A95 A96 | procedure_pseudo_code ev_a7fcaef7c198; procedure_pseudo_code ev_2b261f8623b1; procedure_pseudo_code ev_e1ff5d3f463b]*

**E35.** TLS: Windows SChannel first, with a fallback ladder after a failed handshake: the process default, SSL 3.0 to TLS 1.2, TLS 1.0 only, SSL 3.0 only, TLS 1.3 (if the OS offers it), then OpenSSL. *[A89 A90 | procedure_pseudo_code ev_4fc830c6cac0; procedure_pseudo_code ev_548f8662d4d2; procedure_pseudo_code ev_efe1ae7c6cf3]*

**E36.** SChannel credentials are created with the flags for manual certificate validation and no default client credentials. None of the usual certificate-verification function names occurs as a string, and the OpenSSL path calls only method, context, new, set_fd, the host-name control and connect. A client certificate can be picked from the system store by subject. *[A91 A92 | search_strings ev_912db0ceb567; procedure_pseudo_code ev_4fc830c6cac0]*

**E37.** Proxy: none, system, automatic script, manual (separate HTTP/HTTPS/FTP, SOCKS4/5 with proxy DNS, exception list), per-server proxies, plus "use the browser's proxy on errors". *[A98 A99 D72 D73 | procedure_pseudo_code ev_dff12cf1bf9f; procedure_pseudo_code ev_fa0f1a652160; inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_83252d57aaa1]*

**E38.** Authentication: Basic, Digest, Bearer, NTLM and Negotiate on servers, Basic and Digest on proxies; site logins are kept per site in the registry. *[A100 D74 | procedure_pseudo_code ev_13e6014bc91f; search_strings ev_cc5c4306e912; procedure_pseudo_code ev_770349efcc52; procedure_pseudo_code ev_2e7c1f19c3bd]*

**E39.** Request headers: Host, User-Agent (per download), Accept, Accept-Encoding (`identity` by default), Accept-Language, Origin, Referer, Cookie, Cache-Control and Pragma no-cache, optional custom headers, body in a second send. `Connection: Keep-Alive` appears only during authentication. *[A101 | procedure_pseudo_code ev_13e6014bc91f; read_bytes ev_c7f453fa83a0]*

**E40.** Name resolution is IPv4 first with IPv6 fallback; sockets are non-blocking. *[A70 | procedure_pseudo_code ev_79e0e6cc5710]*

#### Naming and after the download

**E41.** File name sources in order: Content-Disposition (200 and 206 only; RFC 5987, RFC 2047 and legacy encodings; cut at 256 characters), a query value whose key ends in `name` or `file` and has a known extension, the path tail, then `default.html`. Duplicate names get a numbered name, overwrite, or a "complete/resume" dialog, as configured. *[A103 A104 D70 | procedure_pseudo_code ev_83b82ce1d6ad; read_bytes ev_3b264e77960d; procedure_pseudo_code ev_dba2dc9a86fb]*

**E42.** A virus-scanner command (program + parameters with a file marker) can be run after completion; it is started minimised, waited for without a limit, and its exit code is not read. *[A102 | procedure_pseudo_code ev_99944d3805ed; xrefs ev_78e05e3b19d3]*

**E43.** No mark-of-the-web (zone identifier) string and no checksum-verification string exists in the main program. *[A105 | search_strings ev_3f5cb0612a27; search_strings ev_8514262a4839]*

**E44.** A running download keeps the PC awake, has a re-entrancy guard, and moves through named connection states: waiting to reconnect, connecting, connected, waiting for reply, receiving, complete, idle, TLS handshake, CONNECT reply, SOCKS stages. *[A71 A78 | procedure_pseudo_code ev_6554195149d8; procedure_pseudo_code ev_72c04ee1d20d; procedure_pseudo_code ev_f4b342d1e740; procedure_pseudo_code ev_1f0d4324a645]*

**E45.** Dial-up users get redial settings (attempts, interval); no setting name containing "retry" or "tries" exists for ordinary downloads. *[A86 D75 | procedure_pseudo_code ev_94ae954f052b; search_strings ev_83f85d163f04; procedure_pseudo_code ev_54c44be6f85c]*

### Browser extension (B)

#### Shape and connection

**B1.** Three packages ship: Chrome 6.42.32, Edge 6.42.18.3, Firefox 6.42.22, all Manifest V2. Each has one background script, one content script in **all frames at document start** (http, https, ftp, file), and one web-accessible page. Chromium permissions include all URLs, tabs, cookies, webRequest with blocking, downloads, management, storage, proxy and nativeMessaging. *[B1-1 B1-100 | extract_artifact ev_99c14e06a273; extract_artifact ev_9628b497aebd; extract_artifact ev_c29dd3ae1480]*

**B2.** One source serves every browser and branches at run time on the user agent and brand probes. The builds differ in protocol number (Chrome 105, Firefox 102, Edge 101) and minimum app version, and the Edge build is older code (no prerender handling, weaker name decoding, fewer site keys). It works on Windows only. *[B1-3 B1-4 B1-98 B1-101 | extract_artifact ev_99c14e06a273; extract_artifact ev_9628b497aebd]*

**B3.** Transport order is fixed: WebSocket to `127.0.0.1:1001`, WebSocket to `0.1.0.1:1001`, then the native-messaging host `com.tonec.idm`. A WebSocket attempt is dropped after 1.5 s; a native port is assumed open on the next tick with no confirmation. *[B1-6 B1-7 | extract_artifact ev_99c14e06a273]*

**B4.** The hello message carries protocol numbers, a capability value, a client id and (Chrome) the extension version, with no secret and no challenge. The answer returns the app's protocol number, screen DPI, zoom, version and client id. Features are switched by thresholds on the app's protocol number. *[B1-8 B1-9 B1-10 | extract_artifact ev_99c14e06a273]*

**B5.** Messages are a compact text protocol: a header with sequence number, type, revision and flags, then numbered integers, then numbered fields, ended by a semicolon. Over native messaging each is one JSON string (bytes as base64); over WebSocket it is one binary frame. A parse error drops the connection. A flag bit asks for a reply, matched by sequence number. The extension sends 16 message types and handles 14. *[B1-11 B1-12 B1-13 B1-21 | extract_artifact ev_99c14e06a273]*

**B6.** A loopback HTTP side channel (probed after the hello) gives Chromium a **synchronous** answer: the capture message is sent with a blocking request and the verdict is read from a response header (3 = the app takes the download). The blocking call has no time limit. Firefox holds the request with a promise settled only by the app's reply, with no timer either. *[B1-14 B1-54 B1-55 | extract_artifact ev_99c14e06a273; extract_artifact ev_c29dd3ae1480]*

**B7.** Reconnection: the three endpoints are tried back to back, the wait after each failed round is 5 s times the round number, and attempts stop after 120 rounds (about ten hours). Nothing else restarts the loop, and there is no keep-alive timer. *[B1-15 B1-18 | extract_artifact ev_99c14e06a273]*

**B8.** On disconnect the extension drops pending replies and all capture listeners and shows an error state, but does not tell content scripts or page hooks to stop. With the app missing, the browser downloads normally. *[B1-16 B1-17 | extract_artifact ev_99c14e06a273]*

**B9.** The app assigns a client id, stored in extension storage and as a long-lived cookie on the vendor's web site so it survives storage loss. *[B1-19 B1-91 | extract_artifact ev_99c14e06a273]*

#### What is watched and how the decision is made

**B10.** Watched resource types: frames, object, image, XHR, other and media. Scripts, styles, fonts, pings and WebSockets are never seen. Only GET and POST over http, https, ftp, ftps are tracked, and a POST is ignored when its body has a file part and no form data. *[B1-24 B1-25 | extract_artifact ev_99c14e06a273]*

**B11.** Modifier keys: each frame reports Shift, Ctrl, Alt, Insert, Delete and the left mouse button. The app supplies a "force" mask and a "prevent" mask; all bits of a mask must be down. Window blur clears the state. The toolbar button turns integration off for one tab until its site changes. *[B1-27 B1-28 | extract_artifact ev_99c14e06a273; trace_application_feature ev_fdba4ac1eae2]*

**B12.** Stage 1 (request start): prevent mask, disabled tab, sub-resources when that option is off, excluded hosts and addresses, and FTP extension rules decide "leave" or "continue". *[B1-29 | extract_artifact ev_99c14e06a273]*

**B13.** Stage 2 (before headers are sent): force mask captures at once; ordered **address rules** (URL patterns with flags for method, encryption, sub-resources, frames, media class) can capture or leave; then, only when the URL has no query string, the URL extension is tested against the capture list. A capture before headers needs a synchronous answer channel (or Firefox) and an encrypted request or a clear-text option. *[B1-30 B1-31 | extract_artifact ev_99c14e06a273]*

**B14.** Stage 3 (response headers): only status 200, 206 and 304 can be captured; an HTML response in a frame that is not an attachment is left; the type is derived from the Content-Disposition name, the URL extension, or a built-in table of 103 MIME types; a type in the media list on a sub-resource opens the panel, otherwise a type in the capture list means capture. *[B1-32 B1-33 B1-34 | extract_artifact ev_99c14e06a273]*

**B15.** There is **no size threshold** and no user-gesture or duration test. Range and Content-Range are not interpreted; 206 is treated like 200. *[B1-38 | extract_artifact ev_99c14e06a273]*

**B16.** Images are never captured by extension or force rules. Redirect chains keep the first request's identity, headers and body. *[B1-37 B1-39 | extract_artifact ev_99c14e06a273]*

**B17.** File names come from Content-Disposition (RFC 5987 preferred) after splitting the header at every semicolon, even inside quotes; names are forwarded only for UTF-8 or no charset. *[B1-35 | extract_artifact ev_99c14e06a273]*

**B18.** POST bodies: raw bytes are forwarded as they are; form data is re-encoded as urlencoded or a synthetic multipart body with names and values only; a file part stops the capture. *[B1-36 | extract_artifact ev_99c14e06a273]*

**B19.** "Full-capture" mode (Chromium): the download shelf is hidden, every new browser download is paused and its details sent to the app, and the browser's download is cancelled only if the app answers "take". There is no timer for a missing answer. *[B1-43 | extract_artifact ev_99c14e06a273]*

#### What is handed over

**B20.** A capture message holds the URL, the URL before redirects, all request and response headers, the body, the derived type, a file name, the top page URL, timing, network hints (server IP family, QUIC, POST) and the proxy. Cookies are fetched separately only when no request headers were seen. *[B1-45 B1-46 B1-47 B1-51 | extract_artifact ev_99c14e06a273]*

**B21.** Cookie queries use the URL only: container, private-store and partition keys are never passed, and private browsing is not reported to the app. *[B1-42 B1-48 | extract_artifact ev_99c14e06a273]*

**B22.** The proxy is reported in full: the Chromium proxy setting and bypass list as one string (PAC text up to 50,000 characters), or the per-request proxy in Firefox **including the proxy authorization value**. *[B1-50 | extract_artifact ev_99c14e06a273]*

**B23.** Menu commands and link batches carry URL, frame referrer, top page, `download` attribute, link text, cookies per link, user agent and proxy; a batch adds the page title and the page's own cookies. *[B1-49 B1-83 B1-84 | extract_artifact ev_99c14e06a273]*

#### Taking the download away from the browser

**B24.** Cancellation is chosen by context: close a fresh tab; redirect a frame to an empty script URL; redirect a direct download to the loopback "do nothing" URL or a notice page; otherwise cancel. *[B1-52 B1-56 | extract_artifact ev_99c14e06a273; extract_artifact ev_c29dd3ae1480]*

**B25.** On Chromium a capture decided before headers does not stop the browser's own request; it runs until its headers arrive. Without the synchronous channel, Chromium treats "message posted" as "taken" and asks for no reply. *[B1-53 B1-54 | extract_artifact ev_99c14e06a273; extract_artifact ev_c29dd3ae1480]*

**B26.** Pages cannot load extension resources (blocked by origin, with a random token for two own pages). Extra debugging code that resists console tricks is injected only when the app asks. *[B1-57 B1-58 | extract_artifact ev_99c14e06a273]*

#### Media detection

**B27.** Media is recognised by type lists on sub-resources, whatever their size; manifests with MPD, M3U8 or F4M extensions are accepted even against the MIME table. Address rules and site adapters add URL patterns. Each media item is announced once, at response start, with all headers. *[B1-59 B1-60 | extract_artifact ev_99c14e06a273]*

**B28.** Manifests can be fetched again by the extension itself (same method, body and headers; 10 s limit) and their text sent to the app ("content copy"). *[B1-61 B1-62 | extract_artifact ev_99c14e06a273]*

**B29.** Site adapters are data from the app (pattern lists, DOM paths and extraction expressions) for a fixed set of site classes: a large video platform, a social feed, a video host, a photo and reel network, a page element class, a content-copy class and a generic variant. The class flow is compiled in, the patterns are pushed. *[B1-63 B1-64 B1-69 | extract_artifact ev_99c14e06a273]*

**B30.** For those classes a script is injected into the page as a `data:` URL; it wraps XHR and fetch for matching URLs and talks to the content script with window messages tagged `IDM1` to `IDM5`. The only check is equal origin. It reads text bodies only (XHR text, fetch text and JSON), not streams, blobs or workers. *[B1-65 B1-66 B1-68 | extract_artifact ev_99c14e06a273]*

**B31.** To tie a hooked request to the browser's request id, the hook adds a private media type to the request's `Accept` header, which the blocking header listener removes. *[B1-67 | extract_artifact ev_99c14e06a273]*

**B32.** Some classes announce players proactively with an element id and a synthetic address; in-page navigation is detected and re-runs the adapter after the title settles. *[B1-70 B1-71 | extract_artifact ev_99c14e06a273; trace_application_feature ev_bd67ff3f4386]*

**B33.** Not present in any build: Media Source, EME or key systems, blob or object URLs, text tracks, picture-in-picture, shadow roots, worker hooks, resolution or quality labels, and subtitle logic beyond MIME and extension entries. *[B1-72 | extract_artifact ev_99c14e06a273; extract_artifact ev_9628b497aebd]*

#### The panel and link tools

**B34.** The extension draws nothing in the page. It reports geometry; the **app draws the panel** as a native window. *[B1-73 | extract_artifact ev_99c14e06a273]*

**B35.** Placement: the app asks by URL, request, port, tab, frame and panel id; the extension finds the frame (exact request, a ring of the last 30 sub-resource URLs, element sources, then tabs) and measures the element: exact source, else the focused or last-clicked media, else the largest visible one with a plausible aspect. *[B1-74 B1-75 | extract_artifact ev_99c14e06a273]*

**B36.** Geometry is a bounding box in CSS pixels, clipped by overflow ancestors; small, invisible or off-document elements report nothing; an opaque cover at the centre hides the panel, and fixed headers push it down. A sub-frame's panel is placed by asking each ancestor frame. *[B1-76 B1-77 B1-78 | extract_artifact ev_99c14e06a273]*

**B37.** The viewport's offset inside the browser window is **estimated** from window size minus tab size with fixed limits (top chrome 50 to 150 px, or 220 on Firefox), and one scale factor from the app covers DPI. Scroll and resize hide the panel and re-show it after 500 ms; element changes are debounced at 200 ms. *[B1-79 B1-80 B1-81 | extract_artifact ev_99c14e06a273]*

**B38.** Titles carry a priority (site-specific 200, detached view 130, main page 80, sub-frame 90, Open Graph 70); counters and site-name suffixes are stripped. *[B1-82 | extract_artifact ev_99c14e06a273]*

**B39.** Menu entries: download link, image or video; download selected links; download all links; transfer a browser download. Link harvest covers anchors, image maps, images, iframe sources, URLs inside script text, and selected text; it skips audio, video, source, srcset and shadow content, and does not de-duplicate across frames. *[B1-83 B1-85 B1-87 | extract_artifact ev_99c14e06a273]*

**B40.** Selecting text with links makes the app show a small panel near the pointer with the link count; clicking it sends every selected link. *[B1-86 | extract_artifact ev_99c14e06a273]*

#### Settings, permissions, MV2

**B41.** All settings come from the app at connect and are kept in memory only: masks, feature bits, and twelve pattern lists (capture types, object and image types, panel types, ignored types, excluded hosts and addresses, distrusted MIME types, hosts without panel, selection hosts, address rules, full-capture exceptions). *[B1-88 B1-89 B1-90 | extract_artifact ev_99c14e06a273]*

**B42.** A consent page for data transfer ships in all packages but is active only in Firefox; the shipped Firefox build does not gate capture on it. *[B1-100 | extract_artifact ev_c29dd3ae1480; extract_artifact ev_99c14e06a273]*

**B43.** Constructs tied to Manifest V2: blocking webRequest for nine purposes, a background page with synchronous XHR, FileReader, alert and screen, in-memory state, menu callbacks, code-string injection. *[B1-104 B1-105 B1-106 B1-107 | extract_artifact ev_99c14e06a273]*

**B44.** Tabs that were open before the app connected are flagged; if such a page has a `video` element, the tab is reloaded once when it next gets focus. *[B1-5 | extract_artifact ev_99c14e06a273]*

**B45.** The proxy permission is read-only, management is used for uninstall, brand probes and (Edge) disabling the twin store variant, and the notification and display options are optional; `externally_connectable` domains and some code paths are declared but unused. *[B1-92 B1-93 B1-95 B1-96 B1-97 | extract_artifact ev_99c14e06a273; extract_artifact ev_c29dd3ae1480]*

### Native capture (N)

#### Components

**N1.** The capture path is split over small programs and libraries: a native-messaging host that only relays; a **monitor DLL** (one per logon session) that makes every decision; a shell icon-overlay DLL or a helper program that loads the monitor; kernel filter drivers of two generations; a COM file agent; and IDMan itself, which receives finished requests by COM. The pipe the extension side talks to belongs to the monitor, not to IDMan. *[B2-3 B2-10 B2-12 B2-13 B2-16 B2-29 B2-97 | procedure_pseudo_code ev_0b39033c7fd0; search_strings ev_ea3623836bf5; list_strings ev_8eb6632f971c; procedure_pseudo_code ev_602edd3207e0; procedure_pseudo_code ev_c7df21a3879f]*

**N2.** Smaller helpers: a button-and-panel window library, an older key-state library, an Internet Explorer broker that registers its own elevation policy, a small starter that creates one COM object, a file-type library with a content-sniffing engine, and a client library that speaks the monitor's data-client messages. *[B2-79 B2-98 B2-99 B2-104 B2-105 B2-107 | inspect_native_exports ev_3c4447527b14; inspect_native_exports ev_5b61e0998707; procedure_pseudo_code ev_40a4e48cf7a0; procedure_pseudo_code ev_a31e8a957fe5; procedure_pseudo_code ev_dd7a77e365bc]*

#### Native-messaging host

**N3.** The host is a small 32-bit program without network imports. It relays frames with a 32-bit length prefix between standard input and output and one named pipe `\\.\pipe\IDMNetworkMonitor.<session id>`. It unescapes JSON strings from the browser and escapes text for the browser. Buffers start at 1 MiB (from the browser) and 64 KiB (to the browser), grow on demand, and **no maximum message size is enforced**. *[B2-2 B2-3 B2-5 B2-6 | inspect_pe_imports ev_b68a95330932; procedure_pseudo_code ev_0b39033c7fd0]*

**N4.** It first tests a mutex. If the monitor is not running and the install-status value allows it, it starts IDMan through COM with a pseudo address and then exits **without relaying**. The first message it sends to the pipe is its own: the browser's process id (from the stdin peer or the parent, checked against creation times). On any error it exits with code 0 and no diagnostic. *[B2-4 B2-8 B2-9 | procedure_pseudo_code ev_0b39033c7fd0; procedure_pseudo_code ev_6ec0ba005294; read_bytes ev_f0c9b7347f35]*

#### Monitor

**N5.** The monitor is one instance per logon session, guarded by a mutex, with one event loop (driver event, configuration change, scale changes, socket accept, pipe connect, one event per client, thread messages) and one input thread. The shell overlay DLL (or `IDMIntegrator64.exe`) loads it; IDMan starts it by running the integrator when the mutex is missing; the integrator refuses to run on an ARM64 machine. Both hosts watch a machine status value to end, unload or reload it. The overlay switches itself off in some programs and in elevated processes, and gives up when it is woken more than 20 times per second for 6 seconds. *[B2-11 B2-12 B2-13 B2-14 B2-16 B2-17 | procedure_pseudo_code ev_d6c2f7c58ba5; list_strings ev_8eb6632f971c; procedure_pseudo_code ev_602edd3207e0; procedure_pseudo_code ev_935f3aa7217f; procedure_pseudo_code ev_c7df21a3879f]*

**N6.** Pipe server: duplex, byte mode, up to 255 instances, 4 KiB and 128 KiB buffers, remote clients rejected on recent Windows, **default security descriptor**. The monitor also listens on TCP 127.0.0.1 on a **system-chosen port** and gives that port to the driver when it registers. *[B2-18 B2-19 B2-33 | procedure_pseudo_code ev_99125902c796; procedure_pseudo_code ev_b81c94915110; procedure_pseudo_code ev_5e7c4c025135]*

**N7.** The loopback front end speaks HTTP and WebSocket. A WebSocket upgrade must be version 13, have `Host` `127.0.0.1:1001` or `0.1.0.1:1001`, an allowed `Origin` (stored obfuscated: four exact values and three prefixes) and the sub-protocol. HTTP paths deliver one message to a connected client by a small integer id (`POST /client/<id>`, at most 4 MiB) or echo a text as the status line (`GET /status/...`). Both answer with an open cross-origin header. *[B2-20 B2-21 | procedure_pseudo_code ev_4df5ccead0f4]*

**N8.** Messages use the same text format on the pipe, on a WebSocket and over HTTP. A connection must first say hello (extension, native host, list viewer, or data client); after that a fixed set of types is accepted, each with a minimum number of integers. The hello carries a protocol number, an extension version number, a capability mask, a process id, a protocol-kind mask, a client id and a keep-alive period. The capability mask says which driver events are still processed although an extension is connected. *[B2-22 B2-23 B2-24 B2-25 B2-51 B2-52 B2-53 | procedure_pseudo_code ev_1baf8f42e34d; procedure_pseudo_code ev_250122a67605; procedure_pseudo_code ev_c7812b4fd7c1; procedure_pseudo_code ev_331e1e2dbce3; procedure_pseudo_code ev_f97371743721]*

**N9.** Straight after hello the monitor pushes one environment message (display values, scale, client id, program version), one settings message with the key masks and all lists, and the site-rule messages. A keep-alive message exists when the hello asks for it. *[B2-27 B2-28 B2-54 B2-55 | procedure_pseudo_code ev_8b2fe6ef1c2f; procedure_pseudo_code ev_959a8d4b91b6; procedure_pseudo_code ev_467406b843ca]*

#### How a capture request is judged

**N10.** A capture message carries a request id, a second id, a time, a number used as HTTP status, a protocol kind, a class, a tab value and a frame value; 22 item keys are read, which the extension fills with addresses, headers, body, cookies, type, name, proxy and the top page. Class 1 is "captured before headers", 2 "at headers", 3 "forced", 4 "media", 5 "content manifest", 6 "redirect"; 7 only marks a record. A protocol kind other than HTTP and FTP is refused with a failure flag when a reply was asked. *[B2-56 B2-57 B2-58 B2-61 B1-45 B1-46 B1-47 | procedure_pseudo_code ev_cb1d6ab9169e; procedure_pseudo_code ev_331e1e2dbce3; procedure_pseudo_code ev_f860ed8904c2; procedure_pseudo_code ev_bd11b0f69d39; extract_artifact ev_99c14e06a273]*

**N11.** The file name is taken from the `filename` parameter of the header tested for `attachment`, else from a `name` parameter of a second header. Content requests are parsed as manifests (F4M, M3U8, DASH, or a site format). For requests that did not come from the extension, a media type becomes a panel request unless the resource host or page host is excluded. Host-specific code is compiled in for several large sites, and each media type has a minimum size below which the request is left alone. *[B2-60 B2-61 B2-62 B2-63 B2-64 | procedure_pseudo_code ev_2690a5763016; procedure_pseudo_code ev_bd11b0f69d39; procedure_pseudo_code ev_96145e3087fd]*

**N12.** Decision order: the same request decided within the last 5 s repeats that verdict; an empty URL is undecided; a closed browser gate means "leave"; media goes to the panel path; a request from the driver that needs a question is asked of the extension or the panel controller; otherwise it is transferred to IDMan. Verdict values: 0 nothing, 1 leave to the browser, 2 media panel, 3 taken, 6 keep watching, -1 pending. A pending request waits 45 s (classes 1 to 3) or 5 s (class 4 and up). *[B2-65 B2-67 B2-68 | procedure_pseudo_code ev_492861ae3451]*

**N13.** The browser gate tests the process name against the enabled, disabled, excluded and known-browser lists. An unlisted program is asked about with a Yes/No box only when an option is on, and the answer is stored per executable. *[B2-66 | procedure_pseudo_code ev_5085d99ba9e9]*

**N14.** A verdict goes back to whoever asked. The driver gets "take" for 3, "continue" for 6, "pass" for anything else. The extension gets a reply only if its message asked for one; in the synchronous HTTP form the verdict is a response header. When a client disconnects, its open questions are finished with verdict "leave". *[B2-69 B2-70 B2-71 B2-73 | procedure_pseudo_code ev_ba2f4946dcdd; procedure_pseudo_code ev_cb2be57f798f; procedure_pseudo_code ev_cb79ea53fe66; procedure_pseudo_code ev_3c0d62ef0e35]*

**N15.** Transfer to IDMan is one COM call on a worker thread, with eight strings, an option word and two variants; **success maps to verdict 3 and any other result to verdict 1**, and a failure other than "not implemented" shows one error text. A batch is a second method with a two-dimensional array of 27 strings per link, of which the capture path fills ten. *[B2-29 B2-30 B2-72 B2-81 | procedure_pseudo_code ev_04ca203a8c8b; procedure_pseudo_code ev_4d4be79f34ca; procedure_pseudo_code ev_909af79e5c8d; procedure_pseudo_code ev_349c8cb6daf6; procedure_pseudo_code ev_0c60bf15ffdf]*

**N16.** For a driver-originated download, or for the media path, the monitor can ask the extension (type 12) with ids, time, protocol kind, class and addresses. The answer names a code, a window, an element, a tab, a title and cookies; code 2 opens the panel, code 3 starts the transfer. *[B2-74 B2-75 B2-76 | procedure_pseudo_code ev_b996948f65e0; xrefs ev_6ad19cebcd52; procedure_pseudo_code ev_157d363f9358]*

**N17.** Cookies can be read for a URL on behalf of a client through a data client that forwards the question to the extension; the last active browser client can be asked for. A list viewer can ask for the connected clients. *[B2-77 B2-78 B2-79 | procedure_pseudo_code ev_0ed8e601819f; procedure_pseudo_code ev_c7be06060bbd; inspect_native_exports ev_3c4447527b14]*

#### The IDMan side

**N18.** IDMan exposes one COM class with three methods after the standard ones. The first two end in one function that builds a download record and posts a message to the main window (asynchronously); one option bit makes the delivery synchronous, and then the answer decides the outcome. A refusal returns "not implemented"; a general failure code also exists; otherwise the call succeeds. *[B2-82 B2-83 B2-84 B2-85 B2-86 | read_bytes ev_cf1751f05b8c; procedure_pseudo_code ev_e1dbdee5c337; procedure_pseudo_code ev_65d47ad5d207; read_bytes ev_0a6b1c213ae1]*

#### How each browser is integrated

**N19.** Native host registration: one key per Chromium and Mozilla family (Edge and CocCoc get their own), value = path of the manifest, rewritten only when it differs. Two Chromium extension ids and one Mozilla id are allowed. A Chromium key holds the path of the packaged extension; Firefox has its own key and package. *[B2-1 B2-43 B2-44 B2-87 B2-88 | search_strings ev_92bb5d6d474f; procedure_pseudo_code ev_67ffe1e62282; procedure_pseudo_code ev_ce438057552e; procedure_pseudo_code ev_7464627e3736; procedure_pseudo_code ev_b59e11d51f36]*

**N20.** To keep the Manifest V2 extension usable in Chrome the program writes a per-user policy value (`ExtensionManifestV2Availability` = 2) once at start, asks for a browser restart, and removes it when integration is off. *[B2-45 | procedure_pseudo_code ev_30ab3902c252; search_strings ev_92bb5d6d474f]*

**N21.** The monitor is configured through the user's registry hive: one "time" value is the change signal, after which everything is read again; special keys have their own subkey, each browser executable has an on/off value, and the settings table lists the option names. *[B2-39 B2-40 B2-41 B2-109 | procedure_pseudo_code ev_bf6170091799; search_strings ev_85eda742e2e9; read_bytes ev_ec991a3f6672]*

**N22.** 20 browser executables are known by name to IDMan; the monitor's own lists hold 60 browsers, 46 excluded processes and 31 proxy or antivirus processes. *[B2-47 B2-110 | search_strings ev_265ff11696d7; procedure_pseudo_code ev_e2042a48d4b3; search_strings ev_85eda742e2e9]*

#### Kernel driver (design level)

**N23.** Two driver families ship: a filter-platform driver (x86, x64 and ARM64) and an older one that imports TDI helpers (x86 and x64). The filter-platform device is open to all authenticated users. Installation is done by an elevated helper, an old driver and a legacy Winsock provider are removed on newer Windows, and a missing or stopped Base Filtering Engine is reported once. *[B2-46 B2-89 B2-97 | inspect_binary_hardening ev_cb36fe175491; inspect_binary_hardening ev_bb3c66f6114b; inspect_binary_hardening ev_d9e50661de8f; inspect_binary_hardening ev_264a5927edcd; inspect_binary_hardening ev_bcb1e4ad9755]*

**N24.** The filter sits on connection establishment, accept and stream layers, plus connect-redirect on Windows 7 and later (or two other outbound layers on Vista). It can watch streams, inject into them, clone and transport-send. It imports **no cryptography library and contains only clear-text protocol words**: HTTP headers, FTP-like replies, RTMP commands. *[B2-90 B2-91 | procedure_pseudo_code ev_04f1acdabb38; xrefs ev_4089ac57b5f9; inspect_pe_imports ev_557823b0d613; list_strings ev_1119e415ced5]*

**N25.** A virtual address is built in: 0.1.0.1 port 1001 by default (service parameters can replace it; a zero switches the redirect layers off). The driver also keeps a kernel socket on 127.0.0.1 and that port, and a send-side function rewrites ports and the remote address between the two. A clear-text WebSocket request to that host gets the caller's process id inserted as a header line. *[B2-92 B2-93 B2-94 | read_bytes ev_0b39dd673091; procedure_pseudo_code ev_8b665e7095e4; procedure_pseudo_code ev_6218d208ff37]*

**N26.** "Take" for HTTP makes the driver answer the browser with a "204 Intercepted" response and close; for FTP it is a 426 line; "continue" keeps watching. Driver events: HTTP request, FTP request, RTMP request, later HTTP data, connection closed, and two logs. *[B2-34 B2-95 | procedure_pseudo_code ev_2ad48da60ab0; procedure_pseudo_code ev_f97371743721; procedure_pseudo_code ev_986f00e3ebbb; procedure_pseudo_code ev_890fa004529e]*

**N27.** The extension comes first: when an extension client is connected for the owning process, the driver event is passed through unless the client declared the matching capability bit (HTTP 1, FTP 2, RTMP 4). A process of another session is ignored unless it is a service and that option is on. A process can also be marked by an environment variable. *[B2-35 B2-36 B2-52 | procedure_pseudo_code ev_f97371743721]*

#### Keys, panel and button

**N28.** One thread installs low-level keyboard and mouse hooks and two window-event hooks, and keeps a one-byte state (Shift 1, Ctrl 2, Alt 4, Insert 8, Delete 16, "=" 32, left button 128). Force and prevent are active only when all configured keys are held; a change is pushed to the driver with the foreground process id, and the masks are sent to the extension. *[B2-28 B2-37 B2-38 | procedure_pseudo_code ev_959a8d4b91b6; procedure_pseudo_code ev_44a02f1c5df0; procedure_pseudo_code ev_192f8b4a34a8]*

**N29.** The floating panel is its own window class, created as a child of the window given to it, with topmost style and optionally layered; it follows the monitor's scale, uses a 500 ms timer for panels that stay, and is updated by private window messages. The library has its own COM call sites and texts for a failed transfer and for different elevation levels. *[B2-99 B2-100 B2-101 B2-102 | procedure_pseudo_code ev_40a4e48cf7a0; procedure_pseudo_code ev_42baf2d7f182; find_xrefs_to_name ev_881c05f0543a]*

**N30.** Panel settings include position, minimum show time, view and "show all media options". A panel controller window (named class, title = process id) is looked up for the process and up to 25 parents; a window message is sent to it only with one capability bit and for RTMP, otherwise the verdict is "leave". *[B2-102 B2-103 | find_xrefs_to_name ev_881c05f0543a; search_strings ev_be287cf52c15; procedure_pseudo_code ev_d5760e2e2541; procedure_pseudo_code ev_33f072fafcc3]*

#### Elevation and file types

**N31.** Elevation helpers: an Internet Explorer broker that writes a per-user elevation policy entry; a starter that waits, creates one out-of-process COM object, retries once and exits; and a COM file library that imports copy, move, delete, folder, file-time and token-integrity functions and refers to DllHost, the UAC key, a shell-extension block list, the Chrome policy of N20 and TLS 1.3 client settings. *[B2-104 B2-105 B2-106 | procedure_pseudo_code ev_a31e8a957fe5; procedure_pseudo_code ev_dd7a77e365bc; inspect_native_exports ev_887563ec6302]*

**N32.** File-type data: a packed data file of 185,031 bytes (entropy 8.0 bits per byte) named by a library that contains a content-sniffing engine, another packed file of 4,608 bytes, and a text file of URL exclusion patterns. *[B2-107 B2-108 | inspect_native_exports ev_4b14f55b5a8d; inspect_desktop_application ev_a266430f60f6; inspect_byte_entropy ev_f806cd145a81; inspect_byte_entropy ev_8c9a791b0ad5; inspect_byte_entropy ev_d4256213a156]*

#### Defaults and legacy parts

**N33.** Built-in defaults in the monitor: 55 capture extensions, 13 page-resource types, 25 media-panel types, 8 compressed types, 7 generic MIME types, 13 excluded user agents, and the process lists above. The driver, "find applications" and service catching are off, local connections are on, traffic recording is off. *[B2-42 B2-110 | procedure_pseudo_code ev_e2042a48d4b3; search_strings ev_85eda742e2e9]*

**N34.** Still shipped beside the current parts: Internet Explorer helpers, libraries and packages for old Firefox, Netscape and Opera, an older Chromium package, a proxy auto-config library and the TDI driver. *[B2-97 B2-98 | inspect_desktop_application ev_a475d001c76c; inspect_native_exports ev_cc2e988280ad; inspect_native_exports ev_28b778e45491; inspect_pe_imports ev_963e862032f9; xrefs ev_0797534d7944]*

### Media and streams (M)

#### Where the work happens

**M1.** Four places share the work. The network-monitor DLL builds the panel items (labels, HLS, DASH, HDS and site records). A DASH parser DLL is loaded by it on demand. IDMan.exe holds the HLS parser, the fragment list, MP4 and TS readers, writers and mixers. `idmvconv.dll` holds Matroska, FLV, AAC and TS operations. *[C1 C2 C4 C5 | search_strings ev_954e744bfcac; search_strings ev_2ecd12c8d11a; search_strings ev_a437b7b5a5ba; procedure_pseudo_code ev_fb5db764f71f]*

**M2.** Media reaches IDMan through private link prefixes that select a stream type: HDS, HLS, HLS pair, Vimeo-style JSON, paired MP4, DASH video plus audio, DASH single track, byte-range file, segment-count stream. *[C6 C11 C12 | procedure_pseudo_code ev_a5456d6636ec; procedure_pseudo_code ev_89708a9042b4; procedure_pseudo_code ev_18a7b891eb6b]*

**M3.** A paired link creates two linked download objects (video points to audio and back). The two run as separate sessions in parallel; a missing or failed audio part is started again, and finalising waits for it. *[C7 C69 C70 | procedure_pseudo_code ev_a5456d6636ec; procedure_pseudo_code ev_09cf60844aee; procedure_pseudo_code ev_49ea6ac0ba14]*

**M4.** Defaults and clean-up: without a title the files are called `video.<ext>` and `audio.<ext>`; for one large video host, range-like query parameters are removed so the whole resource is requested; another host's `&bytes=` links become a byte-range file with a first range capped at 2 MiB. *[C8 C9 C10 | procedure_pseudo_code ev_a5456d6636ec]*

**M5.** HDS manifests arrive as two text blocks inside the link and are parsed at session start. The JSON type downloads its manifest first, parses it, rewrites the first fragment, and logs failures by name. *[C13 C14 | procedure_pseudo_code ev_700d83db6b0d; xrefs ev_ef28efcc28b7; procedure_pseudo_code ev_1a798b4c6de6]*

#### HLS

**M6.** The panel module reads master playlists (renditions with type audio, video, subtitles, closed captions; variant streams) and media playlists (version, target duration, sequence, byte range, dates, discontinuity). **Any key line only sets one flag**; its method is not parsed. The type is the common extension of the segments (TS, MP4, M4V, M4A, AAC, MP3, AC3, EAC3, VTT, IMSC; anything else is TS). *[C16 C17 C18 | procedure_pseudo_code ev_80f420a69c2a; procedure_pseudo_code ev_bbdff1207f43; procedure_pseudo_code ev_0fa9a2a8138c]*

**M7.** Panel labels for HLS: rendition name in capitals, height as "720p" style, bandwidth as kbps and an optional marker. Segment addresses with a common start collapse into one address ending in `*`, so single segments do not become panel items. *[C19 C20 | procedure_pseudo_code ev_0fa9a2a8138c]*

**M8.** IDMan's own parser reads variants (program, bandwidth, codecs, resolution, group names), byte ranges (a missing offset continues the previous range), EXT-X-MAP (added as a zero-length segment; the list becomes fragmented MP4 unless the map is `.ts`) and floating-point durations. Discontinuity, dates and playlist type are recognised but kept nowhere. *[C22 C23 C24 C25 C26 C27 | procedure_pseudo_code ev_0cf25b729a6d; procedure_pseudo_code ev_99c10cf3c055; procedure_pseudo_code ev_35a11fbb7f24; procedure_pseudo_code ev_2b2a4133e9ff; procedure_pseudo_code ev_6add7e3989a0]*

**M9.** Both parsers compare the end-of-list tag **without its leading `#`**, unlike every other tag. *[C17 C28 | procedure_pseudo_code ev_bbdff1207f43; read_bytes ev_dc31d8ea6f2a; procedure_pseudo_code ev_2b2a4133e9ff]*

**M10.** The conversion to fragments uses only the first-segment pointer, the total duration, the count and the encrypted and fragmented-MP4 flags. It does not use the media sequence, the end flag or the variant list. Segment addresses are combined with the playlist address; a segment without `?` or `/` inherits the playlist's query string; an address of 10,240 characters or more is skipped without an error. *[C29 C30 | procedure_pseudo_code ev_ecb4a787c032; xrefs ev_b26ca4ed2c00]*

#### Fragment scheduling

**M11.** All segmented formats end in one fragment list (a linked list with cumulative start times) that eleven producers fill. Connections = min(configured maximum, number of fragments), never below one; each connection handles **one fragment at a time** and fragments are never split between connections. *[C31 C32 C33 | procedure_pseudo_code ev_253fc1b7eb89; procedure_pseudo_code ev_a2568f3eda5d; procedure_pseudo_code ev_8a5ecb1aae7c]*

**M12.** When a fragment ends the connection takes the next one; with no work left it goes idle. *[C34 | procedure_pseudo_code ev_ff6fb41e667f; procedure_pseudo_code ev_6554195149d8]*

**M13.** A fragment that fails part-way restarts from its own beginning (its bytes are subtracted from the session total); only the byte-range file keeps its position. After a server-side close, HLS restarts the fragment; for the **last** fragment the received length can be accepted as its end. *[C35 C36 | procedure_pseudo_code ev_6554195149d8]*

**M14.** Every fragment has its own temporary file; state is written to the registry per download and per fragment (up to four values per fragment). On resume each file is opened and measured; an unreadable one is marked not done. Assembly renames the first file and appends the rest. *[C37 C38 C39 | procedure_pseudo_code ev_dcb4ab2cb4d8; procedure_pseudo_code ev_30a77e05ee42; procedure_pseudo_code ev_9b9225ae7fbb]*

**M15.** A byte-range single file becomes a fragment list after its first range arrives. *[C40 | procedure_pseudo_code ev_8ed944acb225; procedure_pseudo_code ev_253fc1b7eb89]*

#### Live streams

**M16.** A download becomes "live" when a session ends with a particular result while duration and size are unknown; the session then restarts in another mode. Stopping a running live download asks whether to keep the broadcast as a complete file, because the position cannot be resumed. *[C41 C42 | procedure_pseudo_code ev_4c1d058dca15; search_bytes ev_4ad7d56bd059; procedure_pseudo_code ev_7d5e6d9ff4a6; procedure_pseudo_code ev_1837e3642b06]*

**M17.** The panel item builder for the large video platform returns no item when the player data says "live". *[C44 | procedure_pseudo_code ev_cfaa0ccf377e]*

#### DASH

**M18.** The parser covers MPD, Period, AdaptationSet, Representation, SegmentBase, SegmentList, SegmentTemplate and SegmentTimeline, and records one protection-present byte per track. A track item holds id, height, bandwidth, duration, MIME type and codecs; it has **no language, frame rate, channel or role**. Only audio and video types produce items. *[C45 C46 C47 | procedure_pseudo_code ev_d259a1bac04f; procedure_pseudo_code ev_dbca5585c7cb; procedure_pseudo_code ev_23dfa1f1a2b4]*

**M19.** Segment lists are built for the **first period only**. Per track the initialisation segment comes first and then at most 20,000 media segments; a timeline entry with a negative repeat value produces no segment; consecutive segments with the same address merge. *[C49 C51 C52 C53 C54 | procedure_pseudo_code ev_23dfa1f1a2b4; procedure_pseudo_code ev_001b80ca7ce0; procedure_pseudo_code ev_883291a84d89; procedure_pseudo_code ev_e24e54a022dd; procedure_pseudo_code ev_79a52cade5ef]*

**M20.** In each adaptation set the representation with the selected id is taken; for audio a representation is chosen automatically, the last one listed. *[C50 | procedure_pseudo_code ev_23dfa1f1a2b4; procedure_pseudo_code ev_561762fe6437]*

**M21.** IDMan takes the selected id from the link, asks the parser for segments, gives the video list to the object that has an audio partner and the audio list to the partner, and stores the list only when it has more than one fragment. *[C56 C57 | procedure_pseudo_code ev_5e9c58b8c344; procedure_pseudo_code ev_700d83db6b0d]*

**M22.** Panel items for DASH: container from the MIME sub-type (default MP4 or M4A), height, bandwidth in kbps, and the word "AV1" when codecs start with it. No other codec is named. *[C58 C59 | procedure_pseudo_code ev_003d34cfb841]*

#### Panel data and other sources

**M23.** The panel text set includes resolution, duration, "audio only", "video only", "subtitles" and "unknown format"; labels for the large video platform come from a built-in format table, and the frame rate is shown only below 24 or above 30. Caption tracks are read for address and language code. *[C60 C61 | search_strings ev_a437b7b5a5ba; xrefs ev_6926ec01cda5; procedure_pseudo_code ev_cfaa0ccf377e; procedure_pseudo_code ev_c2bad074c7d8]*

**M24.** A panel item is published only when its state bits are zero; minimum sizes are configured per extension in KB; panel scope is configured by type list, exception list and view mode. *[C62 C63 C64 | procedure_pseudo_code ev_cfaa0ccf377e; procedure_pseudo_code ev_90491c303dca; search_strings ev_1edcb368b3cd]*

#### Protected content

**M25.** A playlist with any key line is marked encrypted; the fragment list is not used and the download stops with a dedicated error. The list shows a general "protected" message and a message box says the stream cannot be downloaded for legal reasons and names where to turn the panel off for protected content; `rtmpe://` is refused with the same message. *[C65 C66 | procedure_pseudo_code ev_2b2a4133e9ff; procedure_pseudo_code ev_ecb4a787c032; procedure_pseudo_code ev_c50bdc45f1ad; procedure_pseudo_code ev_b835b24658d0]*

**M26.** Protected DASH tracks are recorded and kept in an unpublished state by default. Segment mode and the IDMan DASH entry do not read the protection byte, and the MP4 code has no comparison for protection boxes. *[C67 C68 | procedure_pseudo_code ev_23dfa1f1a2b4; procedure_pseudo_code ev_003d34cfb841; search_bytes ev_8b11b18af1ff; search_bytes ev_8d4b42e5fb71]*

#### Finalising and containers

**M27.** A fragmented-MP4 result is rewritten as plain MP4 next to the original, which is replaced. A pair is first mixed as MP4 in-house; if that fails and an input is not MP4, the mix is repeated as Matroska. WebM pairs use the Matroska mixer; other mixes rewrite the MP4 side first; a single WebM or OGG track is normalised. *[C71 C72 C73 C74 | procedure_pseudo_code ev_49ea6ac0ba14; procedure_pseudo_code ev_d013ed2f2832]*

**M28.** HLS pairs: two fragmented-MP4 inputs give MP4 (the `.ts` name becomes `.mp4`); two TS inputs are scanned and mixed into one TS; on a format mismatch with AAC audio the audio is converted and mixed again; otherwise the audio stays as a second file. A single TS download stays TS and only gets a scan pass. *[C75 C76 | procedure_pseudo_code ev_49ea6ac0ba14; procedure_pseudo_code ev_63a44621dc31; procedure_pseudo_code ev_3eeaf3812d65]*

**M29.** The TS scan reads 188-byte packets, needs sync in the first 1,024 bytes, and keeps one program when several exist; the mixer orders packets by their 64-bit time stamps. *[C77 C78 | procedure_pseudo_code ev_2ecd32b03691; procedure_pseudo_code ev_32ce39e85ff1; procedure_pseudo_code ev_9d40a5982ce8; procedure_pseudo_code ev_63a44621dc31]*

**M30.** Free space is checked before mixing; when the output cannot be created the mix is repeated in the temporary folder. *[C79 | procedure_pseudo_code ev_49ea6ac0ba14; search_strings ev_b024593aa1ba]*

**M31.** The in-house MP4 mix copies all of the first input, then all of the second (no interleaving), writes `mdat` first and `moov` **last**, copies sample entries unchanged and has no subtitle, chapter or tag box. Buffers are 6 MB and 20,000,000 bytes. *[C80 C81 C82 | procedure_pseudo_code ev_c25c4728d591; procedure_pseudo_code ev_79b23547cd05; search_bytes ev_f6baf768631e]*

**M32.** Progress is a 0 to 1000 value sent as a synchronous window message. The file dialog changes `.ts` to `.mp4` when a stream turns out to be fragmented MP4. *[C83 C84 | procedure_pseudo_code ev_79b23547cd05; procedure_pseudo_code ev_4e4c99f162ea; procedure_pseudo_code ev_e920b439c764; procedure_pseudo_code ev_253fc1b7eb89]*

**M33.** No setting chooses the output container. Only tip values exist (prompts about file associations and a VP9 decoder). *[C86 C87 C88 | procedure_pseudo_code ev_82a98996a210; procedure_pseudo_code ev_6836fc28e609; search_strings ev_1edcb368b3cd]*

**M34.** `idmvconv.dll` remuxes only: MP4 or MKV with MKV into MKV, WebM audio normalisation, FLV to MP4, AAC into TS, TS to MP4 or MKV, TS plus AAC. Seven exports are not named in IDMan.exe. *[C3 C89 C90 C91 C93 C94 C96 | inspect_native_exports ev_ec7f31d23a9d; procedure_pseudo_code ev_5ccd63939036; procedure_pseudo_code ev_edb48cecbb83; procedure_pseudo_code ev_0d00fd64e328; procedure_pseudo_code ev_9f868e4abf28]*

**M35.** Codec tables: TS maps MPEG audio, AAC, MPEG-4 and H.264 but not stream types 0x24 (HEVC) and 0x81 (AC-3); the Matroska id map covers AAC, MP3, AVC, VP6 and AV1 (others pass unchanged); FLV audio that is not AAC is labelled MP3. Fragmented MP4 cannot be read by the DLL. *[C95 C97 C98 C101 | procedure_pseudo_code ev_46f5972ba45c; procedure_pseudo_code ev_613c2a0d9d9b; procedure_pseudo_code ev_90275279ba70; search_bytes ev_0ff9f2d543b0]*

**M36.** The Matroska writer produces no chapters or attachments; each input opened by the DLL gets a 52,428,800-byte buffer. *[C99 C100 | search_bytes ev_8f9b70d0f6ff; search_bytes ev_657ffd686e65; procedure_pseudo_code ev_f78675c39bfe]*

### Queues and scheduler (Q)

**Q1.** A queue has an ordered list of downloads (id, failed-try count, done flag), a running flag, a resume flag, one schedule and a numeric id. Two queues always exist: 1 = main download queue, 2 = synchronization queue; user queues get larger ids. *[D21 D22 | procedure_pseudo_code ev_682784d8789d; procedure_pseudo_code ev_76da3fffe83f; procedure_pseudo_code ev_123a4ae010e5; procedure_pseudo_code ev_21fc25a72ff0]*

**Q2.** Storage: the item list is a text file `q_<id>.dt` (space-separated ids) and the schedule a binary file `s_<id>.dt` (header with interval, files at once, retries, times, day mask, flags, then file-to-open and queue name, then start-with-program and power bytes; files under 0x38 bytes are rejected). The main queue is also mirrored in two registry keys. *[D23 D24 D26 | procedure_pseudo_code ev_682784d8789d; procedure_pseudo_code ev_e158da9a80a1; procedure_pseudo_code ev_e4422dff0e72]*

**Q3.** Defaults: interval 120 minutes, one-time, 1 file at a time (the two built-in queues use 4), every day, start 23:00, stop 07:30, all enable flags off. *[D25 | procedure_pseudo_code ev_8943f78a6a44; procedure_pseudo_code ev_403e59d229e2]*

**Q4.** Queue pump: items start in list order up to "files at the same time". A failed item moves to the tail; the failed-try count is used only with a retry limit. A one-time queue removes an item when complete; the synchronization queue marks it done and re-requests completed files on later passes. Starting a queue clears counters unless it is a resume. *[D28 D29 D31 | procedure_pseudo_code ev_956cebe9d6eb; procedure_pseudo_code ev_920a2f7f43dd; procedure_pseudo_code ev_76da3fffe83f]*

**Q5.** Reordering: up, down and drag to a position. Adding an item writes the queue id into that download; deleting a queue clears its items and deletes its files. *[D27 D30 | procedure_pseudo_code ev_94b63caa6c85; procedure_pseudo_code ev_43698694f434; procedure_pseudo_code ev_957692fcccc4; procedure_pseudo_code ev_b70d46ac6bdd]*

**Q6.** Schedule rules: one-time (or a date) or weekday mask (Monday 1 to Sunday 64); the main queue is forced to one-time and the synchronization queue to periodic. Periodic: start at a time and again every N minutes until a stop time. Stop is a time too. *[D32 D39 D41 D42 D43 | procedure_pseudo_code ev_a4ab1c374285; procedure_pseudo_code ev_cd967600c325; procedure_pseudo_code ev_ec7e8d52c2de; procedure_pseudo_code ev_48e44526ede2]*

**Q7.** The scheduler is **polled by the program's own timer**: every 30 s (10 s after a stop) each queue is tested; a start matches when the current hour and minute equal the start time and 59 seconds have passed since the last start. A stop also matches by equal hour and minute. The same pass checks grabber projects. The binary has no Task Scheduler names. *[D41 D43 D44 D49 | procedure_pseudo_code ev_ec7e8d52c2de; procedure_pseudo_code ev_48e44526ede2; procedure_pseudo_code ev_95b58dd50e83; search_strings ev_45d385fb8ea6]*

**Q8.** When a queue finishes: open a chosen file, hang up the modem, turn the computer off (200 ms timer, force flag, shut down / sleep / hibernate), then exit the program, asking when other downloads run. *[D40 D46 | procedure_pseudo_code ev_cd967600c325; procedure_pseudo_code ev_2fba62cd6072; procedure_pseudo_code ev_66331d7b5737]*

**Q9.** Wake-up: on suspend a thread arms a waitable timer with the resume flag, after checking the power plan's wake-timer settings; when it fires the queue starts. A warning dialog explains when wake timers are off. *[D47 D48 | procedure_pseudo_code ev_c73dca332668; read_bytes ev_006714ce7347; procedure_pseudo_code ev_05cbc9f2babb; inspect_pe_resources ev_0b37ba73395d]*

**Q10.** Scheduler dialog: a tree of queues with new, delete, start now, stop; tabs "Schedule" and "Files in the queue"; a "start on program start-up" option; the next start and the nearest queue are calculated from enabled, non-empty queues. *[D34 D35 D36 D50 | inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_20862ee00465]*

**Q11.** Queue choice can be asked when the user picks "download later" or closes a batch, with a remembered state and queue id. *[D33 | procedure_pseudo_code ev_06215b7180d6; procedure_pseudo_code ev_64fd889c9cc5]*

### Interface, options, automation, grabber (U)

#### Main window

**U1.** A tree (All Downloads, Unfinished, Finished, Grabber projects, Queues, with categories below) beside a report list, a 12-button toolbar, a menu and a search bar. Twelve columns: queue, name, status, size, time left, rate, description, date added, last try, save to, referer, parent page; column choice, order and sort are saved. *[D1 D2 D3 D4 | inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_7afc17e8b933]*

**U2.** Commands: add URL, batch, clipboard batch, grabber, drop target, export and import, pause all, stop all, delete completed, redownload, resume, stop, remove, find, options, scheduler, start and stop queues, speed limiter, columns, arrange, toolbar, dark mode, fonts, language, tray style. Dynamic menus cover languages (up to 150), queues (up to 200) and toolbar skins (up to 250). *[D5 D6 D7 D8 | read_bytes ev_94fa260d5e37; inspect_pe_resources ev_0b37ba73395d; procedure_assembly ev_f46f42a20f29]*

**U3.** Dialogs: add URL, download information, progress with tabs, complete, all links, batch, duplicates, delete confirmations, properties, drop target, find, export selection, shutdown countdown, reboot prompt. *[D9 | inspect_pe_resources ev_0b37ba73395d]*

**U4.** Each download is a numbered registry subkey with about 40 values; a global counter hands out ids. *[D11 D12 D13 | procedure_pseudo_code ev_f9f1b1b20a57; procedure_pseudo_code ev_cd574b1e0b51; procedure_pseudo_code ev_a81528f9f91d]*

#### Categories and folders

**U5.** Categories form a tree; each has an id, extension mask, folder, "remember last path", and an optional site list. Built-in masks: Compressed, Documents, Music, Programs, Video; General has no mask. *[D14 D15 D16 | procedure_pseudo_code ev_516eab6c6591; procedure_pseudo_code ev_a81528f9f91d]*

**U6.** Save options: default folder, remember the last one, temporary folder, set the file date from the server. *[D17 D18 | inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_fc99c66ce6b4; procedure_pseudo_code ev_96ce04267edf]*

**U7.** Default auto-start types are 53 extensions (archives, programs, documents, images, audio, video). *[D19 | procedure_pseudo_code ev_306c75b9f490]*

#### Options pages

**U8.** Pages: General, File types, Save to, Downloads, Connection, Proxy, Site logins, Dial-up, Sounds, with dialogs for keys, panels, exceptions, virus check, progress window. *[D60 D61 D63 D66 D67 D68 D71 D72 D74 D75 D76 | search_strings ev_841c3c9fa81f; inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_598d4e5a5844; procedure_pseudo_code ev_fc6fd9cc7037; procedure_pseudo_code ev_96701653fbba]*

**U9.** General: start with Windows (a Run entry), clipboard monitoring, IE monitoring, advanced browser integration, browser list, special keys, context menu items, download panels. *[D55 D61 D62 | procedure_pseudo_code ev_3b19f3c0055d; inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_fdfd78518f6c]*

**U10.** Special keys: two sets of modifiers (prevent and force) with a mouse-button check and "skip web pages, pictures and scripts"; defaults: prevent on with Delete, force off with Insert. *[D63 D64 | procedure_pseudo_code ev_598d4e5a5844; procedure_pseudo_code ev_8101564c7764]*

**U11.** Panels: full or mini, types, minimum sizes, exceptions, "don't capture from web players", "show for protected content", and a selected-links panel with an any, none or list mode. *[D65 | procedure_pseudo_code ev_689a23842b3b]*

**U12.** Downloads page: start dialog, complete dialog, start while the information dialog is open, only-add-to-queue, queue panel, ignore modified time on resume, duplicates (number, overwrite, complete or resume, remembered), a user agent for manual downloads, virus check. *[D68 D69 D70 | inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_ee6808baacde; procedure_pseudo_code ev_dba2dc9a86fb]*

**U13.** Connection: default connections, per-server exceptions, TLS 1.3 switch, download limits, speed limiter (per-file KB/s, always on). *[D37 D38 D71 D78 | inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_5611eea105d0; procedure_pseudo_code ev_df1cb71da307; procedure_pseudo_code ev_90f2264b8c11]*

**U14.** Proxy and logins: the proxy pages and per-site passwords; dial-up; sounds with four events; progress-window tabs. *[D72 D73 D74 D75 D76 D77 | inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_83252d57aaa1; procedure_pseudo_code ev_770349efcc52; procedure_pseudo_code ev_94ae954f052b; procedure_pseudo_code ev_12abe850eb4e]*

**U15.** The options saver stamps one key with the time of the last change; other settings cover tray icon, dark mode, fonts, toolbar style, drop target. *[D79 D80 | procedure_pseudo_code ev_2a63a05f982c; procedure_pseudo_code ev_85a5018dea36; procedure_pseudo_code ev_032642c43739]*

#### Bulk input, grabber

**U16.** Batch: an address with asterisk replaced by numbers or letters, wildcard size, range, login and previews of the first, second and last file. *[D81 | inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_afe7b620921e]*

**U17.** Clipboard: the program watches the clipboard (guarded by a 700 ms timer) and asks for one link or several. *[D83 | read_bytes ev_4a9a339803a8; search_strings ev_db85db68a91b]*

**U18.** Export and import: an ".ef2" format with referer, cookie and user-agent lines, plain text, a remembered folder. *[D84 D85 | procedure_pseudo_code ev_dddae09db55d; procedure_pseudo_code ev_b471ff999314; search_strings ev_05b6c8160bb9]*

**U19.** Grabber: wizard steps (project and template; save and convert links; exploration depth, other sites, path filters, JavaScript; file-type and size filters); settings for parallel pages and downloads (1 to 10), IE cache use, link text as description, advanced page processing; projects, filters and templates are stored in the registry; templates named in the program: all pictures, all video, audio from the start page and one level, everything except pages and images, the start page with pictures, styles and scripts; status texts exploring site, downloading, complete, stopped. *[D88 D89 D90 D92 | inspect_pe_resources ev_0b37ba73395d; procedure_pseudo_code ev_2527df917e52; procedure_pseudo_code ev_407b8177e881; procedure_pseudo_code ev_613a557551ce; search_strings ev_41bdea5adbb2]*

**U20.** A helper process is started with command-line arguments for the grabber. *[D94 | procedure_pseudo_code ev_8fe2d82b9db7; procedure_pseudo_code ev_5eb3d2952520]*

#### Automation

**U21.** Command line: `/d` URL, `/p` path, `/f` name, `/s` start the main queue, `/q` exit after, `/n` silent, `/h` hang up after, `/a` add only; internal switches for boot, setup, update and registration. *[D51 D52 | procedure_pseudo_code ev_eb525fd37881; procedure_pseudo_code ev_d26161aeb129; procedure_pseudo_code ev_f0e63f3e526a]*

**U22.** Single instance: a mutex, the first window found by title, arguments handed over through registry values and a window message with flag bits; `/q` is not forwarded. *[D53 D54 | procedure_pseudo_code ev_0b9c38895c17; read_bytes ev_01d5e90125bd; procedure_pseudo_code ev_371f0114bab1]*

**U23.** COM: one class (ProgID `IDMan.CIDMLinkTransmitter`) with two IUnknown-type interfaces, registered as a local server running as the interactive user. The monitor calls one method with eight strings, a flag word and two variants for a single link, and another with a two-dimensional string array (27 strings per link) for a batch. The caller gets a result code back; a failure other than one specific code shows a "Cannot transfer the download to IDM" text. *[D56 D57 | procedure_pseudo_code ev_7c52566b0857; read_bytes ev_84ef807bb20d; procedure_pseudo_code ev_04ca203a8c8b; procedure_pseudo_code ev_0c60bf15ffdf]*

**U24.** At start the process registers its type library and class object and registers shell, "get all links" and IE integration DLLs. No URL-protocol or shell-open command strings exist. *[D59 D87 | procedure_pseudo_code ev_d6c2f7c58ba5; inspect_pe_resources ev_0b37ba73395d; search_strings ev_c18adea506e1; search_strings ev_95ec662cce33]*

#### Appearance and languages

**U25.** Skins are text files naming bitmaps (normal and 150 % sets); dark mode uses window-composition and theme calls; the manifest declares system DPI awareness only. *[D95 D96 D97 D98 | procedure_pseudo_code ev_75a6a1aca8dc; procedure_pseudo_code ev_2bc952146184; procedure_pseudo_code ev_032642c43739; inspect_pe_resources ev_0b37ba73395d]*

**U26.** Languages are separate files matched by the patterns `idm_*.lng` (program) and `inst_*.lng` (installer) in a Languages folder; one DWORD selects the language. 82 language files ship. *[D99 | procedure_pseudo_code ev_d5cbfb9db43b; procedure_pseudo_code ev_3ee2c2be3dc7; inspect_desktop_application ev_a475d001c76c]*

### Reference data

Every row is Observed; the last column names the items above that carry the evidence.

#### Engine numbers

| Item | Value | Items |
|---|---|---|
| Connection cap / default | 32 / 8 (offered: 1, 2, 4, 8, 16, 24, 32) | E1, E2 |
| Budget divisor | 10,240 remaining bytes per connection | E3 |
| Start and ramp | 2 connections, then doubling about 1 s apart | E4 |
| Limiter effect on ramp | no more batches at 85 % of the limit; 1 connection at 3,072 B/s or less | E5 |
| Minimum chunk / fast link | 11,680 / 116,800 bytes | E6 |
| Split refused below | 23,363 missing bytes | E6 |
| First ordinary split | smaller of the midpoint and start + 10 x (received + 11,680) | E7 |
| Tail-first split | last 23,360 or 11,680 bytes | E7 |
| Absorb threshold | neighbour's connection received fewer than 65 bytes | E8 |
| Stall rule | 2 s idle, or beyond mean + 3 standard deviations | E9 |
| Resume states | 0 unknown, 1 yes, 2 no | E11 |
| Integrity samples | 64 bytes overlap, up to 64 bytes seam, 2,048 bytes start (re-probe +48) | E16 |
| Size tolerance on a 206 | 1 byte | E15 |
| Timeouts | 30 s connect, reply, TLS, idle; 60 s first reply; 300 s idle without resume; 90 s audit | E20 |
| Reconnect back-off | +2 s per disconnect up to 30 s; 5 immediate connect retries for resumed downloads | E21 |
| Progress write | every 2.5 s | E25 |
| Receive size / flush | 11,680 bytes / about every 40 s below 512,000 B/s | E26 |
| Brotli output limit | 16 MiB | E27 |
| Assembly | up to 6 MiB per read; 50 retries 200 ms apart | E28 |
| Disk reserve | size x 1.1 - downloaded | E29 |
| Limiter pause | up to 12 s | E30 |
| Displayed speed | measured x 1.1, clipped to the limit | E31 |
| Quota | 98 % of the MB value, per H hours | E32 |

#### Browser extension numbers

| Item | Value | Items |
|---|---|---|
| WebSocket attempt / probe limit | 1.5 s / 1 s | B3, B6 |
| Reconnect | 5 s x round number, 120 rounds | B7 |
| Content-copy limit | 10 s | B28 |
| URL-to-frame memory | last 30 sub-resource URLs | B35 |
| Panel re-show / element debounce | 500 ms / 200 ms | B37 |
| Top-chrome estimate | 50 to 150 px (220 on Firefox) | B37 |
| MIME table | 103 types to extensions | B14 |
| Modifier bits | Shift 1, Ctrl 2, Alt 4, Insert 8, Delete 16, left button 128 | B11 |

#### Queue and schedule numbers

| Item | Value | Items |
|---|---|---|
| Built-in queues | 1 main, 2 synchronization | Q1 |
| Schedule defaults | 120 min interval, one-time, 1 file (4 for built-in queues), all days, 23:00 to 07:30, switches off | Q3 |
| Day mask | Monday 1, Tuesday 2, Wednesday 4, Thursday 8, Friday 16, Saturday 32, Sunday 64 | Q6 |
| Poll | 30 s, or 10 s after a stop; no second start within 59 s | Q7 |
| Power action | 0 shut down, 16 sleep, 32 hibernate | Q8 |

#### Media numbers

| Item | Value | Items |
|---|---|---|
| Fragment connections | min(maximum, number of fragments), at least 1, one fragment at a time | M11 |
| DASH segments per track | at most 20,000 | M19 |
| Longest segment address | 10,239 characters | M10 |
| Byte-range first request | 2 MiB for one host's links | M4 |
| HLS panel types | TS, MP4, M4V, M4A, AAC, MP3, AC3, EAC3, VTT, IMSC (default TS) | M6 |
| TS packet / sync window | 188 bytes / first 1,024 bytes | M29 |
| Mixer buffers | 6 MB copy, 20,000,000-byte tables, 52,428,800 bytes per DLL input | M31, M36 |

#### Default lists

| List | Contents | Items |
|---|---|---|
| Auto-start types | 3GP 7Z AAC ACE AIF APK ARJ ASF AVI BIN BZ2 EXE GZ GZIP IMG ISO LZH M4A M4V MKV MOV MP3 MP4 MPA MPE MPEG MPG MSI MSU OGG OGV PDF PLJ PPS PPT QT `R0*` `R1*` RA RAR RM RMVB SEA SIT SITX TAR TIF TIFF WAV WMA WMV Z ZIP | U7 |
| Category Compressed | zip rar `r0*` `r1*` arj gz sit sitx sea ace bz2 7z | U5 |
| Category Documents | doc pdf ppt pps docx pptx | U5 |
| Category Music | mp3 wav wma mpa ram ra aac aif m4a tsa | U5 |
| Category Programs | exe msi | U5 |
| Category Video | avi mpg mpe mpeg asf wmv mov qt rm mp4 flv m4v webm ogv ogg mkv ts tsv | U5 |

#### Native capture numbers

| Item | Value | Items |
|---|---|---|
| Host buffers (from / to the browser) | start at 1 MiB / 64 KiB, grow on demand, no limit | N3 |
| Pipe | 255 instances, 4 KiB out / 128 KiB in, 60 s default time-out | N6 |
| Virtual address / port | 0.1.0.1 (and 127.0.0.1) / 1001; the real port is system-chosen | N6, N7, N25 |
| Body accepted by `POST /client/<id>` | 4 MiB | N7 |
| Pending verdict | 45 s for classes 1 to 3, 5 s for class 4 and up | N12 |
| Duplicate memory | 5 s | N12 |
| Verdicts | 0 nothing, 1 leave, 2 media panel, 3 taken, 6 keep watching, -1 pending | N12 |
| Request classes | 1 before headers, 2 at headers, 3 forced, 4 media, 5 content manifest, 6 redirect, 7 mark only | N10 |
| Overlay guard | more than 20 wake-ups per second for 6 s | N5 |
| Panel timer | 500 ms | N29 |
| Batch | 27 strings per link, ten used by the capture path | N15 |
| Key-state bits | Shift 1, Ctrl 2, Alt 4, Insert 8, Delete 16, "=" 32, left button 128 | N28 |
| Capability bits | driver events still handled: HTTP 1, FTP 2, RTMP 4 | N27 |

#### Monitor default lists (N33)

The lists feed the settings message of N9 (item numbers in parentheses); how the extension uses each list is in B41.

| List | Entries | Contents |
|---|---|---|
| Capture extensions (settings item 1) | 55 | 3GP 7Z `A0*` `A1*` AAC ACE AIF APK ARJ ASF AVI BIN BZ2 EXE FLAC GZ GZIP IMG ISO LZH M4A M4V MKV MOV MP3 MP4 MPA MPE MPEG MPG MSI MSU OGG OGV PDF PLJ PPS PPT QT `R0*` `R1*` RA RAR RM SEA SIT SITX TAR TIF TIFF WAV WMA WMV Z ZIP |
| Page-resource types (item 2, not captured from object or image elements) | 13 | CSS JS JSON CRL OCSP APNG GIF ICO JPEG JPG PNG SVG WEBP |
| Media-panel types (item 3) | 25 | 3GP ASF AVI F4V FLV M4A M4V MKV MOV MP3 MP4 MPEG MPG OGG OGV QT RA RM TS TSA TSV WAV WEBM WMA WMV |
| Compressed types (item 4, ignored for sub-resources) | 8 | JSON GZ Z BZ2 BIN ZIP GZIP LZH |
| Generic MIME types (item 10, not trusted) | 7 | application/download, application/force-download, application/x-msdownload, application/octet-stream, binary/octet-stream, text/plain, text/html |
| Excluded user agents and plug-ins | 13 | CAB CLASS SWF XAP `NSPlayer/*` `Windows-Media-Player/*` `RMA/*` `SlingMediaClient/*` `DivXWebPlayer/*` `DivXPlusWebPlayer/*` DivX `veoh-*` `*Player` |
| Page data list (item 20) | 13 | TXT HTM HTML CSS JS APNG GIF ICO JPEG JPG PNG SVG WEBP |
| Browsers, excluded processes, proxy and antivirus processes | 60, 46, 31 | process names, listed in the detailed notes (`B2`) |

## Inferred

Each item states the reasoning that connects it to Observed items. None of it was run.

### Engine

**I1.** Connections grow 1, 2, 4, 8, 16, 32 with about one second between steps, and the effective number is the smallest of the user's number, remaining bytes / 10 KiB and 32 - because of E2, E3, E4.

**I2.** Segmentation is dynamic halving: every new or finished connection takes the second half of whichever chunk has most left, down to about 23 KB, below which it races or absorbs the neighbour - because of E6, E8.

**I3.** There is no connection reuse between segments: each new range pays TCP and TLS setup, and since ranges are open-ended a dropped socket leaves the server still sending - because of E8, E12, E39.

**I4.** The integrity model is content comparison plus length and type; Last-Modified is advisory, and an ETag only excuses a smaller total - because of E13, E14, E15, E16.

**I5.** A file that changed on the server behind a URL with a query string continues without any question as long as size and type agree - because of E14.

**I6.** After a crash the loss is limited to unwritten operating-system buffers (up to about 40 s on slow links, unflushed on fast ones); chunk boundaries survive because they are written at split time - because of E24, E26.

**I7.** Assembly writes roughly (n-1)/n of the file twice, and the extra space needed at one moment is the largest remaining chunk - because of E28.

**I8.** The limiter is a sleep per thread against one shared number, not a shared token bucket, so it is bursty and unfair between downloads - because of E30.

**I9.** HTTPS downloads accept **any** server certificate and the user cannot override it, because there is no check to override - because of E36 (manual-validation flag, no verification function name found). A permitted runtime test would settle it.

**I10.** The byte quota is enforced by the main window withholding the "continue" answer to the 2.5 s report - because of E31, E32.

**I11.** Duplicate names receive a numeric suffix before the extension when that choice is configured - because of E41.

### Browser extension

**I12.** The loopback WebSocket is the preferred transport and native messaging the fallback, because the order is fixed and both loopback features hang on the same port - because of B3, B6. The WebSocket address is a **virtual endpoint**: the driver redirects 0.1.0.1:1001 (and keeps 127.0.0.1:1001 for itself) to the monitor's real, system-chosen port - because of N6, N24, N25. Without the driver the monitor's port is unknown to the extension, so the native host is the only working route.

**I13.** The synchronous channel exists because a Chromium blocking handler must decide at once, whereas Firefox can hold the request - because of B6.

**I14.** On Chromium without the synchronous channel a capture is fire-and-forget: if the app refuses, crashes or shows nothing, the user loses the download silently - because of B25.

**I15.** A capture decided before headers makes the server see two requests and can burn a one-time link - because of B20, B25.

**I16.** Plain http at the URL stage is normally left to the network monitor and its driver, which see clear-text HTTP, FTP and RTMP; the extension waits for headers - because of B13, N24, N26. HTTPS content is invisible to the driver, so HTTPS captures come from the extension alone - because of N24, N26.

**I17.** Media can also be found outside the extension, which then serves only as a locator for the panel - because of B35.

**I18.** Quality menus, labels, merging and subtitle choice are entirely the app's work - because of B28, B33, M1.

**I19.** Capture as built cannot be kept in a store-installed Manifest V3 extension: cancel and redirect decisions, the synchronous verdict and FTP handling all need blocking requests. What remains is non-blocking observation plus the downloads API - because of B10, B19, B43.

**I20.** Site adapters can be repaired by the app without a store release, except for changes in code-level flow - because of B29.

**I21.** A page can forge the hook messages, the correlation marker can leak when listeners are gone, and a strict page content-security policy disables the hook - because of B8, B30, B31.

**I22.** When the driver is not active, any local process that listens on 127.0.0.1:1001 first can impersonate the app and receive cookies, headers and bodies, because the extension tries that address first, checks nothing, and the real monitor then uses another port - because of B3, B4, N6, N25. The driver is off by default - because of N33.

**I23.** A hung app blocks browser requests (Chromium while the blocking call is open, Firefox while the promise is open), and in full-capture mode a lost reply leaves a browser download paused - because of B6, B19.

**I24.** Cookies will be wrong or missing for containers, private windows and partitioned cookies whenever headers are not available - because of B20, B21.

**I25.** After about ten hours without the app, integration stays off until the browser restarts - because of B7.

**I26.** Panel placement goes wrong with vertical tabs, side panels, docked developer tools and mixed-DPI screens - because of B37.

**I27.** Force keys pressed while focus is in the address bar, a PDF viewer or before the content script loads are missed - because of B11.

### Media

**I28.** Quality is chosen before IDMan starts: the HLS code consumes a segment list and DASH receives a selected id, so the panel module makes the choice - because of M1, M10, M21.

**I29.** A live or sliding playlist is not refreshed: the list is parsed once per session start and neither media sequence nor end flag is used, so only the segments listed at that moment are downloaded - because of M9, M10.

**I30.** The missing `#` in the end-of-list test means a standard end line never sets the end flag; in IDMan this has no visible effect because the flag is unused - because of M9, M10.

**I31.** Every conversion is a remux, never a re-encode - because of M31, M34, M35.

**I32.** The output container is fixed by the inputs (MP4 when both are MP4, Matroska when one is WebM, TS for TS) and no setting can change it - because of M27, M28, M33.

**I33.** Multi-period presentations (for example with inserted advertisements) yield only the first period, and open-ended timelines yield no segments - because of M19.

**I34.** DASH audio is the last representation of the first audio set by position, with no language or role choice - because of M18, M20.

**I35.** A video plus audio pair can use up to twice the configured number of connections, because the two parts are separate sessions - because of M3, M11.

**I36.** Fragmented MP4 must be rewritten before Matroska mixing, because the mixing library cannot read it - because of M27, M35.

**I37.** Protected streams are handled by coarse refusal (any key line, any protection element), with one general message. The code read contains no step that tries to work around protection, but that is a bounded reading, not a proof - because of M25, M26.

### Queues, interface, automation

**I38.** Scheduled starts work only while the program runs, because the checks use its own timer and there is no Task Scheduler use; a start is missed if the program is closed or suspended during the exact start minute and nothing catches up - because of Q7, Q9.

**I39.** The registry copy of the main queue is a compatibility mirror, because both forms exist for queue 1 and only files exist for other queues - because of Q2.

**I40.** The "General" category receives everything that matches no other mask, because it is the only built-in category without extensions - because of U5.

**I41.** Two simultaneous command-line starts can overwrite each other's arguments, because they are passed through shared registry values and one window message - because of U22.

**I42.** COM callers cannot learn what happened to a link, because no method returns an id or a status - because of U23.

**I43.** The method and parameter names of the COM interface (SendLinkToIDM, SendLinkToIDM2, SendLinksArray) come from the shipped type library, which REA did not parse; they are consistent with the call shapes in U23 - because of U23.

### Native capture

**I44.** The monitor normally lives inside Explorer through the overlay class; the integrator program is the fallback and, on 32-bit Windows, IDMan itself - because of N5.

**I45.** A capability value in the hello lets the driver still handle HTTP, FTP and RTMP of a process that has an extension (Chrome, Firefox) or only RTMP (Opera, Yandex) - because of B4, N8, N27.

**I46.** A refused capture is told to the browser only when the extension waits for an answer (reply wanted, or the synchronous HTTP form) - because of N14, N15, B25. Otherwise the browser is not told.

**I47.** A user pressing Cancel in an IDMan dialog is not reported to the monitor or the extension, because the hand-off is an asynchronous post and the caller already has its result; only the synchronous option bit could carry it - because of N18.

**I48.** The button window hands its choice to IDMan itself, so its elevation warnings concern the browser running at a higher level than IDMan - because of N29.

**I49.** The elevated file agent is a COM object in DllHost for protected file work and a few machine settings - because of N31.

**I50.** The cookie client library gives IDMan current browser cookies on demand - because of N17, N2.

**I51.** The same request can arrive from the driver and the extension; a 5-second memory of request fingerprints removes the duplicate - because of N12, N27.

**I52.** The COM starter exists to start a component at medium integrity from an elevated installer, so that IDMan does not run elevated - because of N31 and the program's name (`MediumILStart.exe`).

**I53.** The send-side address rewriting is the Vista path of the redirect, because only the Vista layers need it - because of N24, N25.

**I54.** The protocol-kind mask in the hello lets an extension that observes media itself avoid duplicates from the driver - because of N8, N27.

**I55.** A monitor that is not running leaves only IDMan's own start path: the host starts IDMan and exits, so the browser's message that caused the launch is lost - because of N4.

## Unknown

What could not be determined, and what evidence would settle it. Nothing here should be treated as known.

### Engine

**K1.** Retry policy of a whole download (how many automatic attempts, delay, which codes are fatal): E45 and Q4 show only fragments of it. Settled by the main window's "download finished" handler and the queue file loader.

**K2.** What sets the session flags behind the 4/8 connection cap and the alternative step table (E3, E4). Settled by the writers of those two fields.

**K3.** Whether several downloads share one speed limit or each gets all of it (E30). Settled by the writers of the process-wide rate.

**K4.** Whether the byte quota is a rolling or a fixed window (E32). Settled by the handler of the report message.

**K5.** The redirect limit; the seam length for each chunk (E16); the special host list tested before one retry. Settled by the rest of those routines.

**K6.** Whether the final file's date is set from Last-Modified (an option exists, U6, but its caller was not found). Settled by the references to the file-time import.

**K7.** Most of the FTP data path and the MMS and RTMP classes (E33). Settled by reading those routines, which were not opened in full.

**K8.** Which browsers' cookie stores feed the refresh ladder (E19); cookie-database strings exist but their readers were not read in detail. Settled by those two readers.

**K9.** Real behaviour of HTTPS validation (E36, I9). Settled by a permitted runtime test against a server with a wrong certificate.

**K10.** The exact text and default button of the Yes/No boxes (E17). Settled by the language data loaded at run time.

### Browser extension

**K11.** The difference between rule letters V, A and C and the unused letter R in address rules (B13). Settled by the app's rule editor or defaults.

**K12.** Site classes 5 and 6 and which sites use the generic variant (B29). Settled by the app's adapter data.

**K13.** Who reads the response header that marks hooked content (B31); no shipped script does. Settled by older packages (not extracted) or the app.

**K14.** How the current store versions differ from the packages shipped with 6.42.35.2, and whether they are Manifest V3. Settled by analysing the current store packages.

**K15.** On-screen accuracy, flicker and latency of the panel, and the latency of the synchronous verdict. Settled by a permitted runtime observation.

**K16.** REA could not complete a semantic pass on `background.js` (resource limit); claims about it rest on reading the REA-extracted, hash-verified file. Settled by a re-run with a larger budget.

### Media

**K17.** How the panel picks the audio rendition for an HLS pair and shows languages or subtitles (M6, M7). Settled by the producer of the pair link in the panel module.

**K18.** Panel item identity and lifetime (M24): the key used to find an existing item and when it expires. Settled by the panel record functions and timers of the network-monitor library, which were not read.

**K19.** The registry name of the "panel for protected content" option (M25); the session type that marks a live stream, and what the restart mode does (M16). Settled by the options-page code and the session types' result functions.

**K20.** How many segments a template manifest without a timeline yields for a dynamic presentation, and whether a manifest is ever reloaded (M19). Settled by the parser's segment builder and a permitted runtime capture.

**K21.** What IDMan does when a signed media address expires, the byte-range file details, segment retry count and delay (M15, M13), and which setting, if any, limits the total connections of a video plus audio pair (I35). Settled by the users of the expired-address texts, the byte-range reader and the connection-limit code.

**K22.** Real behaviour of the mixers on real files: duration, seeking, sync (M27, M28, M31). Settled by a permitted runtime test.

**K23.** Whether other binaries call the seven unnamed operations of the mixing library, and what `idmvs.dll` does (M34). Settled by a string search in the remaining DLLs and by opening that library.

### Queues, interface, automation

**K24.** Where "start on program start-up" (Q10) is consumed, and whether retry counters persist across restarts (Q4). Settled by the start-up reader of the schedule record and the queue-file loader.

**K25.** The exact set of download statuses and their texts; the matching order of categories (extension, site list, General) (U5). Settled by the status formatting code and the code that picks a category for a new address.

**K26.** Which registry values hold the site and address exception lists and the browser check boxes of the General page (U9, U12). Settled by the save code of those option pages.

**K27.** Whether the TLS 1.3 switch is stored and where (U13). Settled by the save path of the Connection page.

**K28.** The full layout of the `.ef2` export and the text import rules (U18). Settled by the reader and writer of that format.

**K29.** What the grabber helper does with its arguments (rendering engine, page access) (U20). Settled by the helper's imports, resources and code.

**K30.** The full meaning of the COM calls' option word, data argument and two extra arguments (U23; some option bits are known, N18). Settled by the server-side method bodies.

**K31.** Whether other programs can drive IDM by numeric window messages (U22 only shows named ones). Settled by the message map of the main window.

**K32.** A limit of 1,000 files per batch is stated in a shipped language text; the code check was not found (U16). Settled by the batch dialog's code.

**K33.** Layout direction handling, language fallback order (U26), and default states of most check boxes when a value is missing (U8). Settled by the language loader and the option pages' default handling.

### General

**K34.** Nothing was executed. Speed, stability, memory use and timing under real load were not measured, and behaviour is described only as far as static code shows it. Settled only by a permitted runtime test, which the method excluded.

**K35.** Licence and registration logic, update-server integrity checks and anti-tamper code were out of scope and were not examined. No settling step is planned.

### Native capture

**K36.** What verdict a request gets when its 45 s or 5 s deadline passes (N12). Settled by the expiry routine called from the event loop.

**K37.** The allowed-origin values of the WebSocket front end and the literal compared in the hello (N7, N8), which are stored obfuscated; the shipped extension ids are the likely values. Settled by the de-obfuscated bytes.

**K38.** The remaining bits of the fifth hello number, capability bit 0x400, and how far the work-arounds keyed to the second hello number reach (N8). Settled by the monitor's client-family code and by the function that receives the second number.

**K39.** Which class the COM starter creates, and the interface of the Internet Explorer broker (N31). Settled by the stored identifier bytes and the type library.

**K40.** The contents of the packed file-type data files (N32). The exclusion text file holds 89 patterns by direct count; REA did not parse it. Settled by the decoders in the file-type library and the broker.

**K41.** The real default security of the pipe and of the loopback port in use at run time (N6); the ninth number of the type 12 question and the priority value of its answer (N16). Settled by a permitted runtime observation.

**K42.** Differences of the ARM64 driver and of the 64-bit monitor: message behaviour was read on the 32-bit file, whose function layout differs from the 64-bit one (N5, N23). Also the drivers' start type and service dependency: the shipped INF text states them (automatic, depending on the Base Filtering Engine, and system start for the older driver), but REA did not parse INF files. Settled by reading those files with their own tools.

**K43.** Whether Explorer actually loads the overlay class on a given machine, where icon-overlay slots are limited (N5). Settled by a permitted runtime check.

**K44.** The internal logic of the older TDI driver (only its imports were read) (N23). Settled by a design-level look at that file.

**K45.** The conditions of the first refusal exit in IDMan's receiver, and what the main window's answer to the synchronous message means (N18). Settled by the test before that exit and by disassembling the message handler, which REA did not turn into a procedure.

**K46.** Which registry hive the file library changes for the Chrome policy, and who calls it (N31). Settled by the calling code.

**K47.** What happens when the mutex exists but the monitor no longer answers (N4). Settled by a permitted runtime test of the host's error path.

**K48.** The meaning of three small registry values (`Order639`, `AFD`, `QAUWA`) and what a 23-hour branch in the timer handler triggers. Settled by the list and tree code and by that branch's command handler.

**K49.** The dialog bindings of the advanced-integration option and of the browser list (U9). Settled by the browser-integration settings code, which the interface notes did not cover.

## Openings

Observable limits that an improved, original product could address. **Derived, not evidence**: each line cites the Observed or Inferred items it comes from, and the direction after the arrow is an option for the next step, not a decision.

### Engine

**W1.** No connection reuse between segments and open-ended ranges, so every split pays a handshake and the server keeps sending into a closing socket (E8, E12, I3) -> bounded ranges on pooled keep-alive connections, HTTP/2 or HTTP/3 multiplexing.

**W2.** HTTP/1.1 only, and legacy FTP without FTPS or EPSV (E33, P5) -> HTTP/2, HTTP/3, FTPS, and optionally WebDAV or SFTP.

**W3.** No `If-Range` and no ETag test on the first connection; a changed file behind a query string continues silently (E13, E14, E15, I5) -> conditional ranges with strong validators and a clear "file changed" policy.

**W4.** Verification is 64 bytes per chunk and a 2 KB start sample; no checksum support (E16, E43, P5) -> full-file or per-chunk hashes, checksum files, signed manifests.

**W5.** 429 and 503 are one generic error, `Retry-After` is ignored, retries use fixed steps without jitter (E21, E22) -> per-host concurrency that adapts, back-off with jitter, honouring server hints.

**W6.** One thread and one `select()` loop per download with small synchronous writes, then an assembly pass that re-copies almost the whole file (E1, E26, E28, I7) -> asynchronous I/O, one preallocated sparse file, positioned writes, no assembly step.

**W7.** The TLS ladder reaches SSL 3.0 and no certificate validation was found (E35, E36, I9) -> modern TLS only, system trust validation on by default, an explicit per-download exception.

**W8.** State lives in many registry values and 16-byte records, with progress inferred from file lengths (E23, E24, E25) -> one crash-safe store with a version, portable between machines.

**W9.** The limiter sleeps the whole thread, pauses up to 12 s, and the speed shown is inflated by 10 % (E30, E31, I8) -> one token bucket shared by all downloads, with per-queue, per-host and time-of-day rules and honest numbers.

**W10.** Yes/No prompts interrupt unattended downloads in several paths (E17) -> policies (resume, restart, ask) with a log of what was decided.

**W11.** The virus scanner's result is ignored and the wait is unlimited; no mark-of-the-web was found (E42, E43) -> a security check whose result matters, quarantine, and provenance marking.

**W12.** The process is 32-bit, hard-caps 32 connections, and carries hard-coded host exceptions (P1, E1, E2, E10) -> a 64-bit and ARM64 build with rules as data.

### Browser capture

**W13.** The extension is Manifest V2 only, with blocking requests and a persistent background page (B1, B43, I19) -> a Manifest V3 design around the downloads API and observation.

**W14.** Optimistic cancel on Chromium: no acknowledgement and no hand-back when the app declines or fails (B25, I14) -> never cancel before the app confirms, always hand back on failure.

**W15.** Two server hits for early captures, unsafe for one-time links (B25, I15) -> prefer replay only when safe, and detect one-time links.

**W16.** The loopback transport has no peer verification, and cookies, headers, bodies and proxy credentials cross it (B3, B4, B20, B22, I22) -> an authenticated channel with a per-install secret and the minimum data.

**W17.** The synchronous verdict and the held request have no time limit, and full-capture mode can strand paused downloads (B6, B19, I23) -> deadlines everywhere, with fallback to the browser.

**W18.** Cookies ignore containers, private stores and partitions (B21, I24) -> store id and partition key with every cookie request.

**W19.** The decision is "type is in a list", with no size, duration, gesture or page-role signal (B14, B15) -> configurable rules per site with user feedback.

**W20.** The page hook is forgeable, text-only, and blocked by strict content-security policies; the correlation marker can leak (B30, B31, I21) -> a main-world script at document start with a nonce, no private header.

**W21.** The panel is a native window placed from estimated geometry (B34, B37, I26) -> an in-page element in a shadow root, or a browser side panel, accessible and theme-aware.

**W22.** The three browser builds have different protocol numbers, revisions and features (B2) -> one shared codebase and one protocol version.

**W23.** POST with files is never captured; multipart is rebuilt from names and values only; names with semicolons or non-UTF-8 charsets are lost (B17, B18) -> lossless replay or a clear "cannot replay" message.

**W24.** Open tabs with video are reloaded once automatically (B44) -> inject without reloading.

**W25.** After about ten hours without the app nothing reconnects until the browser restarts; settings live in memory only (B7, B41, I25) -> cached settings and an event-driven reconnect.

**W26.** The consent page is active only in Firefox and does not gate capture there (B42) -> one consent model in every browser.

**W27.** Site adapters rely on page structure and a compiled-in class list (B29) -> rules as data with tests and an update channel.

### Media

**W28.** Live HLS is a snapshot: no playlist refresh, no media sequence (M9, M10, I29) -> a live recorder with refresh, gap handling and time-shift.

**W29.** DASH keeps only the first period, drops open-ended timelines and caps a track at 20,000 segments (M19, I33) -> full multi-period support.

**W30.** DASH audio is chosen by position, with no language, role, channel or subtitle data in the panel (M18, M20, M22, I34) -> audio and subtitle selection in the interface.

**W31.** IDMan's HLS parser ignores alternate audio groups and discontinuities, and a segment address of 10,240 characters or more is dropped silently (M8, M10) -> complete playlist support and explicit errors.

**W32.** A failed fragment always restarts, large fragments are never split, and the last one can be accepted short (M11, M13) -> split within fragments where the server allows, verify the end of every fragment.

**W33.** Fragment state is up to four registry values per fragment (M14) -> one journal file.

**W34.** MP4 output is not interleaved and ends with `moov`; no chapters, tags or subtitles (M31, M36) -> interleaved, streamable output with metadata and subtitles.

**W35.** The container is fixed by the inputs and cannot be chosen; a mismatch can end in two files (M28, M33, I32) -> container choice, audio extraction, and a defined fallback.

**W36.** HEVC, AC-3, VP9 and Opus are missing or unmapped in the TS and Matroska tables (M35) -> current codec tables.

**W37.** Labels name only AV1, show the frame rate only outside 24 to 30, and omit HDR and other codecs (M22, M23) -> codec, HDR, frame rate, size and language labels.

**W38.** Large fixed buffers in a 32-bit process (M31, M36) -> streaming mixers with bounded memory.

**W39.** Protected streams end in a general message (M25, M26) -> the same refusal, explained per stream, with no bypass.

**W40.** Progress is a synchronous window message from the worker (M32) -> asynchronous progress events.

### Queues, interface, automation

**W41.** The schedule is an equality test on the minute, polled every 30 s, works only while the program runs and never catches up (Q7, I38) -> operating-system scheduling with catch-up and time windows.

**W42.** Queue data is split between a text file, a binary file and a registry mirror, without a version or checksum (Q2, I39) -> one versioned store.

**W43.** The single-instance hand-off uses shared registry values and one window message, so two starts can overwrite each other (U22, I41) -> a queue or pipe with request ids.

**W44.** COM methods return only a success code, so callers cannot follow a download (U23, I42) -> a local API with ids, events and a JSON command line.

**W45.** Category, duplicate, extension and site rules are separate values in different formats, and credentials sit beside ordinary settings (U4, U5, U8, U12, U14) -> one rule model and one encrypted credential store.

**W46.** System-DPI awareness only, bitmap skins in normal and 150 % sets, and accessibility limited to the framework's defaults (U25, P6) -> per-monitor DPI, vector icons, screen-reader support and keyboard use throughout.

**W47.** The grabber stores projects in many registry keys and runs a separate helper (U19, U20) -> one project file and an in-process crawler.

**W48.** Options are a long set of dialog pages (U8, U9, U12, U13) -> one searchable settings surface with presets.

**W49.** No names for Metalink, BitTorrent, cloud storage, remote control or a web interface were found (P5) -> candidate new features, each a separate decision.

### Native capture

**W50.** The capture brain runs inside Explorer through a shell-overlay class with a limited number of slots; a crash or unload there stops capture for the whole desktop (N5) -> a separate, restartable service process with a health check.

**W51.** When the monitor is missing the native host starts IDMan and exits without relaying, and every error ends with exit code 0 and no message (N4) -> a host that waits, reports why, and retries.

**W52.** The pipe and the loopback server use default security and check no peer; any process of the session can connect and read the settings push (N6, N7, N9) -> authenticated local transport with per-install secrets and least privilege.

**W53.** The HTTP side paths answer with an open cross-origin header and need only a small integer id (N7) -> no HTTP side channel, or unguessable tokens and origin checks.

**W54.** Messages are positional text inside JSON strings with version thresholds, and the host sets no size limit (N3, N8) -> a versioned, documented schema with size limits.

**W55.** The driver sees only clear-text HTTP, FTP and RTMP and its device is open to every authenticated user (N23, N24, N26) -> no driver at all if possible, or a narrower access control.

**W56.** Global low-level input hooks run for every key and click of the desktop inside Explorer (N28) -> in-app or extension-side shortcuts only.

**W57.** A pending verdict can take up to 45 s, and a refused or failed capture often leaves the browser waiting or without a download (N12, N14, I46, I47) -> short deadlines and an explicit hand-back.

**W58.** Browser, site, process and antivirus lists are compiled in and dated (N11, N22, N33) -> data files with an update channel.

**W59.** A Manifest V2 extension is kept alive by writing a Chrome policy value, which stops working once the browser removes it (N20) -> a Manifest V3 extension.

**W60.** Settings reload on any change of one registry value that any process of the user can write (N21) -> a typed settings service with validation.

**W61.** The elevated surface is wide: a file agent with copy, move and delete rights, an IE elevation policy, drivers (N31) -> no elevated agent, or a tiny one with narrow commands.

**W62.** ARM64 has no integrator path and a separate driver build (N5, N23) -> one code base for x64 and ARM64.

**W63.** The panel is a topmost child window of another program's window and is found through process-title lookups (N29, N30) -> an in-page or browser-side panel.

**W64.** Failures are hard to see: exit code 0 on host errors, verdicts dropped without a reply, one fixed error box for most hand-off failures (N4, N14, N15) -> structured logs, a status page and visible errors.

**W65.** Parts for browsers and drivers that are no longer in use still ship beside the current ones (N34) -> a smaller install that carries only current integrations.

## Boundaries for anything built from this document

- **Build from behaviour, not from code.** No decompiled code is in this document and none may be read while building. The vendor's names, product and file names, extension ids, the native host id, COM identifiers, icons, sounds, toolbar skins, dialog texts and site adapter data are not carried over; the successor has its own identity, protocol and assets.
- **Protected content stays refused.** The target refuses encrypted HLS and protected DASH. A successor keeps that refusal and adds no way around it.
- **Licence-related code was not examined** and is not described here.
- **The system-level pieces are design choices, not inheritance.** Kernel drivers, low-level input hooks and native windows drawn over other programs are described only so the next step can decide whether to avoid them.
