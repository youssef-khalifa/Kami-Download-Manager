# Download engine (IDMan.exe) findings

Target: IDMan.exe 6.42.35.2, 32-bit MFC, image base 0x400000 (.text 0x401000-0x67b000, .rdata 0x67b000-0x757000, .data 0x757000-0x769000). All evidence comes from the REA 6.10.1 MAIN session (Ghidra 12.2, static analysis only; nothing was executed). "Session+0x…", "conn+0x…", "URL+0x…" are byte offsets inside the C++ objects whose class names appear in the program's own debug strings (ChunksList, Connection, HTTPConnection, HTTPSession, Session, SessionManager, URL). "No-prompt flag" below means Session+0x148: every Yes/No question found in the engine is skipped when it is set.

## Evidence index

| evidence_id | tool | what it covers |
|---|---|---|
| ev_1d853de50397b0, ev_ec5be585bc486 | binary_overview, list_segments | whole-binary counts, section ranges |
| ev_0237fbecc5fc4, ev_ab9dfa96c25be, ev_edd8691cc327e | search_strings | range / class-method / HTTP header strings |
| ev_a178499c611dd, ev_2487c40a45bb5, ev_fda02c24476e9, ev_4e009ad131f5c, ev_c7f453fa83a09, ev_cf01f954cdd5a, ev_7cf63b2534157 | read_bytes | engine string pool 0x6b0000-0x6be000 (8 KiB each) |
| ev_694018be3bfd9, ev_853d09d72be49, ev_7970ac6910d30, ev_caa9aaedd6084, ev_cf7700b37fbd3, ev_739decb94a731, ev_b187d60db086a | find_xrefs_to_name | vtables of HTTPConnection, Session, HTTPSession, FTPSession, FTPConnection, Connection, ProxyConnection |
| ev_37d880090f9c1, ev_d7b4872cf2779, ev_506eeb2d86b55 | procedure_pseudo_code | 0x593e60 HTTPSession::InitSession, 0x5b8d80 Session constructor, 0x595100 |
| ev_7240dc29f0b39, ev_1d277f453bd6c | procedure_pseudo_code, procedure_callers | 0x5b8000 CalcMaxConnections and its eight callers |
| ev_634abe6a9ee5d, ev_df1cb71da307d, ev_0bb4df4094db1, ev_e86b2b43c58c4 | procedure_pseudo_code, xrefs, procedure_callers | 0x4fe720 loader of the connection-count settings, 0x4fdd80 their writer (caller 0x51a560) |
| ev_cb939051debe5, ev_7be1c85b65f05, ev_73bdcffccb56f, ev_e539014ac301b, ev_3c47e6d6d5502 | procedure_pseudo_code, procedure_callers | 0x4fe4f0 per-host lookup, 0x5b7f70 setter, 0x5b8690 the only caller of both |
| ev_562ec7af31994, ev_8a5ecb1aae7c6 | procedure_pseudo_code | 0x5947b0 TryStartNewOptionalConnections, 0x594f50 minimum chunk and "more work exists" |
| ev_8a3ba6ec862f9, ev_bad813006bc13, ev_0a5d6fad572ee, ev_20798975da854 | procedure_pseudo_code | 0x558b10 FindMaxFreeChunk, 0x559e70 NeedNewConnection, 0x55f410 Insert, 0x55e900 InitFirst |
| ev_87f892c70f1d7, ev_a95dcbf08cd96, ev_7573d9cdf5503, ev_be4e4290f2a74, ev_86d9893ea0fc5 | procedure_pseudo_code | 0x5589a0 ZIP directory placement, 0x582200 post-connect assignment, 0x594da0 GetSlowestConnection, 0x57adc0 / 0x57ae00 thresholds |
| ev_d2211b6553109, ev_446d24fabba2c, ev_3e2c57fbfb60e, ev_ff6fb41e667fa, ev_5fba9ca7a8d42 | procedure_pseudo_code | 0x563640 AddAlternative, 0x55d9b0 ApplyAlternative, 0x55e310 CheckAlternative, 0x582b10 SetCompleted, 0x565430 JoinWithNext |
| ev_09cf60844aee8, ev_6554195149d85, ev_5659882fbe259 | procedure_pseudo_code | 0x597c90 receive loop, 0x58de00 HandleStatus, 0x5843d0 AuditForRestart |
| ev_700d83db6b0df, ev_d047c5d661970 | procedure_pseudo_code | 0x599cd0 HTTPSession::getFile, 0x5908f0 HTTPConnection::GetInfo |
| ev_d958261ad35af, ev_6e8891f676897, ev_86db70ed7e505, ev_0a3d3bbca240c | xrefs | restart / already downloaded / from beginning / no-restart messages, all inside 0x599cd0 |
| ev_f198ed4a749bb, ev_e458f6036c7e8, ev_5624f58b7beaf, ev_5176c1cbc1b6e, ev_b86a399331b73 | procedure_pseudo_code | 0x582430 restart on timeout, 0x5813a0 Disconnect, 0x594d10 one-connection fallback, 0x594b60 seam mismatch, 0x595030 cannot-resume prompt |
| ev_384b98b4dd02f, ev_d43da18c6a451, ev_feca9916ea1f2, ev_f27c99d803223, ev_d3f2dc3e36a4c | procedure_pseudo_code | 0x569500 ProcessRecv, 0x568310 seam check, 0x565d80 / 0x565c20 overlap check, 0x565ef0 start-of-file check |
| ev_9faa1580c06f7, ev_89422844d4fea, ev_6d80e980ab51b, ev_9df4e48f411b3, ev_2722e1ba0ed6b | xrefs | the five check-failed messages resolve to 0x565ef0, 0x565d80, 0x568310 |
| ev_c88c1b19171e2, ev_416f10daa0044 | procedure_pseudo_code, xrefs | 0x57f820 data-corruption message, registry value nShMsgCrData |
| ev_d9ab29b4e00ec, ev_83b82ce1d6ad5, ev_0caf3e6df8ae4 | procedure_pseudo_code, read_function_instructions | 0x583110 GetRetrRangeReply, 0x58ab90 ProcessHeader |
| ev_13e6014bc91fb, ev_7072fa011d6b5, ev_cc25b99ad053b, ev_ce1b71af254a4, ev_821d3001c0144, ev_7632b0bec05b2 | procedure_pseudo_code | 0x589790 SendGet, 0x57f000 GetTempEndPos, 0x5d3870 needER setter, 0x587f40 ProcessState, 0x582790 RestartOnNLM, 0x5b7fb0 set resume capability |
| ev_8b45bc7462b47, ev_7597286eaf4ae, ev_7d60c936a8ffd | procedure_pseudo_code, xrefs, search_strings | 0x57ff30 OnNewLastModified, value bIgnMTCh, the "changed on the server" messages |
| ev_ce5ce87763ae3 | procedure_pseudo_code | 0x595240 "is this reply still the same file" |
| ev_5752cc501e483, ev_2e60d279cd0c7, ev_87238587ec470, ev_c9172449a5d85 | procedure_pseudo_code | link refresh ladder 0x5973e0, 0x596480, 0x5cd320, 0x5cbfa0 |
| ev_00ffb34d74fba, ev_12cfd11869461, ev_30a77e05ee42f, ev_f9f1b1b20a577 | procedure_pseudo_code | 0x55d190 InsertFromReg, 0x561020 and 0x561db0 rebuild before resume, 0x5d6a80 URL::SaveToReg |
| ev_9b9225ae7fbbc, ev_433dc457f6e53, ev_b7764d0238d89 | procedure_pseudo_code | 0x55fec0 JoinFile, 0x55cb10 AppendFile, 0x559f40 free-space test |
| ev_d7dd210e1fc83, ev_5b75410008bfe | procedure_pseudo_code, read_function_instructions | 0x5b9510 set_fileSize and its disk-space arithmetic |
| ev_7ea91c35998e5, ev_1a48a5bee85af, ev_45a93e1e69105, ev_1258c62b633c0, ev_9e8dd2366f284, ev_0c894c25de0bd | procedure_pseudo_code | I/O layer 0x56f120, 0x56ed50, 0x568190, 0x559de0, 0x56f370, 0x558590 |
| ev_2a8cbc896b467, ev_6dbb5a632e926, ev_9294d16fa1598, ev_59b3e254c8f34, ev_23d485005af93, ev_49d8dcfd5235b | procedure_pseudo_code | limiter 0x5b7d60 / 0x5b7d90 / 0x5b7dd0 / 0x5b7e50, speed 0x5b8900, progress 0x5b8210 |
| ev_5611eea105d09, ev_a1e1b7fac838e, ev_23a8cbb3eff14 | procedure_pseudo_code, read_bytes, procedure_callers | 0x49d180 byte quota settings |
| ev_f4b342d1e7408, ev_1f0d4324a6456, ev_39cfe115aad36, ev_613a557551ce0 | procedure_pseudo_code | 0x5cbeb0 DoDownload, 0x5cbd90, 0x5cbe90, 0x5ca6f0 |
| ev_e4422dff0e722, ev_64c125caee13e, ev_43698694f434c, ev_3b264e77960d8 | procedure_pseudo_code, read_bytes | scheduler / queue registry names and .dt files |
| ev_94ae954f052bc, ev_ac89610a77ead | procedure_pseudo_code, xrefs | dial-up redial settings mAttempts / mRedialTime |
| ev_4fc830c6cac01, ev_efe1ae7c6cf3c, ev_0a576ee9105bc, ev_548f8662d4d21, ev_c24bf567eaa45 | procedure_pseudo_code, search_strings | TLS 0x5e0ae0, 0x57e590, 0x5e3a80, 0x5df430; certificate strings |
| ev_06fbc1f3715f6, ev_cf99f3f90127a, ev_8c79cd2d72904 | xrefs | TLS back-end selection strings |
| ev_e1ff5d3f463bb, ev_2b261f8623b1f, ev_a7fcaef7c1984, ev_3397f8659efc2, ev_5b9b4090555fd | procedure_pseudo_code, search_strings | FTP 0x57bce0, 0x5711c0, 0x575b60, 0x5729a0; FTP command strings |
| ev_fa0f1a652160a, ev_dff12cf1bf9f4, ev_417b951c05076, ev_eb56cab06c839 | procedure_pseudo_code, read_bytes | proxy choice 0x4ba070, proxy mode loader 0x54ad20, proxy value names |
| ev_99944d3805edb, ev_78e05e3b19d3f, ev_54edf23e3be95 | procedure_pseudo_code, xrefs | 0x5bead0 VirusChecking, 0x5c55a0 default local name |
| ev_bb1f94e68fb41, ev_0504d59552058, ev_3f5cb0612a27f, ev_8514262a48395, ev_83f85d163f049, ev_d77fe20e44394 | search_strings | absences: Retry-After, ALPN/h2, zone marker, checksum, retry value names |

## Observed

### Connections and segmentation

1. Every HTTP session pre-allocates 32 (0x20) HTTPConnection objects of 0x3488 bytes each — procedure_pseudo_code ev_37d880090f9c1, 0x593e60; ev_562ec7af31994, 0x5947b0 (same stride).
2. One thread per download drives all sockets of that download in a single `select()` loop; the socket sets are capped at 128 (0x80) entries — procedure_pseudo_code ev_09cf60844aee8, 0x597c90; ev_700d83db6b0df, 0x599cd0.
3. The user's default is the registry DWORD `MaxConnectionsNumber` under `HKCU\Software\DownloadManager`; when the value is missing the loader uses 8 — procedure_pseudo_code ev_634abe6a9ee5d, 0x4fe720; xrefs ev_0bb4df4094db1; writer 0x4fdd80 ev_df1cb71da307d.
4. Per-server exceptions are subkeys of `HKCU\Software\DownloadManager\MCN`. A subkey name starts with the protocol-type number and has the host after `//`; its DWORD `number` is the connection count — procedure_pseudo_code ev_634abe6a9ee5d, 0x4fe720.
5. Lookup rule: an entry applies when its protocol type equals the download's type and its host equals the download's host, or, when the entry contains `*`, when a wildcard match succeeds; trailing `/` characters are stripped first; with an empty host the default is returned — procedure_pseudo_code ev_cb939051debe5, 0x4fe4f0.
6. The result of that lookup is the only thing ever written to the session's user maximum (Session+0x1ac); the constructor presets that field to 32 and the current budget (Session+0x1b0) to 1 — procedure_callers ev_e539014ac301b, ev_7be1c85b65f05; procedure_pseudo_code ev_3c47e6d6d5502, 0x5b8690; ev_73bdcffccb56f, 0x5b7f70; ev_d7b4872cf2779, 0x5b8d80.
7. Budget rule: remaining bytes / 10,240 (0x2800), limited by the user maximum; raised to the number of stored chunks (Session+0xf0) but not above the user maximum; never above 32. With 10,240 bytes or fewer remaining the answer is the stored chunk count, or 1 if there is none. When flag Session+0x188 is set the cap is 4 for protocol type 2 and 8 otherwise. Protocol types 4 and 5 estimate the size from duration x 10,000 — procedure_pseudo_code ev_7240dc29f0b39, 0x5b8000.
8. After the first reply is accepted, a budget of 1 is raised to 2 when the user maximum is above 1 and the size is unknown or above 10,240 — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0.
9. The number of connections opened at that moment (Session+0x1b8) is min(2, budget), raised to the stored chunk count (still within the budget). It is cut to 2 when the speed limiter is on, to 1 when the limit is 3,072 B/s or less, to 1 under two per-download flags, and to 1 for Google `videoplayback?` downloads above 16 MiB with fewer than 2 stored chunks — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0.
10. Ramp-up: another batch is started only when the current count is below the budget, resume capability is not "no", every active connection is already receiving data, and more than 1 second has passed since the previous batch. With the limiter on, nothing is started once the maximum speed reached (Session+0x1d4) is at least 85 % of the limit. The new count is double the current count, clipped to the budget; when Session+0x258 is set the steps are 2 to 3, 4 to 6, 6 to 8 — procedure_pseudo_code ev_562ec7af31994, 0x5947b0.
11. The time of the last batch is pre-set 5 seconds into the past when the loop starts, so the first ramp step does not wait — procedure_pseudo_code ev_09cf60844aee8, 0x597c90.
12. Minimum chunk size is 11,680 bytes (0x2da0, 8 x 1,460). It becomes 116,800 bytes (0x1c840) when the mean receive gap kept on the URL object (URL+0x4a8) is under 1.1 and the speed is above 116,800 B/s — procedure_pseudo_code ev_8a5ecb1aae7c6, 0x594f50.
13. A split counts as possible only when the largest remainder is at least 2 x minimum + 3 — procedure_pseudo_code ev_bad813006bc13, 0x559e70.
14. The insertion routine on its own refuses a remainder below 23,363 bytes (0x5b43) — procedure_pseudo_code ev_0a5d6fad572ee, 0x55f410.
15. The segment chosen for splitting is the incomplete chunk with the most bytes still missing — procedure_pseudo_code ev_8a3ba6ec862f9, 0x558b10.
16. Normal split: the new chunk starts half of the missing bytes before the old chunk's end and runs to that end; the old chunk's end becomes one byte before it, and if the old chunk has a racing copy that copy's end is changed too — procedure_pseudo_code ev_0a5d6fad572ee, 0x55f410.
17. First ordinary split of a file (flag URL+0x181 clear, type other than 3): the new start is the smaller of the midpoint and start + 10 x (bytes already received + 11,680) — procedure_pseudo_code ev_0a5d6fad572ee, 0x55f410.
18. Special first split when there is exactly one chunk and URL+0xb8 equals 2: the new chunk is the tail of the file, the last 23,360 bytes if at least 46,721 (0xb681) are missing, otherwise the last 11,680 — procedure_pseudo_code ev_0a5d6fad572ee, 0x55f410.
19. Under a per-list flag (ChunksList+0xe4) one chunk is placed exactly at a stored offset that function 0x5589a0 derives from the ZIP central directory; it needs 23,363 missing bytes around it — procedure_pseudo_code ev_87f892c70f1d7, 0x5589a0; ev_0a5d6fad572ee, 0x55f410.
20. A split writes two registry records at once: a new record for the new chunk and an updated "next" pointer in the old chunk's record — procedure_pseudo_code ev_0a5d6fad572ee, 0x55f410.
21. On resume, stored chunks are re-attached first, one per new connection, before any new split — procedure_pseudo_code ev_0a5d6fad572ee, 0x55f410; ev_00ffb34d74fba, 0x55d190.
22. A connection marked "reused" that finds a stalled peer after connecting starts a second copy of that peer's remaining range; otherwise it takes a split — procedure_pseudo_code ev_a95dcbf08cd96, 0x582200.
23. Stalled peer: among connections waiting for a reply or receiving, without a racing copy, the one with the longest idle time. It qualifies after 2 s idle if no split is possible, otherwise only beyond an adaptive threshold (mean + 3 standard deviations of measured gaps, capped; separate statistics for receive gaps and reply gaps) — procedure_pseudo_code ev_7573d9cdf5503, 0x594da0; ev_86d9893ea0fc5, 0x57ae00; ev_be4e4290f2a74, 0x57adc0.
24. A racing copy has its own second temp file and its own registry record named chunk id plus `a`. The first of the two that delivers data wins; the loser is disconnected and reused. At program start the longer of the two files is kept — procedure_pseudo_code ev_d2211b6553109, 0x563640; ev_446d24fabba2c, 0x55d9b0; ev_6554195149d85, 0x58de00; ev_3e2c57fbfb60e, 0x55e310.
25. When a connection finishes and the next contiguous chunk's connection has received fewer than 65 bytes (or is flagged), the finisher absorbs that chunk and keeps reading the same socket ("The file chunk of connection %d is reassigned to connection %d."); the absorbed chunk's file and record are deleted — procedure_pseudo_code ev_ff6fb41e667fa, 0x582b10; ev_5fba9ca7a8d42, 0x565430.
26. Otherwise the finished socket is closed and, if more work exists, the connection object is reused through a new TCP connect ("Reusing connection") — procedure_pseudo_code ev_ff6fb41e667fa, 0x582b10; ev_e458f6036c7e8, 0x5813a0; ev_8a5ecb1aae7c6, 0x594f50.
27. Unknown size: if the first reply has no size, the user maximum is above 1, the reply is not chunked and the host is not a googleusercontent.com host, a second connection probes with `Range: bytes=0-`; a total (206) or length (200) with the same content type enables multi-connection mode — procedure_pseudo_code ev_09cf60844aee8, 0x597c90; ev_d9ab29b4e00ec, 0x583110.
28. A 200 answer to a ranged request sets capability "no" and disconnects every connection except the first. The same follows `Accept-Ranges: none`, a seam mismatch, repeated overlap mismatch, start-of-file matches and more than 20 failed attempts while capability is unknown — procedure_pseudo_code ev_5624f58b7beaf, 0x594d10; ev_5176c1cbc1b6e, 0x594b60; ev_6554195149d85, 0x58de00; ev_83b82ce1d6ad5, 0x58ab90.
29. With capability "no" no additional connections are opened at all — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0; ev_562ec7af31994, 0x5947b0.

### Resume decision

30. Capability is a three-state integer at Session+0x13c (0 unknown, 1 yes after a 206, 2 no); the UI is told with command 0x1479 — procedure_pseudo_code ev_7632b0bec05b2, 0x5b7fb0; ev_700d83db6b0df, 0x599cd0.
31. A fresh download's first GET has no Range. Other requests use the open-ended form `Range: bytes=N-`. The bounded form `N-M` is used only under the per-download flag `needER` (registry DWORD), with M 64 bytes beyond the chunk end — procedure_pseudo_code ev_13e6014bc91fb, 0x589790; ev_7072fa011d6b5, 0x57f000; ev_cc25b99ad053b, 0x5d3870.
32. SendGet never builds an If-Range header; the literal `If-Range:` (0x6bb688) appears only in the list of browser header names 0x6bb62c-0x6bb7a8 — procedure_pseudo_code ev_13e6014bc91fb, 0x589790; read_bytes ev_cf01f954cdd5a.
33. If the sum of stored chunk lengths equals the stored size at start, no request is sent: "The file already downloaded" and assembly starts — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0; xrefs ev_6e8891f676897.
34. First connection, size check: the reply's total must equal the stored total once data exists. Two special 206 cases are accepted (Content-Range end equal to total - 1, or remaining length equal to total - start). Otherwise the request is repeated once with another setting ("Restart type 21a" at offset 0; "Restart type 21b" at a later offset, which switches `needER` on). If it still differs the connection is dropped and the attempt fails — procedure_pseudo_code ev_d047c5d661970, 0x5908f0.
35. First connection, type check: the stored Content-Type and the new one must agree up to `;`. Accepted differences: stored text/html or text/plain against a non-HTML reply, HLS playlist types, Google `videoplayback?` media types, and any non-HTML reply whose size equals the size already known for the URL — procedure_pseudo_code ev_d047c5d661970, 0x5908f0.
36. First connection, Last-Modified check: the new value is stored. If data already exists, registry `bIgnMTCh` is not set, the download is not a media-fragment type and the URL contains no `?`, a Yes/No box (flags 0x50044) is shown; with the no-prompt flag the restart is chosen without asking. Anything but "No" marks the download for restart; "No", `bIgnMTCh`, or a URL with a query string means the changed date is ignored and the partial data continues — procedure_pseudo_code ev_8b45bc7462b47, 0x57ff30.
37. The restart that follows ("Restart type 008") closes the file, erases every chunk, zeroes all counters, reconnects and asks again from byte 0 — procedure_pseudo_code ev_d047c5d661970, 0x5908f0.
38. The user texts for changes are "The file size has been changed on the server. It will be downloaded from the beginning." (0x6a11a8), "The file last modified date has been changed on the server. Would you like to download thi…" (0x6a21e0) and "The file has been changed on the server. It will be downloaded from the beginning." (0x6b79b0) — search_strings ev_7d60c936a8ffd.
39. Additional connections (206 check): Content-Range start must be present; total above known size + 1 is rejected (0x7577); total below size - 1 is accepted only if the ETag equals the stored one (URL+0xf8) or no ETag is known; within plus or minus 1 is accepted; with an equal total the range end must be size - 1 (open-ended) or the requested end (bounded). `.dailymotion.com` is exempt; emusic.com may answer 302 with a Content-Range. A mismatch while capability is unknown sets it to "no" — procedure_pseudo_code ev_d9ab29b4e00ec, 0x583110.
40. Server quirk: `Server: BestHop 2.4.4` and `MediaFire-HTTP-lrbd`, or a 416/406 on the last byte, set Session+0x25f, which makes range ends one byte larger — procedure_pseudo_code ev_83b82ce1d6ad5, 0x58ab90; ev_d9ab29b4e00ec, 0x583110.
41. Overlap check: the last 64 bytes (0x40) of a stored chunk are kept, its Range starts 64 bytes earlier and the received bytes must match. Fewer than 3 mismatches per session: the chunk is truncated and fetched again. From 3: treated as non-resumable and a data-corruption message is raised — procedure_pseudo_code ev_d3f2dc3e36a4c, 0x565c20; ev_feca9916ea1f2, 0x565d80; xrefs ev_9df4e48f411b3; ev_6554195149d85, 0x58de00.
42. Seam check: at its end a chunk reads further bytes into a 64-byte buffer (conn+0x3ac to 0x3eb) and compares them with the first bytes of the next chunk's temp file. On mismatch the buffered bytes are written to the chunk's own file, the other connections are dropped, capability becomes "no" and the first connection continues past its end — procedure_pseudo_code ev_d43da18c6a451, 0x568310; ev_5176c1cbc1b6e, 0x594b60; xrefs ev_2722e1ba0ed6b.
43. Start-of-file check: the first 2,048 bytes (0x800) of the file are held in memory (on resume they are read back from the first temp file). The beginning of every later chunk is compared with them to catch servers that ignore Range; on a match the chunk is probed again 48 bytes (0x30) later; if more than 8 chunks were tested and all matched, the server is treated as answering 200 — procedure_pseudo_code ev_f27c99d803223, 0x565ef0; ev_20798975da854, 0x55e900; ev_6554195149d85, 0x58de00; xrefs ev_9faa1580c06f7, ev_89422844d4fea, ev_6d80e980ab51b.
44. The data-corruption message is a Yes/No box that offers the vendor's help page; `nShMsgCrData` counts the times it was opened and suppresses the box after 5 — procedure_pseudo_code ev_c88c1b19171e2, 0x57f820.
45. A non-206 reply to a resumed download logs "The server does not support transfer restarts." and, unless the no-prompt flag or a media mode applies, asks Yes/No (flags 0x50004). Anything but Yes ends the attempt; Yes sets capability "no", erases all chunks and starts again at 0 — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0; xrefs ev_0a3d3bbca240c.
46. The mid-download equivalent asks "…download the file from the beginning?"; No sets the stop flag, Yes runs the restart routine of every active connection and re-creates the chunk list — procedure_pseudo_code ev_b86a399331b73, 0x595030.
47. "Same file" test used after a link change (0x595240): the new size equals the known size or is exactly 1 less, with extra acceptance when the old size was under 102,400 bytes and the new one is above 512,000, when the stored type was text/html and the new one is not, or, without any known size, when the content type agrees and is not text/html — procedure_pseudo_code ev_ce5ce87763ae3, 0x595240.

### Expired links and repeated requests

48. The refresh ladder runs when the first request of a resumed download ends with 404 (0x7565), 403 (0x7566), the generic code 0x7542 or "different file" (0x757a); new downloads whose first request fails enter the same routine (0x5973e0) — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0.
49. Step 1, "Try original url": the originally captured URL (URL+0xc8) is requested with its own cookies, credentials and POST data; if the reply fails the same-file test every previous value is restored — procedure_pseudo_code ev_2e60d279cd0c7, 0x596480.
50. Step 2, "Change cookies, try again.": fresh cookies for the current host and path are fetched and the request repeated; if that fails, fresh cookies for the original URL are fetched and step 1 is run again — procedure_pseudo_code ev_5752cc501e483, 0x5973e0.
51. Step 3, owner page: "Downloading owner web page", then "Exploring links". Candidate links are compared with the old one and accepted when exactly one matches ("(1 == matchCount)"); a match is checked by a trial download whose size is logged. It is skipped when the browser used a different proxy ("Diff proxy with br."), and a new cookie set for the page is tried once ("Change cookies for owp, try again.") — procedure_pseudo_code ev_87238587ec470, 0x5cd320; ev_c9172449a5d85, 0x5cbfa0.
52. A download that still has only one chunk is afterwards tried from byte 0 ("Restart type s016"); if the reply is the same file it is restarted silently ("Download from beginning...") and capability becomes "no" — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0; xrefs ev_86db70ed7e505.
53. A persisting 403 on hosts other than youtube / googlevideo / drive `videoplayback?` is tried from byte 0 ("Restart type s017"); if it is the same file, a Yes/No box decides (skipped by the no-prompt flag) — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0.
54. Connect-type failures (0x7532, 0x7533) of the first connection are retried up to 5 times immediately ("Restart type s019") for downloads that already have chunks and not at all for new ones; URL flag 0x8000000 disables it — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0.
55. When a new download's first request fails and two stored times (URL+0x140, URL+0x144) differ by at most 1, the request is repeated at most twice more ("Restart type s011", "s012"), with a 2,500 ms pause first when URL flag 0x10 is set — procedure_pseudo_code ev_700d83db6b0df, 0x599cd0.

### Persisted state

56. Chunk records live at `HKCU\Software\DownloadManager\%ld\ChList` (string 0x6b0308; a second path for the site grabber at 0x6b02cc). Value name = chunk id; value = 16 bytes, untyped: chunk id (32-bit), next chunk id (32-bit, -1 for last), start position (64-bit). The end of a chunk is not stored; it is the next record's start - 1, or size - 1 — procedure_pseudo_code ev_0a5d6fad572ee, 0x55f410; ev_00ffb34d74fba, 0x55d190; ev_20798975da854, 0x55e900.
57. Extra record names: `<id>a` for a racing copy, `<id>kf` for key-frame data (types 4 and 5), and a per-chunk skip value (name format at 0x6b10d8) that assembly sums into `sk0` — procedure_pseudo_code ev_d2211b6553109, 0x563640; ev_00ffb34d74fba, 0x55d190; ev_9b9225ae7fbbc, 0x55fec0.
58. Progress of a chunk is not stored: it is the length of its temp file, whose name is the first temp file's name plus the chunk id. A missing record `0` means there is nothing to resume — procedure_pseudo_code ev_00ffb34d74fba, 0x55d190; ev_20798975da854, 0x55e900; ev_12cfd11869461, 0x561020.
59. If a re-attached chunk has no file or an empty one, a new file is created for the same range; the last chunk whose position equals the file size is marked complete ("The last chunk is full.") — procedure_pseudo_code ev_00ffb34d74fba, 0x55d190.
60. The per-download key holds (SaveToReg): `Host`, `Path`, `FileName`, `Port`, `TPswitch` (protocol type), `User`, `Referer`, `Cookie`, `UA`, `PD` (POST data), `PDCType`, `LastModified`, `mdtm`, `FileSize` (8 bytes), `categoryID`, `Description`/`WDescription`, `cFlags`, `cFromDll`, `cFPBrExe`, `bstrInfo`, `nAggrV`, `nAggr2`, `nAATDID`, `bChCnt`, `bRPCHK`, `bUNRA`, `bMUIMPV`, `bPFAV`, `CISBU`, `bPHSBU`, `bFLSBU`; the start routine adds `LocalFileName`, `LocalPath`, `LogFileName` — procedure_pseudo_code ev_f9f1b1b20a577, 0x5d6a80; ev_613a557551ce0, 0x5ca6f0.
61. While running, `Downloaded` (8 bytes) and `Speed` (DWORD, only above 100) are written about every 2,500 ms; `FileSize` is written when the size becomes known — procedure_pseudo_code ev_49d8dcfd5235b, 0x5b8210; ev_23d485005af93, 0x5b8900; ev_d7dd210e1fc83, 0x5b9510.
62. Streaming types (4, 5 and fragment lists) use separate rebuild routines before resuming; the registry key is flushed once at the end of the rebuild — procedure_pseudo_code ev_12cfd11869461, 0x561020; ev_30a77e05ee42f, 0x561db0.
63. Temp location: registry `TempPath` is read by 0x5d8320; folder names use `DwnlData` (0x6bb53c) and the pattern `%s%s_%ld\` (0x6bb520); the log is `%s%s_%ld.log` (0x6b2f28, 0x56eaf0) and is deleted after a successful assembly unless `bSaveLogs` is 1 — xrefs ev_12cb9b8a02214, ev_ec975592fcbf2; read_bytes ev_cf01f954cdd5a; procedure_pseudo_code ev_9b9225ae7fbbc, 0x55fec0.

### Transfer loop, disk and assembly

64. One receive call asks for at most 11,680 bytes; data goes synchronously to that chunk's own temp file — procedure_pseudo_code ev_384b98b4dd02f, 0x569500; ev_7ea91c35998e5, 0x56f120.
65. Chunk files are opened with CreateFileW read/write, shared for reading, create-always; no preallocation and no SetEndOfFile was found in the I/O functions read — procedure_pseudo_code ev_1a48a5bee85af, 0x56ed50; ev_0c894c25de0bd, 0x558590.
66. Open chunk files are flushed with FlushFileBuffers about every 40 s, only when the rate is below 512,000 B/s (0x7d000) — procedure_pseudo_code ev_09cf60844aee8, 0x597c90; ev_1258c62b633c0, 0x559de0; ev_9e8dd2366f284, 0x56f370.
67. gzip / x-gzip / deflate / x-deflate and br / bro / brotli bodies are decoded while writing; the brotli decoder aborts above 16 MiB (0x1000000) of output — procedure_pseudo_code ev_7ea91c35998e5, 0x56f120; ev_83b82ce1d6ad5, 0x58ab90.
68. Per-connection timeouts: connect 30 s, reply 30 s, TLS 30 s, data idle 30 s (300 s when capability is "no", 90 s in the audit step after more than 2 restarts); 300 s without any byte ends the loop; the loop's select waits 3 s (2 s for `videoplayback?`, 1 s with a single connection); the very first reply may take 60 s — procedure_pseudo_code ev_09cf60844aee8, 0x597c90; ev_6554195149d85, 0x58de00; ev_5659882fbe259, 0x5843d0; ev_d047c5d661970, 0x5908f0.
69. Reconnect delay grows by 2 s per disconnect up to 30 s and is reset by received data; a connection that had received data and made fewer than 4 attempts reconnects at once — procedure_pseudo_code ev_e458f6036c7e8, 0x5813a0; ev_6554195149d85, 0x58de00.
70. Name resolution: IPv4 first with IPv6 fallback (reversed under URL+0x18b); sockets are non-blocking — procedure_pseudo_code ev_79e0e6cc5710e, 0x568670.
71. Connection states (conn+0xa4): 0 waiting to reconnect, 1 connecting, 2 connected, 4 waiting for reply, 5 and 6 receiving, 7 complete, 0xe idle, 0xf TLS handshake, 0x10 CONNECT reply, 0x1c to 0x20 SOCKS stages, 0x26 TLS to an HTTPS proxy — procedure_pseudo_code ev_6554195149d85, 0x58de00; ev_72c04ee1d20d0, 0x569f30.
72. Disk test when the size becomes known: free space must cover size + size/10 - already downloaded. Files above 2 GiB are checked against FAT and above 4 GiB against FAT32 (not on C: and not on a Google Drive volume) — procedure_pseudo_code ev_d7dd210e1fc83, 0x5b9510; read_function_instructions ev_5b75410008bfe (0x5b970e-0x5b9731).
73. On a write error the free space is compared with the chunk's missing bytes plus 10 %; if too small, a message is shown and the download cancelled — procedure_pseudo_code ev_45a93e1e69105, 0x568190.
74. Assembly: the first chunk's temp file is renamed (moved) to the final name (an existing file of that name is deleted first), then opened for writing (up to 50 tries 200 ms apart on a sharing violation) and every other completed chunk is appended in order — procedure_pseudo_code ev_9b9225ae7fbbc, 0x55fec0.
75. After each append the chunk file and its registry record are deleted and record `0` is rewritten to point at the next chunk, so an interrupted assembly can continue; a chunk not flagged complete is skipped with a log line; a failed append renames the target back to the temp name — procedure_pseudo_code ev_9b9225ae7fbbc, 0x55fec0.
76. Append uses synchronous reads and writes of up to 6 MiB (0x600000), falling back to a third of that if memory is short; free space must exceed the chunk about to be appended ("Disk is full. Cannot add next chunks.") — procedure_pseudo_code ev_433dc457f6e53, 0x55cb10; ev_b7764d0238d89, 0x559f40.
77. UI progress during assembly uses commands 0x147a (start), 0x147b (bytes so far) and 0x147d (end) — procedure_pseudo_code ev_9b9225ae7fbbc, 0x55fec0; ev_433dc457f6e53, 0x55cb10.
78. A download runs either on the caller's thread or on a new MFC worker thread, has a re-entrancy guard, and keeps the PC awake with SetThreadExecutionState for its duration when started as a thread — procedure_pseudo_code ev_f4b342d1e7408, 0x5cbeb0; ev_1f0d4324a6456, 0x5cbd90; ev_39cfe115aad36, 0x5cbe90.

### Speed limiter and quota

79. Limiter: after every select pass, if the measured rate exceeds the limit the thread sleeps elapsed x (rate - limit) / limit, divided by 20 when the average is below half of the limit, by 2 when below 0.9 of it, capped at 12,000 ms (0x2ee0); the wait is a select on a control socket or Sleep — procedure_pseudo_code ev_09cf60844aee8, 0x597c90.
80. Limit source: a per-download override (64-bit rate at Session+0x170, mode at Session+0x1a8: 0 follow the global switch, 1 on, other off) else the process-wide rate at 0x763200 (64-bit) and switch at 0x763208. The override is saved as `bUseSpeedLimiter` (DWORD) and `psnSpeedLimit` (8 bytes) in the download's key — procedure_pseudo_code ev_2a8cbc896b467, 0x5b7d60; ev_6dbb5a632e926, 0x5b7d90; ev_9294d16fa1598, 0x5b7dd0; ev_59b3e254c8f34, 0x5b7e50.
81. Displayed speed is measured speed plus 10 %, clipped to the limit, at most every 100 ms; every 2,500 ms the byte count goes to the main window (command 0x13c1) and an answer of -1 makes the thread sleep 100 ms and ask again — procedure_pseudo_code ev_23d485005af93, 0x5b8900.
82. Byte quota settings under `Software\DownloadManager\Scheduler`: `isLimitEnabled`, `m_MBytes`, `m_hours`, `showLimitExceededWarning`; the byte limit held in memory is computed as 98 % of m_MBytes x 1 MiB — procedure_pseudo_code ev_5611eea105d09, 0x49d180; read_bytes ev_a1e1b7fac838e (0x68b684-0x68b6d8).

### Status codes and retries

83. Status mapping: 100 skipped; 200 and 206 success; 300 treated as HTML or code 0x7579; 301/302/303/307/308 redirect (also followed per connection); 304 gives 0x7573; 401/407 start authentication; 402 gives 0x756e; 403 gives 0x7566; 404 gives 0x7565; 508 gives 0x755e — procedure_pseudo_code ev_ce1b71af254a4, 0x587f40.
84. 416 with known size and start gives 0x7578, otherwise the request is repeated without Range — procedure_pseudo_code ev_ce1b71af254a4, 0x587f40.
85. Every other status, including 429, 503 and the remaining 5xx, becomes one generic code 0x7542 carrying the status line; the binary contains no `Retry-After` string — procedure_pseudo_code ev_ce1b71af254a4, 0x587f40; search_strings ev_bb1f94e68fb41.
86. The only redial/attempt counters found by name are the dial-up values `mAttempts` (0 if missing) and `mRedialTime` (30 s if missing); no value name containing "retry" or "tries" exists — procedure_pseudo_code ev_94ae954f052bc, 0x439800; search_strings ev_83f85d163f049, ev_d77fe20e44394.
87. Queue state: `Software\DownloadManager\Queue` with `FilesAtTheSameTime`, per-download `queueID`, and files `<base>\Scheduler\s_<queue>.dt` and `q_<queue>.dt`; older scheduler values `isStartEnabled`, `isStopEnabled`, `isStartDilay`, `startTime`, `startDay`, `startDaysOfWeek`, `stopTime`, `isForceTurnOff`, `isHangUpModem`, `isTurnOffComputer`, `isExitIDMWhenDone` — procedure_pseudo_code ev_e4422dff0e722, 0x528a60; ev_64c125caee13e, 0x49f040; ev_43698694f434c, 0x49e6a0; read_bytes ev_3b264e77960d8.

### Protocols and TLS

88. Requests are HTTP/1.1 (template 0x6b59a0); no ALPN, `h2` or HTTP/2 string exists — procedure_pseudo_code ev_13e6014bc91fb, 0x589790; search_strings ev_0504d59552058.
89. TLS uses Windows SChannel first. The per-URL mode (URL+0x178; URL+0x17c for an HTTPS proxy) selects protocols: 1 SSL 3.0 to TLS 1.2 (0xff0), 2 TLS 1.0 only (0xc0), 3 SSL 3.0 only (0x30), 4 TLS 1.3 (0x3000, only if the OS flag at 0x762f38 is set), 5 OpenSSL, 0 a process default (0x764c64) — procedure_pseudo_code ev_4fc830c6cac01, 0x5e0ae0.
90. On a handshake failure the mode moves 0, 1, 2, 3, 4 (if available), 5 and the connection is repeated (code 0x757e): "Try TLS1_x,SSL3" / "Try SSL3", "Try TLS1", "Try SSL3 old", "Try TLS 1.3", "Try openssl lib" — procedure_pseudo_code ev_548f8662d4d21, 0x5df430; ev_efe1ae7c6cf3c, 0x57e590; ev_0a576ee9105bc, 0x5e3a80.
91. SChannel credentials are created with flags 0x18 added (manual certificate validation, no default client credentials). None of CertGetCertificateChain, CertVerifyCertificateChainPolicy or an OpenSSL verify call name occurs as a string, although import names do appear in string searches (SetFileTime at 0x754860, ev_912db0ceb567d); the OpenSSL handshake routine calls method, context, new, set_fd, the host-name control (0x37) and connect only — procedure_pseudo_code ev_4fc830c6cac01, 0x5e0ae0; ev_0a576ee9105bc, 0x5e3a80; search_strings ev_c24bf567eaa45.
92. A client certificate can be picked from the system store by subject text — procedure_pseudo_code ev_4fc830c6cac01, 0x5e0ae0.
93. FTP: REST with a 64-bit offset (plus 48 under a probing flag), PASV (`PASV%s` 0x6b3508, 0x571cc0) and PORT (0x6b35d0, 0x572220); every FTP-feature string found is PASV-related, none is EPSV, EPRT, AUTH TLS, PROT, MLSD or MODE Z — procedure_pseudo_code ev_3397f8659efc2, 0x5729a0; xrefs ev_eac2c9aebd403, ev_3761e4f833c00; search_strings ev_5b9b4090555fd.
94. FTP resume: if the size in the RETR reply, or that size plus the REST offset, equals the stored size the old size is kept ("Use old size"); otherwise "SIZE not match!" is only logged there. 5xx with a permission text gives 0x7566, other 5xx 0x753f — procedure_pseudo_code ev_a7fcaef7c1984, 0x575b60.
95. FTP change detection stores the new MDTM / date and, if data exists and `bIgnMTCh` is not set, restarts without asking — procedure_pseudo_code ev_2b261f8623b1f, 0x5711c0.
96. FTP sessions open several control connections before knowing the size and drop the waiting ones when the budget is 1 ("Optional connections not needed."); otherwise they open the rest in one batch, with no doubling ramp — procedure_pseudo_code ev_e1ff5d3f463bb, 0x57bce0.
97. Separate connection classes exist for FTP, MMS and RTMP; fragment-list media are handled separately (log text "parsing jsmf", HLS playlist content types, a fragment-file rebuild) — search_strings ev_ab9dfa96c25be; find_xrefs_to_name ev_cf7700b37fbd3; procedure_pseudo_code ev_30a77e05ee42f, 0x561db0; ev_700d83db6b0df, 0x599cd0; ev_d047c5d661970, 0x5908f0.

### Proxy, authentication, request shape

98. Proxy mode is DWORD `nProxyMode`: 1 and 2 are special-cased, bits 4 and 8 select automatic modes, bit 0x10 manual. Without the value it is derived: 0x10 if any of `UseHttpProxy`, `UseHttpsProxy`, `UseFtpProxy` is on, 8 if the global at 0x763ad0 is non-zero. Strings for the WinHTTP IE-config and auto-detect calls are at 0x6ae6c4 and 0x6ae6ec — procedure_pseudo_code ev_dff12cf1bf9f4, 0x54ad20; ev_fa0f1a652160a, 0x4ba070; read_bytes ev_eb56cab06c839.
99. Manual mode: hosts in `ExceptionProxyServers` go direct; otherwise the protocol's own settings are used (`HttpProxy`/`HttpPort`/`HttpUserName`, `HttpsProxy`/`HttpsPort`/`HttpsUserName`, `FtpProxy`/`FtpPort`/`FtpUserName`), then SOCKS (`bUseSocks`, `SocksHost`, `SocksPort`, `SocksUser`, `SocksType`, `Socks5ProxyDNS`). Passwords are stored encrypted beside them (details not examined). A per-download proxy string is also considered (comparisons with `socks5://127.0.0.1` ports 9050 and 9150; log text "Try via the same proxy as in browser request." 0x6ba198) — procedure_pseudo_code ev_fa0f1a652160a, 0x4ba070; read_bytes ev_417b951c05076, ev_cf01f954cdd5a.
100. Server authentication: Basic, Digest (qop, nc, cnonce, opaque, stale), Bearer, NTLM and Negotiate through SSPI (strings 0x6bac3c-0x6bad1c); proxy Basic and Digest (0x6b5f90); CONNECT template 0x6b5f30. Site logins live under `Software\DownloadManager\Passwords` (0x6a83d0) — procedure_pseudo_code ev_13e6014bc91fb, 0x589790; search_strings ev_cc5c4306e9124.
101. Header set: Host, User-Agent (per-download `UA`, default candidate string at 0x6b9b30), Accept, Accept-Encoding (`identity` by default, `gzip, deflate` under a flag, the browser's value if allowed), Accept-Language (browser or system, else en-US), Accept-Charset, Origin, Referer (not for file://), Cookie, Cookie2, Cache-Control and Pragma no-cache, optional custom headers, POST body in a second send. `Connection: Keep-Alive` appears only during authentication; invalid cookie characters become `_` — procedure_pseudo_code ev_13e6014bc91fb, 0x589790; read_bytes ev_c7f453fa83a09.

### After the download

102. Virus scanner: `VScannerProgram` (must end in .exe or .com) with `VScannerParameters` (default ` [File]`, the marker is replaced by the quoted path). It is started minimised and the engine waits without a time limit; the exit code is not read — procedure_pseudo_code ev_99944d3805edb, 0x5bead0; xrefs ev_78e05e3b19d3f.
103. File name: Content-Disposition only for 200 and 206 (quoted, RFC 5987 utf-8'', RFC 2047 =?UTF-8?, ISO-8859 and windows-125x forms, cut at 256 characters, rename prompt unless `notaskfn2` is 1); without it, a query value whose key ends in `name` or `file` and whose extension is in a fixed list, then the path tail, then `default.html` (for the last three only the literals and comparisons were read) — procedure_pseudo_code ev_83b82ce1d6ad5, 0x58ab90; ev_54edf23e3be95, 0x5c55a0.
104. The name pattern `%s%s%s_%ld%s` (0x68bbf8) lies beside the names of CSessionsArray::CheckLocalFileName (0x68bc14, 0x68bc2c) in the string pool — read_bytes ev_3b264e77960d8.
105. No zone-marker string (Zone.Identifier, IAttachmentExecute) and no checksum-verification string exists in IDMan.exe; SHA1 (0x6bcfdc) and "Hash: MD5" (0x6bd2c0) lie in the TLS string area — search_strings ev_3f5cb0612a27f, ev_8514262a48395.

## Inferred

1. Effective connections = min(default 8 or the host's exception, remaining/10 KiB, 32); 32 is a hard design limit (object array, constructor value, cap) — because Observed 1, 3, 4, 5, 6, 7.
2. Segmentation is in-half dynamic splitting: each new or finished connection takes the second half of whichever chunk has most left, down to about 23 KB, and below that switches to racing or absorbing the neighbour — because Observed 13 to 16, 22, 25, 26.
3. Connections therefore grow 1, 2, 4, 8, 16, 32, with roughly one second between steps — because Observed 9, 10, 11.
4. The first split close to the start of the file favours early sequential data; the tail-first split and the ZIP-directory split serve archive/media preview — because Observed 17, 18, 19.
5. Between segments there is no HTTP keep-alive reuse; every new range pays TCP and TLS setup, and because ranges are open-ended the old socket is dropped while the server may still be sending — because Observed 26, 31, 101.
6. The integrity model is content-based (overlap, seam, start-of-file) with length and type as the only mandatory validators; Last-Modified is advisory and ETag only excuses a smaller total — because Observed 32, 34 to 36, 39, 41 to 43.
7. URLs with a query string can continue after the server file changed without any question, as long as size and type still agree — because Observed 34, 35, 36.
8. After a crash the loss is bounded by unwritten OS buffers (up to about 40 s on slow links, unflushed on fast ones); chunk boundaries cannot be lost because they are written at split time — because Observed 20, 58, 66.
9. Assembly moves the first chunk but copies all others, so roughly (n-1)/n of the data is written twice and the extra space needed at once is the largest remaining chunk — because Observed 74, 75, 76.
10. The limiter is a per-thread sleep against one shared number, not a shared token bucket — because Observed 79, 80.
11. HTTPS downloads accept any server certificate and there is no user override because there is no check to override — because Observed 91.
12. Protocol type 1 is HTTP and 2 HTTPS (proxy settings are chosen by these numbers), 3 is FTP, 4 and 5 are the time-based streaming types — because Observed 7, 17, 57, 99.
13. The quota works by the main window withholding the "continue" answer to the 2,500 ms report — because Observed 81, 82.
14. Duplicate local names get a numeric suffix (`_N`) before the extension — because Observed 104.

## Unknown

1. Whole-download retry policy (how many automatic attempts, delay, which codes are fatal): the evidence stops at DoDownload (0x5cbeb0) and its body 0x5ca6f0, which contain no retry loop; the callers checked carry no result codes. The s_<queue>.dt loader around 0x49e480 to 0x49f500 and the main window's "download finished" handler would settle it.
2. Which connection numbers the settings dialog offers — 0x51a560, the only caller of the writer 0x4fdd80.
3. What sets the 4/8 cap flag Session+0x188 and the step flag Session+0x258 — writes to those offsets.
4. Whether several downloads share the global limit or each gets all of it — the code that writes 0x763200 / 0x763208 and 0x4fab60 / 0x504df0.
5. Exact enforcement of the byte quota (rolling or fixed window) — the handler of command 0x13c1; DLmts::Load (catch block 0x49d14b) had no decompilable body.
6. Redirect limit: no counter was seen in the parts of setNewLocation (0x586a80, first 330 lines) and GetInfo (0x5908f0) that were read — the rest of 0x586a80.
7. Seam length for a given chunk (conn+0x3ec, buffer is 64 bytes) — Connection constructor near 0x5743dc.
8. Whether the final file's date is set from Last-Modified: SetFileTime is imported (search_procedures ev_eb4accfe463bf) but its caller was not found by name — import-thunk cross-references.
9. MMS receive (0x5a60a0, ev_ed6d3183ee4f0) and most of the FTP data path were not read.
10. The meaning of the special host list tested before retry ("Restart type s009", 0x4be840 / 0x4beb10).
11. Which browsers' cookie stores feed step 2 of the refresh ladder: cookie-database strings exist at 0x6b253c-0x6b2af0 (read_bytes ev_2487c40a45bb5) but 0x434790 / 0x434a20 were not read in detail.
12. The exact text and default button of the Yes/No boxes loaded from language data at runtime.

## Data the spec needs

| Item | Value / name | Ref |
|---|---|---|
| Max connections, hard cap | 32 | Observed 1, 6, 7 |
| Default connections | `MaxConnectionsNumber` (DWORD), 8 if missing | Observed 3 |
| Per-host exceptions | `MCN\<type>…//<host>` with DWORD `number`; `*` wildcard | Observed 4, 5 |
| Budget divisor | 10,240 bytes per connection | Observed 7 |
| Initial / ramp | 1, then 2, then doubling, 1 s apart | Observed 9, 10 |
| Limiter effect on ramp | stop at 85 % of the limit; 1 connection at 3,072 B/s or less | Observed 9, 10 |
| Minimum chunk | 11,680 bytes; 116,800 on fast links | Observed 12 |
| Split refusal | remainder below 23,363 bytes | Observed 14 |
| First split | start + 10 x (received + 11,680), or midpoint if smaller | Observed 17 |
| Preview tail | 23,360 or 11,680 bytes | Observed 18 |
| Absorb threshold | peer received fewer than 65 bytes | Observed 25 |
| Stall threshold | 2 s, or mean + 3 sigma | Observed 23 |
| Capability states | 0 unknown, 1 yes, 2 no | Observed 30 |
| Range form | open-ended; `needER` for bounded, end + 64 | Observed 31 |
| Overlap / seam / start sample | 64 bytes / up to 64 bytes / 2,048 bytes (re-probe +48) | Observed 41, 42, 43 |
| Overlap mismatches tolerated | 2 per session (third disables resume) | Observed 41 |
| Size tolerance (206) | plus or minus 1 byte | Observed 39 |
| Last-Modified opt-out | `bIgnMTCh` | Observed 36 |
| Corruption message counter | `nShMsgCrData`, stops after 5 | Observed 44 |
| Chunk record | `Software\DownloadManager\<id>\ChList\<chunk>`; 16 bytes: id, next id, start64 | Observed 56 |
| Chunk file | base name + chunk id; length = progress | Observed 58 |
| Suffix records | `a` racing copy, `kf` key frame, `sk0` skip bytes | Observed 57 |
| Progress write interval | 2,500 ms: `Downloaded`, `Speed` | Observed 61 |
| Flush interval | 40 s below 512,000 B/s | Observed 66 |
| Receive size | 11,680 bytes | Observed 64 |
| Assembly buffer | 6 MiB; retry 50 x 200 ms on sharing violation | Observed 74, 76 |
| Disk reserve | size x 1.1 - downloaded; chunk remaining + 10 % on write error | Observed 72, 73 |
| Brotli output limit | 16 MiB | Observed 67 |
| Timeouts | 30 s connect / reply / TLS / idle; 60 s first reply; 300 s idle if not resumable; 90 s audit | Observed 68 |
| Reconnect back-off | +2 s up to 30 s | Observed 69 |
| Connect retries | 5 (resumed downloads only) | Observed 54 |
| Limiter cap | 12,000 ms sleep | Observed 79 |
| Per-download limiter | `bUseSpeedLimiter`, `psnSpeedLimit` | Observed 80 |
| Quota | `isLimitEnabled`, `m_MBytes` (x 98 %), `m_hours`, `showLimitExceededWarning` | Observed 82 |
| Error codes | 0x7532 connect timeout, 0x7533 no reply, 0x7540 stopped, 0x7542 generic status, 0x7565 404, 0x7566 403, 0x756a, 0x756c no TLS library, 0x7573 304, 0x7577 size mismatch, 0x7578 416, 0x757a different file, 0x757c short file, 0x757e retry TLS mode | Observed 34, 48, 54, 83, 84, 85, 90 |
| Queue | `FilesAtTheSameTime`, `queueID`, `s_<q>.dt`, `q_<q>.dt` | Observed 87 |
| Proxy | `nProxyMode`, `UseHttpProxy`, `HttpProxy`, `HttpPort`, `HttpUserName`, `UseHttpsProxy`, `HttpsProxy`, `HttpsPort`, `UseFtpProxy`, `FtpProxy`, `FtpPort`, `bUseSocks`, `SocksHost`, `SocksPort`, `SocksUser`, `SocksType`, `Socks5ProxyDNS`, `ExceptionProxyServers`, `kbUPFBoErfCD` | Observed 98, 99 |
| Dial-up | `mAttempts` (0), `mRedialTime` (30) | Observed 86 |
| TLS modes | 0 default, 1 0xff0, 2 0xc0, 3 0x30, 4 0x3000, 5 OpenSSL | Observed 89, 90 |
| Scanner | `VScannerProgram`, `VScannerParameters` (` [File]`) | Observed 102 |
| Naming | `notaskfn2`, `%s%s%s_%ld%s` | Observed 103, 104; Inferred item on duplicates |
| Paths and logs | `TempPath`, `DwnlData`, `bSaveLogs`, `LogFileName` | Observed 63 |
| Per-download values | see Observed 60 | Observed 60, 61 |

## Weaknesses and gaps

1. No connection reuse between segments and open-ended ranges: every split costs a full handshake and leaves the server sending into a closed socket (Observed 26, 31).
2. HTTP/1.1 only, no ALPN or HTTP/2; FTP has neither FTPS nor EPSV (Observed 88, 93).
3. No If-Range and no ETag check on the first connection; a changed file behind a query string continues silently, one behind a plain path depends on a pop-up (Observed 32, 36, 39).
4. Resume verification is limited to 64 bytes per chunk plus a 2 KB start sample; nothing verifies the middle of a file and no checksum exists (Observed 41, 42, 43, 105).
5. 429 and 503 are one generic error, Retry-After is ignored, and no back-off with jitter exists (Observed 69, 85).
6. One thread and one `select()` per download with 11,680-byte synchronous writes; assembly re-copies almost the whole file instead of writing a preallocated sparse file (Observed 2, 64, 65, 74, 76).
7. The TLS ladder reaches SSL 3.0 and no certificate validation was found (Observed 90, 91).
8. Chunk state depends on registry values and file lengths, so an interrupted write can only be repaired by the overlap check (Observed 41, 56, 58).
9. The limiter sleeps the whole download thread, can pause up to 12 s, and shows a speed 10 % above measurement (Observed 79, 81).
10. The scanner's result is ignored and the wait is unlimited (Observed 102).
11. Prompts interrupt unattended downloads in several resume paths and can end an attempt on anything but Yes (Observed 36, 45, 53).
12. Brotli bodies over 16 MiB fail; per-host special cases (emusic, dailymotion, MediaFire, Google video) are hard-coded (Observed 10, 39, 40, 67).
