# Browser extension findings

Brief B1. Target: IDM 6.42.35.2, shipped browser extensions. Primary package: Chrome 6.42.32; Edge 6.42.18.3 and Firefox 6.42.22 are compared where behaviour differs.

Notation. `BG` = `background.js`, `CT` = `content.js`, `DOC` = `document.js` of the **Chrome** package; `edge/BG`, `ff/BG` etc. for the others. `@n` = character offset in that file (UTF-16 units, byte-order mark excluded). "app" = the IDM desktop side. Message numbers, field numbers and flags are the literals in the shipped code. "Action" and "verdict" codes are explained in the data section.

Recognised as out of scope and not examined: one extra blocking listener (setting 17), one branch of `captured.html`, one internal URL scheme and one delayed notice flow (storage key `lastupt`).

## Evidence index

| evidence_id | tool | what it covers |
|---|---|---|
| ev_99c14e06a2733511 | extract_artifact (idm-static/0065) | Chrome package `IDMGCExt.crx` -> `D:\tools\rea\work\chrome`; every JS/HTML/manifest file read here was re-hashed and matches this manifest |
| ev_9628b497aebd364f | extract_artifact (0067) | Edge package `IDMEdgeExt.crx` -> `work\edge`; hashes match |
| ev_c29dd3ae1480ebaa | extract_artifact (0069) | Firefox package `idmmzcc3.xpi` -> `work\firefox`; hashes match |
| ev_c6d2bb5904a4a9a4 | analyze_javascript_application (0070, parent ev_520a2b9a6e58e44e) | Chrome package: 5 scripts parsed, 0 parse failures |
| ev_7b7a6370a4604ab8 | analyze_javascript_application (0071, parent ev_a9ebeb2298e5d299) | Edge package, same |
| ev_3170eebaef30395a | analyze_javascript_application (0072, parent ev_1f29feb397dd3a05) | Firefox package, same |
| ev_7d7c7f14b3cf89d4 | inspect_analysis_view javascript-facts (0095) | inventory of all 85 graph nodes of the Chrome package (files, one session-storage read, HTML reference) |
| ev_01937bd02a5ee62f | inspect_analysis_view javascript-facts (0111) | per-file analysis coverage: `background.js` refused in phase member-mutations, `content.js` and `document.js` limited, `debug.js` and `welcome.js` complete |
| ev_ca98ffddaf5266ba | analyze_javascript_application (0096) | `background.js` alone with reduced budgets: same refusal (resource_constraint) |
| ev_c04d934d9c681935 | trace_application_feature "postMessage" | 33 semantic nodes; located one by one (for example ev_1c7af373fc526c96, ev_e572800c98910959, ev_5e9627b8289c67a3 in content.js, ev_fcefcf6d6db5cc64 in document.js): 31 send sites in content.js, 1 in document.js, equal to the syntax-tree enumeration of the same files |
| ev_bd67ff3f43868119, ev_a27dfa2b482a5319, ev_8499b5155a460d1d | trace_application_feature | `__idm_id__` attribute, sessionStorage read, port connect in content.js |
| ev_fdba4ac1eae27fb2, ev_b99645652f35e5de, ev_0da5e6cf84c284fa | trace_application_feature / trace_javascript_semantics | `keydown` and `beforeload` registrations in content.js (line 5-6) |
| ev_2f18e6649ad2c365, ev_d0b86b77827dc10d | trace_application_feature | XMLHttpRequest and MutationObserver uses in content.js |
| ev_a266430f60f6d397 | inspect_desktop_application (0001) | install directory inventory |
| ev_8a1be17f6ac855f9 | search_strings, IDMan.exe | native-messaging host registry paths for Chrome, Mozilla, Edge and CocCoc; `idmdwnlmfv4` to `v7` literals; no `x-idm`, `204 IDM`, `plugin.v3`, `0.1.0.1` or `MSG#` string in that inventory |
| ev_105564c6fe211788 | search_strings, IDMan.exe | the two Chromium extension ids (0x680004, 0x680028) and package file names |
| ev_ac39ead40ce5bb2c | search_strings, IDMan.exe | `<<<=IDMTRANSMITIMGPREFIX=>>>` (0x68f50c); option text about web-player capture (0x697b20) |
| ev_b7ca1d7ff37e2d00 | search_strings, IDMan.exe | HLS MIME literals on the app side |

Method note: because REA refused a semantic pass on `background.js`, statements about that file come from reading the REA-extracted, hash-verified file with a syntax tree (listing of every send, listener and browser API), not from REA's data-flow graph.

## Observed

### A. Packages and runtime shape

1. All three packages are Manifest V2 with one background script (marked persistent in Chrome and Edge, key absent in Firefox), one content script in **all frames at document_start** for http, https, ftp and file URLs, and one web-accessible page (`captured.html`). Chrome/Edge permissions: all URLs, tabs, cookies, contextMenus, webNavigation, webRequest, webRequestBlocking, downloads, downloads.shelf, management, storage, proxy, nativeMessaging; optional notifications and system.display. Firefox: no downloads, downloads.shelf, proxy or optional permissions; adds privacy and idle; minimum version 58. — extract_artifact ev_99c14e06a2733511, ev_9628b497aebd364f, ev_c29dd3ae1480ebaa, `manifest.json`.
2. REA parses all five scripts of each package with no parse failure and reports 53 findings each; its counter of visited syntax nodes is 11,363 (Chrome), 11,254 (Edge), 11,242 (Firefox). In the Chrome package the semantic phase was refused for `background.js` and limited for `content.js` and `document.js`. — analyze_javascript_application ev_c6d2bb5904a4a9a4, ev_7b7a6370a4604ab8, ev_3170eebaef30395a; inspect_analysis_view ev_01937bd02a5ee62f.
3. Windows only: the background controller is created only when the platform reports `win` (otherwise only the toolbar icon is greyed), and the content script exits unless the platform string starts with `Win` and the document element is `html`. — extract_artifact ev_99c14e06a2733511, BG @56363, CT @7.
4. One source is built for all browsers and branches at run time on user-agent flags (legacy Edge, Edge, Firefox, Opera, Yandex) and on brand probes (Brave object, an installed "Epic" extension id, UA client hints). Brand/version and engine/version strings are built and sent to the app. — extract_artifact ev_99c14e06a2733511, BG @824-1062, @56418-57046.
5. At startup the background injects the content script into already open http(s) tabs, and later into about:blank sub-frames. Tabs that were open before the first connect are flagged; if the page then reports at least one `video` element, the tab is **reloaded once** when it is next activated, its window is focused, or the toolbar button re-enables it. — extract_artifact ev_99c14e06a2733511, BG @28214-28503, @36918, @27206, @27070-27169; CT @13724-13902.

### B. Connection to the app (Q1)

6. Three endpoints are tried in a fixed rotation: WebSocket to `127.0.0.1:1001`, WebSocket to `0.1.0.1:1001`, then native messaging host `com.tonec.idm`. The WebSocket URL carries a client id (`cid`) and nine random digits (`rnd`) and requests sub-protocol `plugin.v3.internetdownloadmanager.com`. — extract_artifact ev_99c14e06a2733511, BG @1342, @15714-16250.
7. A WebSocket attempt is abandoned after 1500 ms. A native port is assumed open on the next event-loop turn (zero-delay timer), with no confirmation step. — extract_artifact ev_99c14e06a2733511, BG @15988, @16217.
8. Handshake, message type 2, revision 5: integers are extension protocol number 105, second number 76, capability value 1031 (1028 on Opera/Yandex), 0, 0x01010903, client id, 0, manifest version; flags 1024 (0 on Opera/Yandex); fields 112 brand/version, 113 engine/version, 116 UI language, 125 install details as JSON (filled only in Firefox). It carries no secret and no challenge. The Edge and Firefox builds send only the first six integers (no manifest version). — extract_artifact ev_99c14e06a2733511, BG @16252-16576; ev_9628b497aebd364f `edge/BG` @16584; ev_c29dd3ae1480ebaa `ff/BG` @14389.
9. Handshake answer, type 3: int 0 app protocol number, int 4 screen DPI, int 5 packed app version (text form `vX.YbZ` in field 13 as fallback), int 6 client id, int 8 zoom percent. It resets the retry counter, starts the loopback probe (item 14), stores the client id and, when DPI or zoom is present, sets a scale factor and re-announces browser windows. On Chromium a factor below 1.245 is treated as 1. — extract_artifact ev_99c14e06a2733511, BG @31210-31452, @51195.
10. Version negotiation is by threshold on the app's protocol number, inside the extension: 9, 10 (DASH manifests), 16 (time format), 92 (reply length, client id), 94, 99 (binary/base64 payloads), 101 and 105 (site adapter keys). — extract_artifact ev_99c14e06a2733511, BG @17300, @17350, @31305, @31317, @43904, @49750; CT @5549.
11. Framing is a text protocol: literal `MSG`, sequence number, type, layout revision and flags joined by `#`; then integers each introduced by a colon; then fields introduced by a comma as `number=value`; a semicolon ends the message. Text values are length-prefixed in UTF-8 bytes; booleans are 0/1; null fields are omitted; several messages may follow each other in one transport frame; the header must fit in the first 50 characters. Any parse error drops the connection. — extract_artifact ev_99c14e06a2733511, BG @6252-7205 (build), @7722-9022 (parse), @17006 (drop).
12. Payload encoding depends on transport and protocol: one JSON string per message over native messaging, one binary Blob over WebSocket. Byte payloads (POST bodies, blobs) are base64 (marker `%`) on native with protocol >= 99, raw bytes (marker `/`) on WebSocket with protocol >= 99, otherwise a byte-per-character string. Inbound text fields are read as UTF-8. — extract_artifact ev_99c14e06a2733511, BG @6513-7205, @17242-17565, @17166-17239.
13. Flag bit 1 on an outgoing message means "reply wanted"; it is kept in a map keyed by sequence number. A reply is type 1 with the original sequence number as int 0 and is dispatched as the original type. Unknown inbound types with bit 1 set are acknowledged with an empty type 1. — extract_artifact ev_99c14e06a2733511, BG @17540, @31137-31199, @33622-33654.
14. Loopback HTTP side channel: after the handshake, and again whenever the browser proxy changes, the background probes `http://127.0.0.1:1001/status/204+IDM` (the WebSocket host, or 127.0.0.1 when on native) with a 1 s limit. A 204 answer enables (a) that URL as a "do nothing" redirect target and (b), except in Firefox, `http://.../client/<client id>` as a **synchronous** command endpoint: the message is POSTed with `?seq=n` by a blocking XHR and the verdict is read from response header `x-idm-status` (3 = app takes it). No time limit is set on that blocking call. — extract_artifact ev_99c14e06a2733511, BG @14508-14911, @17383-17442, @43981-44285, @14053.
15. Reconnect: the three endpoints are tried back to back; after each failed round the wait is 5 s x round number; attempts stop when the round number reaches 120 (360 attempts, 35,700 s of waits). After a successful handshake the counter restarts. Nothing else restarts the loop; the toolbar button does not. — extract_artifact ev_99c14e06a2733511, BG @16902-17003, @31217, @11117-11302.
16. On disconnect the extension forgets pending replies, removes all capture listeners, the content-script connect listener, the proxy and navigation listeners, restores the browser download shelf if it had hidden it, and shows the error state on the toolbar. It does not tell content scripts or injected page code to unhook. — extract_artifact ev_99c14e06a2733511, BG @16785-16889, @12550-12691, @13433, @52020.
17. App missing: after exactly one failed round a welcome tab opens with `error=1` (suppressed when the browser said the native host does not exist and the user had pressed "Close Page" once); the icon is greyed with badge `X` and tooltip `[ERROR]`; context-menu commands show an alert listing likely causes (old app, integration disabled, VPN/proxy blocking local connections, antivirus). A missing native host is recognised from three browser error phrases. Because listeners are absent, the browser downloads normally. — extract_artifact ev_99c14e06a2733511, BG @2689, @16934, @50060-51193, @11359-11827, @20115, @51691, `_locales/en/messages.json` (`cannot_contact_idm`), `welcome.js`.
18. There is no keep-alive timer: no interval timer exists, and the nine one-shot timers are for connect timeout, reconnect, panel and welcome-tab delays and notifications. The only liveness primitive is inbound type 100, which is echoed. — extract_artifact ev_99c14e06a2733511, BG timers @15988, @16217, @16957, @23487, @23949, @25766, @33901, @38041 (ninth out of scope), @33577; zero occurrences of `setInterval`.
19. The app assigns a client id. It is stored in `storage.local` key `client` and duplicated as cookie `idmwebext_cid` on the vendor home page (far-future expiry) so that it survives loss of extension storage. — extract_artifact ev_99c14e06a2733511, BG @49164-49464, @49729-50058.
20. Minimum app version is compiled in per build: 6.42.7 (Chrome), 6.41.7 (Firefox), 6.37.7 (Edge). With an older app the welcome page shows an update notice and URLs handed over get an internal scheme prefix (`idmdwnlmfv4://` Chrome, `idmdwnlmfv3://` Firefox, `idm0x00000001` Edge) except for FTP and vendor URLs. — extract_artifact ev_99c14e06a2733511 BG @51279, @53171-53333; ev_c29dd3ae1480ebaa `ff/BG`; ev_9628b497aebd364f `edge/BG`.
21. Message inventory: the extension sends 16 types (1, 2, 5, 6, 7, 8, 9, 10, 13, 14, 15, 16, 19, 21, 23, 100) at 26 send sites and handles 14 (1, 3, 4, 5, 6, 8, 11, 12, 13, 18, 20, 22, 24, 100), in all three builds. Edge has the same 26 sites; Firefox has the same 16 types at 25 sites (no downloads-API hand-over). Layout revision is 2 for types 1, 6, 7, 19, 23 and for 14 inside a batch, 5 (Chrome) or 3 (Edge, Firefox) for type 2, and 1 for the rest. Full tables are in the data section. — extract_artifact ev_99c14e06a2733511, BG @31083-33654 (dispatcher) and all send sites; ev_9628b497aebd364f; ev_c29dd3ae1480ebaa.
22. Content scripts talk to the background over one long-lived port per frame (names `top`/`sub` with optional `:retry` and `:file` suffixes that the background ignores); 19 inbound opcodes and 8 outbound opcodes. — extract_artifact ev_99c14e06a2733511, BG @29310-31079, CT @4878-5527; trace_application_feature ev_c04d934d9c681935, ev_8499b5155a460d1d.

### C. Which requests are observed and how the decision is made (Q2)

23. Listeners registered after settings arrive: `onBeforeRequest` for ftp frames (**blocking**); `onBeforeRequest` for http/https (**non-blocking**, with request body); `onBeforeSendHeaders` (blocking, request headers, plus extra headers on Chromium >= 72 except "Epic"); `onHeadersReceived` (blocking, response headers); `onResponseStarted`; `onErrorOccurred`; `onBeforeRedirect` (Firefox, frames only). Also `webNavigation` onCreatedNavigationTarget / onCommitted / onHistoryStateUpdated, `tabs` activated/updated/removed/attached, `windows` created/removed/focus/bounds, and, only in full-capture mode on Chromium, `downloads` onCreated / onDeterminingFilename. Not used: authentication, redirect (Chromium) and completed events. — extract_artifact ev_99c14e06a2733511, BG @9788-10500, @12099-12506, @12550-13427.
24. Resource types watched: main and sub frames, object, image, XMLHttpRequest, other, media and object-subrequest where the browser defines them, and `fetch` only on legacy Edge. Scripts, styles, fonts, pings, beacons and WebSockets are never seen. "Sub-resource" in the rules below means object, image, XMLHttpRequest, media (and `other` only where the browser has no media type). On Chromium, type `other` is treated as a browser-initiated download, not as a sub-resource. — extract_artifact ev_99c14e06a2733511, BG @1389-1530, @57093-57380, @45644, @46190.
25. A request is tracked only if: method GET or POST; scheme http, https, ftp or ftps; it is not the loopback 204 URL; and it belongs to a frame with a connected content script, is itself a frame navigation, has no tab, is of type `other`, or continues a tracked request id. A POST is ignored altogether when its raw body contains anything but plain bytes (a file part) and no form data was reported. — extract_artifact ev_99c14e06a2733511, BG @3292, @45320-45973.
26. Tab-less requests (service workers) are attributed to a frame by comparing the `Referer` header with the URLs of connected frames. Prerendered frames reported as the outermost frame are mapped to frame 0. — extract_artifact ev_99c14e06a2733511, BG @45660, @45503, @46960-47040.
27. Modifier keys: each frame reports key down/up for Shift, Ctrl, Alt, Insert, Delete and left mouse button; the background keeps a bit mask (1, 2, 4, 8, 16, 128). The app supplies two masks: all bits of the "force" mask down -> capture; all bits of the "prevent" mask down -> never capture. Window blur or loss of the frame clears the mask. — extract_artifact ev_99c14e06a2733511, BG @3261, @25478-25644, @31693-31705, @38601-38783; CT @18367-19206; ev_fdba4ac1eae27fb2.
28. The toolbar button toggles integration for the current tab only; the tab is re-enabled automatically when its top frame moves to a different host name. — extract_artifact ev_99c14e06a2733511, BG @11117-11348, @35445-35542.
29. Stage 1 (request start). In order: prevent-mask held, tab disabled or integration flag off -> mark as "leave"; force-mask held -> continue; sub-resource while setting flag "ignore sub-resources" is on -> leave; host in exclusion list 9 or address in exclusion list 19 -> leave; FTP (when encrypted or the clear-text flag is set): take if the extension is in capture list 1 (in full-capture mode: unless it is in list 20), but not for directory URLs or paths matching list 21; everything else continues. — extract_artifact ev_99c14e06a2733511, BG @39244-39551.
30. Stage 2 (before headers are sent). Force-mask -> capture (action 3). Address rules (item 31). Then, using the URL extension **only if the URL has no query string** (or a name came from a clicked link's `download` attribute): object/image with extension in list 2 -> leave; sub-resource with extension in list 4 -> leave. If the browser is Firefox or the synchronous channel is up, **and** the request is encrypted (TLS, or through an HTTPS proxy) or the clear-text flag is set: media extension (list 3) on a sub-resource -> wait for headers; otherwise extension in list 1 -> capture now (action 1, reason bit 8). — extract_artifact ev_99c14e06a2733511, BG @39553-40499, @47274-47357.
31. Address rules (setting 18) are ordered URL patterns with letter flags: G/P restrict to GET/POST, D to encrypted requests, S allows sub-resources, X excludes frames, V/A/C mark a media class, H suppresses the panel, T takes the type from the path; a default type may follow `#`, and the pattern may contain captured parts for file name and type. A G/P mismatch ends rule evaluation and the normal tests continue; an unmet S, X or D condition, or H on a media-class rule, means leave. A media-class match re-labels the request as media; a non-media match captures immediately (reason bit 0x1000000) if the resulting type is in list 1, or if no type results and the rule captures no name or type. Letter R is accepted by the rule syntax but tested nowhere. — extract_artifact ev_99c14e06a2733511, BG @2354, @39702-40326, @58408-59482.
32. Stage 3 (response headers), gates: redirect statuses 301, 302, 303, 307, 308 are only reported to the app (action 6); any status other than 200, 206, 304 -> leave; an HTML response in a frame that is not an attachment -> leave (reported as content if the URL belongs to a site adapter); a request marked "leave" earlier stops here if it is not a sub-resource; in full-capture mode an attachment in a frame -> capture. — extract_artifact ev_99c14e06a2733511, BG @2608, @40509-40892.
33. Type derivation, in order: extension of the `Content-Disposition` file name (or the `name` parameter of `Content-Type`); a name without extension outside sub-resources -> leave; URL extension equal to the MIME subtype; a built-in table of 103 MIME types to extensions; list 10 marks MIME types that must not be trusted; an attachment in a frame, or an unknown MIME type with a non-web-page extension, accepts the URL extension. HTML/CGI/PHP/ASP/JSP-style extensions are not accepted for unknown MIME types. — extract_artifact ev_99c14e06a2733511, BG @2205, @3381-6252, @40898-41372.
34. Final rule: sub-resource with type in list 3 -> media (panel); else sub-resource with type in list 4 -> leave; else, if not marked "leave", type in capture list 1 -> capture (action 2). So the decision to take a download is always "type is in list 1", for page downloads and sub-resources alike; the panel is suppressed if the request host or the top page host is in list 11 or the address rule had H. — extract_artifact ev_99c14e06a2733511, BG @42324-42780.
35. File name parsing accepts quoted, single-quoted and bare values, percent-encoding, and RFC 5987 `name*` values, preferring UTF-8 ones. The header is first split at every semicolon, including those inside quotes. The name is forwarded only when `Content-Type` has no charset or UTF-8. A numeric suffix after the extension (`.zip.1`) is ignored when reading the extension. — extract_artifact ev_99c14e06a2733511, BG @2517, @41015-41099, @42697, @54259-55006.
36. POST: raw byte bodies are forwarded as bytes; form data is re-encoded as urlencoded or as a synthetic multipart body (boundary from the request header or generated) that keeps only names and values. A POST without readable body (or with a reported body error and non-zero length) is dropped from tracking. — extract_artifact ev_99c14e06a2733511, BG @45825-45973, @47120-47257, @55009-55724.
37. Redirect chains keep the first request's id, force/prevent state, frame, original URL, original headers, original body and (Firefox) original proxy. Firefox turns POST into GET after 301/302/303. — extract_artifact ev_99c14e06a2733511, BG @2642, @45751, @46371-46508.
38. There is **no size threshold** for capture. `Content-Length` is read only to ignore ASF of 102,400 bytes or less (with an ad-server `Server` value also ignored) and for POST sanity; `Range`/`Content-Range` are not interpreted (206 is treated like 200). — extract_artifact ev_99c14e06a2733511, BG @42175-42309, @47187; zero occurrences of `Range`.
39. Images are never captured by extension or force rules (they start marked "leave") and a response with an image MIME type drops the record; an `image` request whose MIME is not an image can still be seen as media. — extract_artifact ev_99c14e06a2733511, BG @45631, @46211, @48447-48528.
40. Force mode has no resource filter other than images: while the force mask is held, sub-resource requests (XHR, media) are also captured before headers. — extract_artifact ev_99c14e06a2733511, BG @39310, @39570-39592.
41. Exclusion lists, the per-tab switch and the integration flag only block automatic capture. A sub-resource marked "leave" still runs the media test at stage 3 and can produce a media notification (the panel is then created hidden in a disabled tab); only the prevent mask stops that. — extract_artifact ev_99c14e06a2733511, BG @46738-46798, @40853, @42324-42400, @23919.
42. Private windows: the only use is asking whether private-mode access is allowed, to show a hint on the welcome page. No private-mode marker is sent to the app. — extract_artifact ev_99c14e06a2733511, BG @49657, @50216, @50669 (the word occurs twice in each build: the permission query and the page parameter).
43. Full-capture mode (Chromium, top bit of settings int 3): the download shelf/bubble is hidden; every new http/https/ftp download, including those started by other extensions, is paused on creation; when the file name is being determined it is sent to the app (type 13, flags 129, with size, MIME, suggested name, referrer, cookies, final and original URL); reply 3 cancels the browser download, anything else resumes it. There is no timer for a missing reply. Blob and data URLs are outside the scheme table. — extract_artifact ev_99c14e06a2733511, BG @12550-12805, @22030-23196, @32963.
44. A response whose status line is 204 and contains ` IDM ` is treated as "already taken elsewhere" and cancelled. — extract_artifact ev_99c14e06a2733511, BG @48341-48378.

### D. What is handed over (Q3)

45. Capture/media/content message (type 13): integers are request id, frame-port id, time, HTTP status, protocol class (1 http, 2 ftp), action, tab id, frame id. Message flags: 1 reply wanted, 0x10 sub-resource, 0x20 site-adapter content, 0x800 main frame, 0x1000 sub-frame, 0x2000 download not tied to a page load. — extract_artifact ev_99c14e06a2733511, BG @42782-43408.
46. Its fields: 6 URL (fragment removed unless `#!`), 17 URL before redirects, 12 status line, 11 all request headers, 13 all response headers, 18 headers of the pre-redirect request, 14 body, 19 pre-redirect body, 4 derived type, 100 file name, 129 ms between request and response, 8 reason bits, 122 proxy, 55 pre-redirect proxy (Firefox), 7 URL of the top page (omitted for a main-frame HTML report). — extract_artifact ev_99c14e06a2733511, BG @43408-43978, @53171.
47. Only when no request headers were seen for an http(s) request does the extension query the cookies API; the message then carries 50 referrer (nearest non-blank frame URL up the frame tree), 51 cookies and 54 user agent. When headers were seen, cookies, referrer, user agent and authorization travel inside field 11 as the browser exposed them, and a missing Cookie header is not filled in. The branch is the same in all three builds. — extract_artifact ev_99c14e06a2733511, BG @42845-42939, @43601-43725; ev_9628b497aebd364f `edge/BG` @42706; ev_c29dd3ae1480ebaa `ff/BG` @38803.
48. Cookies are read by URL only (plus a first-party-isolation switch in Firefox); no store id, container id or partition key is ever passed. The app can also ask for cookies of any URL (type 24; a flag excludes session cookies) and gets them with the panel reply when it asks. — extract_artifact ev_99c14e06a2733511, BG @53617-53883, @33970-34132, @34893; zero occurrences of store/partition keys in all three builds.
49. Link commands (type 14, or type 15 header plus n x type 14): URL, frame URL as referrer, top page URL, `download` attribute, link text, cookies per link, user agent, proxy; the batch header adds page title and the page's own cookies. — extract_artifact ev_99c14e06a2733511, BG @19300-20092.
50. Proxy: Chromium reads the browser-wide proxy setting and encodes mode (direct, auto-detect, system, PAC URL, PAC text, fixed servers, per-protocol) plus bypass list as one string; PAC text over 50,000 characters is dropped to "system", shorter text is down-levelled for old script engines. Firefox uses the per-request proxy (type, host, port, remote-DNS mark) and **appends the `Proxy-Authorization` value**. The app can query it (type 20). — extract_artifact ev_99c14e06a2733511, BG @13444-14506, @33358-33499, @43751.
51. Network hints in field 8: IPv4 or IPv6 server address (from the browser's reported IP), QUIC, POST. — extract_artifact ev_99c14e06a2733511, BG @43095-43246, @48545-48680.

### E. Cancelling the browser's own download (Q4)

52. Cancellation by context: main frame opened in a fresh tab -> the tab is closed; Chromium frame after headers -> redirect to an empty `javascript:` URL; Chromium type `other` or a clicked `download` link -> redirect to the loopback 204 URL or, without it, `captured.html`; legacy Edge and Firefox < 56 -> `captured.html`/204; anything else -> plain cancel. — extract_artifact ev_99c14e06a2733511, BG @44295-44632; ev_c29dd3ae1480ebaa `ff/BG` @40193-40530, @51569.
53. On Chromium a capture decided before headers does **not** stop the browser's request: the record is only marked and the request is cancelled when its response headers arrive. — extract_artifact ev_99c14e06a2733511, BG @44201-44240, @48341-48378.
54. Who waits for the app: Chromium with the synchronous channel gets a verdict (3 takes, another non-zero leaves the browser alone, missing header falls back to the normal transport); Chromium without it treats "message posted" as "taken" and asks for no reply; Firefox asks for a reply on every capture. — extract_artifact ev_99c14e06a2733511, BG @43219-43266, @43981-44285; ev_c29dd3ae1480ebaa `ff/BG` @39147.
55. Firefox suspends the request with a promise that is settled only by the app's reply (type 13, verdict 3 = cancel) or by a request error. No timer is created for it and the disconnect routine does not settle open promises. — extract_artifact ev_c29dd3ae1480ebaa, `ff/BG` @39904-40183, @14544-14960, @40530-40588.
56. `captured.html` is a static notice ("transferred to IDM", with host name if given). With the `back` parameter in a top frame it goes back in history or asks the background to close the tab. — extract_artifact ev_99c14e06a2733511, `captured.html`; BG @53343, @10925-10987.
57. Pages cannot load extension resources: on Chromium >= 63 a blocking listener on the extension's own origin cancels any request from a tab not started by the extension, except the two HTML pages when their URL carries a random token generated at each start, or when the app's debug bit is set. — extract_artifact ev_99c14e06a2733511, BG @1647, @10482, @45139-45300.
58. `debug.js` is injected into pages only when the app sets debug bit 30: it replaces console log/dir and disables console table/clear so that pages cannot detect open developer tools through console tricks, and skips Cloudflare challenge pages. In the Chrome build its own-property helper is a renamed, undefined member, so part of the test always fails. — extract_artifact ev_99c14e06a2733511, `debug.js`, BG @31510, @19138; CT @13220.

### F. Media detection (Q5)

59. Recognition is type-list driven: a sub-resource whose derived type (item 33) is in app list 3 is media, whatever its size. For manifests the URL extension MPD/M3U8/F4M is accepted even when the MIME table disagrees. Address rules V/A/C and site adapters add URL-pattern recognition. — extract_artifact ev_99c14e06a2733511, BG @2258, @41227-41290, @42324.
60. Media and content are announced once, at response start, as type 13 action 4 (media) or 5 (content), with all headers. — extract_artifact ev_99c14e06a2733511, BG @48901-49113.
61. Manifests: M3U8, F4M and (app protocol >= 10) MPD mark the request for a **content copy**. TS/TSV/TSA types come from `video/mp2t` and `audio/mp2t`; M4S is accepted only for one site class; F4F only for the first fragments. POST manifests are copied only if the body is known. — extract_artifact ev_99c14e06a2733511, BG @42032-42175, @42538-42656, @41798.
62. Content copy: the app answers the type-13 report; if it wants the body the background repeats the request itself with XHR (same method, body and headers; forbidden header names are sent with an `x-idm-` prefix and renamed back in the blocking header listener; 10 s limit) and returns text or blob as type 16. — extract_artifact ev_99c14e06a2733511, BG @32923-33352, @39047-39230, @47630-48054.
63. Site adapters are data-driven: type 18 sends, per site id, host patterns (101), a page/URL pattern (102) and numbered values 111-149; a fixed table in the extension says which values are URL patterns for the background, which go to the content script and whether the page hook is injected. Values are regular expressions, or DOM paths in a small path language (closest, descendant, all, attribute, text, alternative, negation, parent steps). The content script has compiled-in defaults for the known classes, some of them letter-rotated. — extract_artifact ev_99c14e06a2733511, BG @2892-3242, @19161-19280, @31892-32193; CT @2358-4836, @5530-7407, @24908-25901, @26520.
64. Site classes by behaviour: (1) large video platform, literal `youtube`: media id from page URL, player configuration values and player-script fragments selected by app-supplied expressions are sent as type 19, XHR **and** fetch hooks, inline page data, preview player handling; (2) social feed with a lazily mounted feed: observers find each `video`, media id from a data attribute, post link or page property, inline script data, XHR hook; (3) video host, literal `player.vimeo.com`: id from URL, player container path; (4) photo/reel network: observers on several feed layouts, poster URL or a framework-internal property as key, XHR hook; (5) opening tag of one element sent as content; (6) URL pattern for content copy only; (generic variant) any app-defined site with one URL pattern, one extraction expression and a title path, XHR hook. — extract_artifact ev_99c14e06a2733511, BG @2892-3242, @41399-42029; CT @19614-24727; ev_a27dfa2b482a5319.
65. Page hook (`document.js`): inserted as a `script` element with a base64 `data:` URL, removed on load; only in frames whose document URL matched a site pattern, for classes 1, 2, 4 and the generic variant. It wraps XHR open/send/setRequestHeader and fetch for URLs matching the site pattern. Page and content script exchange window messages with integer tags `IDM1` to `IDM5`; the only check is that the message origin equals the page origin. — extract_artifact ev_99c14e06a2733511, DOC whole file, CT @8140-8415, @13383-13423, @24729-24907; ev_5e9627b8289c67a3, ev_e572800c98910959, ev_fcefcf6d6db5cc64, ev_2f18e6649ad2c365.
66. Hook limits: the XHR hook reads the text body at load end and swallows the exception raised for binary response types, sending nothing; the fetch hook wraps only text and JSON reading, so streaming, arrayBuffer, blob and clone paths yield nothing; a failed fetch (not ok) yields an empty notification. Workers are not hooked. — extract_artifact ev_99c14e06a2733511, DOC @564-675, @1034-1383.
67. Correlation trick: the page hook adds a private media type `application/vnd.t1c.<id>` to the request's `Accept` header; the blocking header listener recognises it, links that id to the browser request id and removes it before sending (only for frames flagged as site-adapter frames). For requests marked for hooked content a response header `x-idm-request-id` is added; no shipped script reads it. Such a record stays open while that mark is set; the mark is cleared only when hooked text (or an empty report) arrives, or by the routine that ends a content copy. — extract_artifact ev_99c14e06a2733511, BG @2384, @47377-47602, @48798-48879, @38892-38986, @39047-39089, @42548, @44747; DOC @70-120, @481, @736-937.
68. The content script can ask the page context to read a property path (including framework-internal objects found by wildcard) from an element or from window and returns the value; used to obtain media ids and one session value. One class also reads one sessionStorage entry whose key is a hash of a page value. — extract_artifact ev_99c14e06a2733511, CT @7791-8137, @14817-14906, @21184-21434; DOC @1384-1584, @2358-2818; ev_a27dfa2b482a5319.
69. Inline scripts matching an app-supplied pattern, or one element's markup, are sent to the app as content (type 16) with the page title. — extract_artifact ev_99c14e06a2733511, CT @7622-7789, @20527, @24581-24727; BG @38786-38890.
70. For site classes 1-4 the content script announces players proactively (type 23): element id, `src`, a synthetic media URL (`idmrs://site/tag/id`) and the media id; a second element with the same media id in the frame is ignored. Elements are tagged with attribute `__idm_id__`; the id is the port number shifted by 13 bits plus a counter. — extract_artifact ev_99c14e06a2733511, CT @8539-9336; BG @23205-23313; ev_bd67ff3f43868119.
71. Single-page navigation is detected with the history-state event; query changes that keep the same media (two special-cased URL shapes) do not reset panels, other changes drop or hide the frame's panels and re-run the adapter after the title settles (1 s, or 3 s after such a navigation). — extract_artifact ev_99c14e06a2733511, BG @35130-36126; CT @13499-13665, @18065-18255.
72. Not present in any of the three builds: use of Media Source, EME/key systems, blob URLs, object URLs, text tracks, picture-in-picture, shadow roots, worker hooks, any quality or resolution label, and any subtitle-specific logic other than MIME/extension entries (VTT, SRT, TTML, TTML2, DFXP). — extract_artifact ev_99c14e06a2733511, ev_9628b497aebd364f, ev_c29dd3ae1480ebaa (literal absence checks on background.js, content.js, document.js; MIME table BG @3381).

### G. The download panel (Q6)

73. The extension draws nothing in the page. The only element the content script creates is the temporary script/img used for injection; there is no HTML insertion, no style sheet, no shadow root. It reports geometry and the app draws. — extract_artifact ev_99c14e06a2733511, CT @24745-24868 (single createElement and single appendChild), messages 7, 9, 10, 12.
74. Placement is app-driven: inbound type 12 carries URL, pre-redirect URL, page/referrer URLs, request id, port id, tab id, frame id or port id, existing panel id and a query kind. The background finds the frame (by request id, by a ring of the last **30** sub-resource URLs, by known element sources, by URL, finally by querying tabs), then asks that frame for the element. Kinds 1 and 2 are classification queries answered from lists 3 and 4. — extract_artifact ev_99c14e06a2733511, BG @17567-18421, @32502-32916, @34156-34756, @46611-46728.
75. Element choice in a frame: exact `src`/`data`/`source` match, then known media URL/id; otherwise the focused media element or the one under the last mouse-up position, then an element whose source equals the page URL, then the largest visible element with plausible aspect (height < 1.35 x width, width < 3 x height), then the first visible one, then a hidden video. Objects/embeds with text or image types are skipped. — extract_artifact ev_99c14e06a2733511, CT @9338-10660.
76. Geometry: bounding box in CSS pixels, clipped by a few overflow-hidden block ancestors; videos under 15x10 px, zero-size audio, zero opacity, hidden or off-document elements report "no rectangle"; the fifth value is devicePixelRatio. — extract_artifact ev_99c14e06a2733511, CT @8418-8537, @10892-12225.
77. Occlusion and sticky bars: after an intersection change the element at the centre point is tested for an opaque cover; a full-width fixed header (opacity >= 0.95, above a quarter of the viewport) is measured and its height sent so that the panel can avoid it. — extract_artifact ev_99c14e06a2733511, CT @12227-12495, @12778-13185.
78. Frames: a sub-frame's panel is placed by asking each ancestor frame for the rectangle of the iframe element (by exact frame id in Firefox, by matching `src` elsewhere); rectangles are offset and clipped into the top frame; without a match the panel falls back to a tab-level position. Blank frames forward the query to the parent. — extract_artifact ev_99c14e06a2733511, BG @23685-23890, @24627-24775, @27458-28107; CT @10663-10890, @14076.
79. Window mapping and DPI: the viewport's offset in the window is **estimated** from window size minus tab size: equal side borders up to 16 px, the remainder as a right sidebar (left on Firefox/Opera), top chrome accepted only between 50 (20 for popups) and 150 px (220 on Firefox), defaults 66 / 69 / 77. Offsets and link-panel coordinates are multiplied by one scale factor from the app (handshake, or per window in types 5/6). Windows are announced (type 6) with size, position and title; the app returns a window handle. — extract_artifact ev_99c14e06a2733511, BG @1117-1146, @24254-24451, @26166-27058, @28506-28645, @37347-37475, @31364-31450.
80. Updates: mouse, scroll, resize and blur listeners per frame; resize, intersection (threshold 0.2) and style/child observers per element, debounced 200 ms; scroll or resize hides the tab's panels and re-shows them after 500 ms; tab switch, fullscreen, tab detach and navigation hide or close them; 3 s after first placement positions are refreshed. — extract_artifact ev_99c14e06a2733511, CT @1580-2270, @8835-9188, @17076-18063; BG @24856-25412, @25646-26152, @38354-38599; ev_d0b86b77827dc10d, ev_0da5e6cf84c284fa.
81. The answer to type 12 says element found / tab-level / none, shown or hidden, window, element and tab ids, title with priority, and cookies if asked; type 9 then updates the rectangle (left, top, right, bottom, pixel ratio, sticky height) and type 8 hides (64) or closes (32). — extract_artifact ev_99c14e06a2733511, BG @23570-24252, @24454-24806, @34787-35050.
82. Titles come with a priority: site-specific path 200, detached-view attribute 130, main page title 80, title read from a sub-frame 90, Open Graph title 70; a leading counter in parentheses and the site name suffix are stripped. — extract_artifact ev_99c14e06a2733511, CT @1513, @12497-12768, @14535-14752.

### H. Menus and selection (Q7)

83. Menu entries: "Download with IDM" on links, images, videos; the same on page, frame, editable (downloads the page itself); "Download selected links" on selections; "Download all links" on page, frame, editable; on Chromium "Transfer download to IDM" on `chrome://downloads`. Two app flags enable the first group and the "all" entry. The menu is rebuilt on every settings push. — extract_artifact ev_99c14e06a2733511, BG @11830-12092, @60395-60738, @31651-31672.
84. A link command first asks the frame for the link's `download` attribute and text, then fetches cookies and sends type 14. Media elements with non-network sources (blob/data) are refused. The downloads-page entry looks the item up, erases it from the browser list if unfinished and reuses its referrer. — extract_artifact ev_99c14e06a2733511, BG @20096-20634, @20762-20912, @21957; CT @14187.
85. Link harvest runs in every frame, including same-origin frames without `src`: anchors, image-map areas, images; for "all" also iframe sources, URLs found by a Unicode-aware pattern inside script text and image click handlers; for "selected" only nodes in the selection plus plain-text URLs in the selection and in text areas. Each entry has a source class (text 1, link 2, image 3, iframe 4, script 5), `download` name and text; images carry the prefix `<<<=IDMTRANSMITIMGPREFIX=>>>` in their text. Only http, https, ftp and ftps. De-duplicated per frame, not across frames. Audio, video, source, srcset and shadow content are not harvested. — extract_artifact ev_99c14e06a2733511, CT @14956-16941; BG @20937-21943; app-side prefix literal search_strings ev_ac39ead40ce5bb2c 0x68f50c.
86. Selection panel: a mouse drag that creates a new non-empty selection makes every frame count matching links (optionally limited to host list 12); if any, the app is told the pointer position and count (type 10); its click (type 11) sends all selected links; the next mouse down closes it. — extract_artifact ev_99c14e06a2733511, CT @18464-18938, @15158; BG @20937-21734, @32430, @30692, @23316-23368.
87. Firefox >= 63: the "selected" entry is shown or hidden while the menu opens, depending on whether the selection contains links. — extract_artifact ev_99c14e06a2733511, BG @9878, @10699, @21755-21843; ev_c29dd3ae1480ebaa.

### I. Settings and local state (Q8)

88. Settings arrive as type 4 and may be pushed again at any time: int 0 force mask, int 1 prevent mask, int 2 app version, int 3 feature bits (31 full-capture, 30 debug); flags 0x2 ignore sub-resources, 0x20 selection panel, 0x40 integration on, 0x100 and 0x200 menu groups, 0x400 also act on clear-text at URL stage, 0x800 expose controller for debugging; fields 1, 2, 3, 4, 9, 10, 11, 12, 18, 19, 20, 21 (meaning in the data section). — extract_artifact ev_99c14e06a2733511, BG @31467-31886.
89. Pattern languages: `|`-separated lists with `?` and `*` (case-insensitive, anchored, dot literal); host lists add `~` for optional sub-domains; path list 21 distinguishes `*` from `**` and is case-sensitive; address lists 18/19 allow a scheme wildcard, a `~` sub-domain, optional query and (18) the flags of item 31. An empty or invalid list never matches. — extract_artifact ev_99c14e06a2733511, BG @57912-58396, @58408-59482.
90. Nothing from the app's settings or adapters is stored locally; they live in memory until the next connect. — extract_artifact ev_99c14e06a2733511, BG @31467-32206; the only local-storage writes are @10821, @10948, @49912, @50266, @50421, @51513.
91. Local storage keys: `client` (id), `version` (last seen extension version), `silent` (suppress the error page), `consent` (Firefox), `lastupt` (out of scope). Cookies on the vendor home page: `idmwebext_cid`, and in Firefox `idmmzcc3_uri`. — extract_artifact ev_99c14e06a2733511, BG @49164-50058, @50266-50421, @10801.

### J. Special permissions (Q9)

92. `proxy`: read only (current value and change event), to tell the app how the browser reaches the network and to re-probe the loopback channel. — extract_artifact ev_99c14e06a2733511, BG @12155-12205, @13444-14053.
93. `management`: (a) self-uninstall when the user declines consent; (b) brand detection through one known extension id; (c) on Edge, if both the Edge-store and the Chrome-store variants are present, one disables the other. Both ids are also literals in the app. — extract_artifact ev_99c14e06a2733511, BG @11049, @56266, @57426-57705; search_strings ev_105564c6fe211788 0x680004, 0x680028.
94. `cookies`: cookie strings for captured URLs, link commands, the page of a batch and app queries; plus the client-id backup cookies. — extract_artifact ev_99c14e06a2733511, BG @49588, @49812, @49953, @53617.
95. `privacy` (Firefox): only reads first-party isolation, to decide whether cookie queries must name a first-party domain. `idle` (Firefox): after 15 s idle, re-focus the open consent window. — extract_artifact ev_c29dd3ae1480ebaa, `ff/BG` @50890, @45978, @34192.
96. `externally_connectable` names two vendor domains, but no external-message or external-connect listener exists in any build; welcome and captured pages use internal messages 38 (close tab), 42 (consent given), 43 (uninstall). — extract_artifact ev_99c14e06a2733511, `manifest.json`, BG @9998, @10893; `welcome.js`; absence checks on all builds.
97. Optional `notifications` is requested when the app sends a notification command (type 22: id, seconds, title, text). Optional `system.display` code is unreachable: its guard value starts at 0 and is set only inside the guarded routine. — extract_artifact ev_99c14e06a2733511, BG @9477, @29114-29306, @31430, @33657-33917, @59624.

### K. Build differences (Q10)

98. Protocol numbers differ per build: Chrome 105/76, revision 5, eight integers; Firefox 102/73 and Edge 101/72, both revision 3, six integers, with an extra field 114 naming the browser's native window class. The second number is always the first minus 29. — extract_artifact ev_99c14e06a2733511 BG @16428; ev_c29dd3ae1480ebaa `ff/BG` @14389; ev_9628b497aebd364f `edge/BG` near @16584.
99. Firefox: no downloads API, no proxy setting (per-request proxy instead), no synchronous endpoint, promise-based hold (item 55), container cookies not distinguished, alert shown by script injection, full-capture mode absent, extra `onBeforeRedirect`, left-sidebar assumption, URL-stage capture available for every encrypted request. — extract_artifact ev_c29dd3ae1480ebaa, `ff/BG` @11739-12214, @12700-12831, @39680-40183.
100. Consent: every package ships a welcome page containing a data-transfer consent form (URL, address, cookies, encrypted credentials, query parameters, POST data; "decline" offers removal), but the background turns it on only in Firefox: the consent flag starts as true on Chromium and is read from storage only in Firefox. On a first Firefox run it opens as a popup of 85 % of the available screen, at most 1100x900. Consent also counts as given when an earlier version is on record or when the popup cannot be opened. In the shipped Firefox build (6.42.22) listeners are registered when settings arrive without testing the flag; the newer source (Chrome 6.42.32) tests the flag or a vendor-site cookie that names the own origin of the extension. — extract_artifact ev_c29dd3ae1480ebaa, `welcome.html`, `welcome.js`, `ff/BG` @10109, @44740, @45286-46321; ev_99c14e06a2733511 `welcome.html`, BG @9359, @49285, @49448, @50060-51193, @31843; ev_9628b497aebd364f `welcome.html`.
101. Edge (Chromium) uses the same API set as Chrome (89 distinct browser API members, no difference) but an older source: no prerender handling, no charset check for names, name decoding without UTF-8, older prefixes, fewer site-adapter keys, no letter-rotated defaults. — extract_artifact ev_9628b497aebd364f, API listing and normalised comparison of `edge/BG`, `edge/CT`.
102. Version packing: browser versions are packed into 32 bits (major in the top byte) for feature tests. The Edge build lacks the unsigned conversion present in Chrome and Firefox, so for major >= 128 the value is negative; all builds wrap at major 256. The tests it feeds include extra request headers (72), resource guard (63), prerender-free frame lookup (49). — extract_artifact ev_9628b497aebd364f `edge/BG` @56580, @12860; ev_99c14e06a2733511 BG @56986, @12820, @10482.
103. Opera and Yandex: handshake flags and capabilities are reduced and the "act on clear-text" flag is forced on. — extract_artifact ev_99c14e06a2733511, BG @1878, @16428, @31600.

### L. Constructs tied to Manifest V2 (Q11)

104. Blocking webRequest is used for nine things: cancel, redirect, hold (Firefox), header rewriting of the extension's own re-requests, removal of the correlation marker, adding the response id header, guarding extension resources, FTP frames, and one out-of-scope redirect. — extract_artifact ev_99c14e06a2733511, BG @10500, @12404, @12885, @13033, @13133, @47602, @48030, @48879, @45300.
105. Page-only APIs in the background: XMLHttpRequest (asynchronous and synchronous), FileReader, window.alert, screen size, patched NodeList/HTMLCollection prototypes at load, location. — extract_artifact ev_99c14e06a2733511, BG @193-422, @1861, @7212, @14675, @17388, @42613, @44068, @50934, @51804, @57776.
106. State that exists only in memory: request, frame, window, panel, port and pending-reply maps, modifier mask, settings and adapters, reconnect counter and timers up to 595 s. — extract_artifact ev_99c14e06a2733511, BG @9024-9777, @16957.
107. Other MV2 forms: menu entries with click callbacks, `browserAction`, `tabs.executeScript` with code strings and all-frames/about:blank injection, inline script allowed by hash in the content security policy, flat web-accessible list, host access inside `permissions`. — extract_artifact ev_99c14e06a2733511, BG @11954, @9788, @28214, @30182, @51739, `manifest.json`.

## Inferred

1. The loopback WebSocket is the preferred transport and native messaging the fallback — because of the fixed order in Observed 6 and because both loopback features (side channel, blocking verdict) hang on port 1001 (Observed 14).
2. The synchronous POST exists because Chromium blocking handlers must decide immediately, whereas Firefox can return a promise — because the endpoint is disabled in Firefox and the verdict is consumed inside the blocking handler (Observed 14, 54, 55).
3. On Chromium without the loopback channel a capture is fire-and-forget: if the app refuses, crashes or shows nothing, the user loses the download silently — because the request is cancelled once the message is posted and no reply is requested (Observed 54).
4. URL-stage capture on Chromium makes the server see two requests and can consume single-use links — because the browser's request runs until headers (Observed 53) and the app issues its own with the replayed headers (Observed 45, 46).
5. Clear-text http at the URL stage is normally left to another component (a network monitor outside the browser) and the extension waits for headers — because stage 2 tests "encrypted or flag 0x400" (Observed 30), the flag is forced on only for Opera and Yandex (Observed 103), and a foreign `204 ... IDM` answer is recognised (Observed 44).
6. Media may be detected outside the extension, which then serves as a locator — because inbound type 12 can name a URL the extension never reported and includes classification kinds (Observed 74).
7. Flag 0x2 is the option text "Don't capture downloads from web-players automatically" — because it makes stage 1 leave every sub-resource (Observed 29) and that option text exists in the app (ev_ac39ead40ce5bb2c 0x697b20).
8. List 1 is the user-visible file-types list and list 3 the list of types with a download panel — because list 1 decides capture and list 3 the panel (Observed 34) and the consent text ties capture to the app's file-types option (welcome.html, Observed 100).
9. Site class 1 is YouTube and class 3 Vimeo (their names appear as literals); class 2 looks like Facebook and class 4 like Instagram — because of page-structure literals and URL shapes only (Observed 64).
10. Adapters can be repaired by the app without a store release, except for changes in code-level flow — because patterns and paths are delivered at connect time while the class switch is compiled in (Observed 63, 64).
11. Quality menus, resolution labels, stream merging and subtitle choice are entirely the app's work — because the extension forwards raw manifests, headers, page data and titles and contains no such logic (Observed 61, 62, 69, 72).
12. Final completeness marks in type 16 are index -2 with flag 0x10, while -1 marks extra fragments — because the last call of a scan carries the title and that flag (Observed 69).
13. The correlation marker can leak to web servers after the app disconnects — because the page hook stays installed and only the removed listener strips it (Observed 16, 65, 67).
14. Strict page content security policies that forbid `data:` scripts disable the page hook — because of the injection method (Observed 65); the policy effect itself is public platform knowledge.
15. A page can forge `IDM2` to `IDM5` messages: change the hook patterns, or feed text to the app under a known marker id — because the only check is origin equality (Observed 65) and the content script forwards the text unvalidated (Observed 67).
16. Any local process that listens on port 1001 first can impersonate the app and receive cookies, headers and bodies — because the extension sends the handshake with no peer verification and prefers that port (Observed 6, 8).
17. A hung app blocks browser requests on Chromium while the synchronous call is open, and on Firefox for as long as the promise is open — because neither path has a time limit (Observed 14, 55).
18. In full-capture mode a lost reply leaves a browser download paused — because no timer exists (Observed 43).
19. Cookies will be wrong or missing for Firefox containers, private windows and partitioned cookies whenever the header path is not available — because lookups carry only the URL (Observed 48).
20. Edge on Chromium >= 128 with the shipped package runs with extra request headers, the resource guard and modern frame lookup turned off — because the packed version is negative (Observed 102). Chromium then hides Cookie and Referer from the listener (public platform rule), and because headers are still seen the cookie lookup does not run (Observed 47), so handed-over requests carry neither; logins and hot-link checks can fail.
21. After about ten hours without the app (35,700 s of waits) integration is dead until the browser restarts, and reconnection late in that period can take up to ten minutes (Observed 15).
22. Panel placement is wrong with vertical tabs, side panels, docked developer tools or unusual toolbars, and on mixed-DPI monitors until the app pushes a per-window scale — because offsets are estimated from sizes with fixed limits and one factor (Observed 79).
23. Modifier keys pressed while focus is in the address bar, a PDF viewer, an extension page or before the content script loads are not seen by the extension — because only page key events are used (Observed 27).
24. Notification permission can hardly be granted — because the request is made from a message handler, not a user gesture (Observed 97); the gesture rule is public platform knowledge.
25. MV3, capture: cancel/redirect at stages 2 and 3, the Chromium verdict flow, FTP handling and the resource guard cannot be kept for a store-installed Chromium extension — because all depend on blocking webRequest (Observed 23, 52, 104). What remains available is non-blocking observation plus the downloads API (Observed 43 shows the app already has a message shape for it).
26. MV3, media: list-based detection at response start does not need blocking (Observed 59, 60); but the content copy needs header replacement (Observed 62) and the hook correlation needs marker removal (Observed 67), so both must be rebuilt (declarative header rules; correlating by URL, time and frame; or sending the body from the page hook directly).
27. MV3, process model: the synchronous XHR, FileReader, alert, screen and prototype patches cannot run in a service worker (Observed 105), in-memory maps and a 595 s reconnect timer do not survive worker shutdown (Observed 106), and settings must be persisted because they are only pushed at connect (Observed 90).
28. MV3, API forms: menu callbacks, code-string injection and `browserAction` must be replaced (Observed 107); the page hook can become a main-world content script registered at document_start, which also removes the content-security-policy weakness of Inferred 14.
29. Being detected by web pages was a design concern, yet the extension stays detectable on adapter sites — because of the resource guard and the console patch on one side (Observed 57, 58) and the DOM attribute, page-visible request properties and wrapped prototypes on the other (Observed 65, 70).

## Unknown

1. Which process serves `127.0.0.1:1001` (WebSocket and HTTP), and why `0.1.0.1` is tried. Not in IDMan.exe's string inventory (ev_8a1be17f6ac855f9). — Settled by strings/imports of the network-monitor and helper modules (brief B2) or a permitted runtime capture.
2. Meaning of the second handshake number (76/73/72), capability values 1031/1028 and constant 0x01010903. — Settled by the app's type-2 handler.
3. Default contents of lists 1, 2, 3, 4, 9, 10, 11, 12, 18, 19, 20, 21 and of the type-18 adapters at run time. — Settled by the app's option defaults/data files or a captured type 4/18 message.
4. App-side meaning of type 12 query kinds and of the reply codes 0, 1, 2, 3, 6, and of the flag combinations 17 (type 6) and 1152 (type 8). — Settled by the app's handlers.
5. Meaning of address-rule letters R and the difference between V, A and C. — Settled by the app's rule editor/defaults or documentation.
6. Identity of site classes 5 and 6 and which sites use the generic variant. — Settled by a captured type 18 message or the app's adapter data.
7. Whether the app answers a Chromium capture it refused (for example by re-opening the URL), since the extension asks for no reply. — Settled by the app's type-13 handler.
8. When and why the app sends type 100 (keep-alive or test). — Settled by the app's sender.
9. Who consumes response header `x-idm-request-id`. No shipped script does. — Settled by older packages (`IDMGCExt59.crx`, `idmmzcc.xpi`, `idmmzcc2.xpi`, `IDMOpExt.nex`, seen in the install directory but not extracted) or by the app.
10. Whether the store versions in use today are Manifest V3 and how they differ; this brief covers only the packages shipped with 6.42.35.2. — Settled by analysing the current store packages.
11. Actual on-screen accuracy and flicker of the panel, latency of the synchronous verdict, behaviour under high DPI. — Settled by a permitted runtime observation.
12. Native host manifest, allowed origins and relay behaviour. — Brief B2.
13. REA data-flow confirmation of `background.js`: the semantic pass was refused (ev_01937bd02a5ee62f, ev_ca98ffddaf5266ba). — Settled by re-running with a raised member-mutation budget on a machine with more memory.

## Data the spec needs

### Endpoints, timers, limits

| item | value | Observed |
|---|---|---|
| loopback endpoints | ws `127.0.0.1:1001`, ws `0.1.0.1:1001`; sub-protocol `plugin.v3.internetdownloadmanager.com` | 6 |
| native host name | `com.tonec.idm` | 6 |
| HTTP side channel | `/status/204+IDM`, `/client/<id>?seq=n`, header `x-idm-status` (3 = taken) | 14 |
| WebSocket connect limit / probe limit | 1500 ms / 1000 ms | 7, 14 |
| reconnect | 5 s x round, stop at round 120 | 15 |
| content copy limit | 10 s | 62 |
| panel re-show after scroll/resize; element debounce; first refresh; delayed close | 500 ms; 200 ms; 3 s; 1 s | 80 |
| title settle | 1 s, 3 s after in-page navigation | 71 |
| URL-to-frame ring | 30 sub-resource URLs | 74 |
| element id counter | 13 bits per frame port | 70 |
| minimum sizes | video 15x10 px; audio 1x1 px | 76 |
| PAC text limit | 50,000 characters | 50 |
| ASF ignore limit | 102,400 bytes | 38 |
| top chrome default / min / max | 66 (69 Firefox, 77 legacy Edge) / 50 (20 popup) / 150 (220 Firefox) | 79 |
| intersection threshold | 0.2 | 80 |
| consent popup | 85 % of screen, max 1100x900; idle detection 15 s | 95, 100 |

### Extension to app

| type | purpose | integers | fields | flags |
|---|---|---|---|---|
| 1 | reply | request seq, then per request: (12) code, window, element, tab, cookie length or -1; (24) cookie length; (20) none | (12) 8, 51, 101 title, 128 priority, 137 session value; (24) 51; (20) 121, 122 | 2 ok, 4 fail; (12) 128 shown, 64 hidden, 512 tab-level |
| 2 | hello | see Observed 8 | 112, 113, (114), 116, 125 | 1024 |
| 5 | window closed | window | - | 32 |
| 6 | window announced | window, app handle, width, height, left, top, scale | 117 title | 17 + 2048 focused or 1024, 256 maximised, 512 minimised |
| 7 | viewport in window | window, left, top, right, bottom | - | 128 fullscreen, 256, 512 |
| 8 | panel state | panel | - | 32 close, 64 hide |
| 9 | panel rectangle | panel, left, top, right, bottom, pixel ratio, sticky height | - | 256 + 128 show or 64 hide |
| 10 | selection panel | 0xFFFFFFFF, window, x, y, 0, link count | - | - |
| 13 | capture, media, content, redirect | see Observed 45 | see Observed 46, 47 | see Observed 45; 129 for downloads API |
| 14 | one link | protocol class; in a batch: 0, seq of type 15, index | 6, 7, 8 (=4), 50, 51, 54, 100, 102 text, 121 | 16 in batch |
| 15 | batch header | count | 7, 8, 54, 110 title, 111 page cookies, 121 | - |
| 16 | content body | request id, index (0, -1 fragment, -2 last) | 110 title, 115 text or blob | 32, +16 last |
| 19 | page variables | site, kind (1 player script, 2 page), tab, frame request | numbered values | - |
| 21 | tab title | frame request, tab, window, pixel ratio, sticky height | 110, 128 | - |
| 23 | player announced | element, tab, frame request, site, frame | 132 src, 133 media URL, 134 media id | - |
| 100 | echo | seq | as received | - |

### App to extension

| type | purpose |
|---|---|
| 1 | reply to a sequence number; handled as reply to 6 (window handle, scale; flag 4 = failed) or 13 (int 1: verdict, 3 = taken) |
| 3 | hello answer (Observed 9) |
| 4 | settings (Observed 88) |
| 5 | window metrics: window, scale; 128 fullscreen, 4096 resend viewport |
| 8 | panel closed (32) or hidden; 0xFFFFFFFF = selection panel |
| 11 | selection panel clicked |
| 12 | locate or classify (Observed 74) |
| 18 | site adapter (site id, variant; 101, 102, 111-149) |
| 20 | proxy query (123 = proxy to compare) |
| 22 | notification: id, seconds; 130 title, 131 text |
| 24 | cookie query: 6 URL; 16 = exclude session cookies |
| 100 | echo request |

### Background and content script opcodes

| direction | opcode: purpose |
|---|---|
| to content | 11 init (protocol, ids, site class and values, scripts to inject), 12 harvest or count links, 13 selection panel on/off, 14 send title, 15 find or measure element, 16 find or measure iframe, 17 in-page navigation, 18 text of a link |
| to background | 21 page URL and referrer, 22 iframe rectangle, 23 element rectangle or removal, 24 title, 25 beforeload, 26 selection made, 27 links, 28 mouse down while selection panel, 29 scroll, 30 resize, 31 modifier key, 32 mouse button, 33 blur, 34 page content, 35 link text, 36 hooked response, 37 page variables, 39 anchor click (target must be the anchor itself), 41 player announced |
| own pages | 38 close tab (and silence), 42 consent, 43 uninstall |
| page world | `IDM1` ready, `IDM2` configure hooks, `IDM3` hooked text or empty, `IDM4` read property path, `IDM5` value |

### Settings (type 4)

| key | meaning |
|---|---|
| int 0 / int 1 | force mask / prevent mask: Shift 1, Ctrl 2, Alt 4, Insert 8, Delete 16, left button 128 |
| int 3 | bit 31 full-capture (downloads API), bit 30 debug |
| flags | 0x2 ignore sub-resources, 0x20 selection panel, 0x40 integration on, 0x100 "link/selected" menus, 0x200 "all links" menu, 0x400 act on clear-text at URL stage, 0x800 debug |
| 1 | extensions to capture |
| 2 | extensions not captured from object/image |
| 3 | extensions that get a media panel |
| 4 | extensions ignored for sub-resources |
| 9 / 19 | excluded hosts / excluded addresses |
| 10 | MIME types not to be trusted |
| 11 | hosts without media panel |
| 12 | hosts for the selection panel |
| 18 | address rules with flags |
| 20 / 21 | extensions never captured in full-capture mode (FTP path) / FTP path exceptions |

### Codes

| set | values |
|---|---|
| internal verdict | 1 leave, 2 media, 3 forced, 4 capture, 5 content, 6 continue |
| action (type 13 int 5) | 1 captured before headers, 2 captured at headers or downloads API, 3 forced, 4 media seen, 5 content, 6 redirect seen |
| reason bits (field 8) | 0x8 by URL extension, 0x10 by headers, 0x100 media/content, 0x200 POST, 0x800 forced (downloads API), 0x1000 sub-resource, 0x200000 QUIC, 0x400000 IPv6, 0x800000 type inferred from MIME, 0x1000000 address rule, 0x2000000 IPv4; 4 = explicit user command |
| protocol class | 1 http, 2 ftp, +8 encrypted, +16 QUIC, +32 internal wrapper |
| MIME table | 103 entries: 43 application, 23 video, 15 audio, 10 image, 10 text, 2 other; includes HLS (7 dedicated spellings), DASH (2), HDS (2), TTML/DFXP/VTT/SRT, MP2T, WebM, `vnd.yt-ump`; manifests are also listed under `text/plain`, `text/xml` and the MP2T types |

## Weaknesses and gaps

1. Built on Manifest V2, blocking webRequest and a persistent page, with no MV3 path (Observed 1, 104-107; Inferred 25-28).
2. Optimistic cancel on Chromium: no acknowledgement, no hand-back to the browser when the app declines or fails (Observed 54).
3. Two server hits for URL-stage captures; unsafe for one-time links (Observed 53).
4. No time limit on the blocking verdict (Chromium) or on the held request (Firefox), and held requests are not released on disconnect (Observed 14, 55).
5. Full-capture mode can strand paused downloads (Observed 43).
6. Loopback transport is unauthenticated and preferred; cookies, headers, bodies and proxy credentials cross it in clear text (Observed 6, 8, 46, 50).
7. Page messages have no nonce; any page script on an adapter site can forge them (Observed 65).
8. Page hook: blocked by strict content security policies, text-only, no worker, stream or binary support, silent on binary XHR, so the record of that request can stay open indefinitely (Observed 65, 66, 67).
9. Private `Accept` marker can leak when listeners are gone (Observed 16, 67).
10. Detectable by pages through a DOM attribute, request-object properties and wrapped prototypes (Observed 65, 70).
11. Capture decision is purely "type in list", with no size, duration, page-role or user-gesture signal; XHR-loaded files whose type is listed are cancelled under the page (Observed 34, 38).
12. Force mode grabs sub-resources too (Observed 40).
13. Semicolons inside quoted file names break parsing; names without extension are not captured even as attachments (outside full-capture mode); names dropped for non-UTF-8 charsets (Observed 33, 35).
14. POST with file parts is never captured and multipart is re-synthesised with names and values only (Observed 25, 36).
15. Cookie lookup ignores containers, private stores and partitioned cookies, and never fills in a Cookie header the browser did not expose (Observed 47, 48); private mode is not reported to the app (Observed 42).
16. Only GET and POST; only statuses 200/206/304; scripts, fonts, WebSocket, WebTransport unseen; blob/data downloads impossible (Observed 24, 25, 32, 43).
17. Media discovery depends on extensions and MIME lists; nothing at MSE/EME level, no protected-content signal, no quality or size information in the browser (Observed 59, 72).
18. Frame attribution relies on a 30-entry URL ring and URL equality; element choice on "largest visible" (Observed 74, 75).
19. Sub-frame placement on Chromium depends on iframe `src` equality, which breaks after in-frame navigation; shadow-DOM players and links are invisible (Observed 72, 78, 85).
20. Native overlay geometry is estimated, uses one scale factor, hides on scroll and does not support fullscreen (Observed 79, 80).
21. Site adapters rely on hashed class names, framework-internal paths and script text patterns; breakage is expected and the class list is compiled in (Observed 63, 64, 68).
22. Reconnect stops after about ten hours and has no manual retry; a late app start can wait up to ten minutes (Observed 15).
23. Settings are not cached, so there is no behaviour at all without the app (Observed 17, 90).
24. Pre-existing tabs with video are reloaded automatically, which can lose form input or playback position (Observed 5).
25. Modifiers are taken from page events only, and a frame blur resets them (Observed 27).
26. Download-attribute tracking works only when the click target is the anchor itself, not a child element (data table, opcode 39; CT @18940).
27. Link harvest misses media, srcset, lazy and shadow content and does not de-duplicate across frames (Observed 85).
28. Version packing is signed in the Edge build and wraps at 256 everywhere (Observed 102).
29. Three builds at three protocol levels and three minimum app versions; features differ silently by browser (Observed 20, 98, 101).
30. The consent form is turned on only in Firefox although the same data leaves the browser everywhere, and the shipped Firefox build does not gate capture on it (Observed 100).
31. Declared but unused surface: externally connectable domains, system.display, response id header, rule letter R (Observed 31, 67, 96, 97).
32. The client id is stored as a cookie on the vendor's public web site (Observed 19, 91).
33. Windows only (Observed 3).
