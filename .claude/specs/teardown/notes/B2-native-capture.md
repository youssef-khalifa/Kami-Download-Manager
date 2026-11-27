# Native browser capture path findings

Target: IDM 6.42.35.2. Files read: IDMMsgHost.exe 6.38.20.9, IDMNetMon64.dll and IDMNetMon.dll (revision 105, build 331), IDMShellExt64.dll, IDMIntegrator64.exe 6.41.23.4, IDMan.exe, idmwfp64.sys, idmbrbtn.dll, idmmkb.dll, idmBroker.exe, MediumILStart.exe, idmfsa.dll, idmnmcl.dll, idmftype.dll, shipped JSON / INF / TXT / DAT / TLB files.

Addresses: 0x1800xxxxx = IDMNetMon64.dll, 0x1000xxxx to 0x1006xxxx without a file name = IDMNetMon.dll (32-bit build of the same module, used because the 64-bit message handlers do not decompile), 0x14000xxxx = idmwfp64.sys, 0x4xxxxx = IDMan.exe unless another file is named. "Oxx" = Observed item of this file.

Short map: browser extension -> (native host -> named pipe) or (loopback WebSocket / HTTP) -> network monitor DLL, which lives inside explorer.exe or a helper process -> COM -> IDMan.exe. A kernel filter is a second source of events for clear-text traffic. The monitor, not IDMan.exe, owns the capture decisions.

Observed 1-48 keep the numbers of the first version. Wording corrected in place after the second pass: 25, 27, 32, 39, 41. New items start at 49.

## Evidence index

| evidence_id | tool | what it covers |
|---|---|---|
| ev_a266430f60f6d397 | inspect_desktop_application | file inventory of the install folder |
| ev_b68a95330932634f | inspect_pe_imports | IDMMsgHost.exe imports |
| ev_e7cb7ad9771d55a1, ev_9a14363200db7a39 | binary_overview, list_strings | IDMMsgHost.exe |
| ev_0b39033c7fd0ebb4, ev_680b200ae13415ea | procedure_pseudo_code | IDMMsgHost.exe 0x402830 start-up and relay loop, 0x401c70 buffer growth |
| ev_defd73030ebcb19d, ev_5ebfef3730287508 | procedure_pseudo_code | IDMMsgHost.exe 0x402420, 0x402550 JSON escaping and unescaping |
| ev_8e7bed34207d5045, ev_37d2d7bd45503a0f | procedure_pseudo_code, read_bytes | IDMMsgHost.exe 0x403750 COM launch of IDMan, 0x404638 IID and CLSID |
| ev_db082106df1f1ff5, ev_fc348015616493bf | procedure_pseudo_code | IDMMsgHost.exe 0x403410, 0x4034a0 stdio worker threads |
| ev_6ec0ba005294cd83, ev_bb7ee92c35ecb213, ev_f0c9b7347f359173 | procedure_pseudo_code, read_bytes | IDMMsgHost.exe 0x403530 first message, 0x402300 parent lookup, 0x4031b9 error exit |
| ev_fb9cc103a844f43d, ev_cd066d4ed95473c1 | inspect_pe_imports, list_strings | IDMIntegrator64.exe |
| ev_602edd3207e0ba9c, ev_12cef60059cab304, ev_c95ccce7be3d3858 | procedure_pseudo_code | IDMIntegrator64.exe 0x140001f50 main, 0x140001d10 INF install, 0x1400024c0 ARM64 check |
| ev_8a81c05b3ee73dfa, ev_28b06bb173c460b5, ev_8eb6632f971ce472 | inspect_pe_imports, inspect_native_exports, list_strings | IDMShellExt64.dll |
| ev_0dafd9f762515ee1, ev_f264a23b540a9a54, ev_935f3aa7217f847a | procedure_pseudo_code | IDMShellExt64.dll 0x180001bb0 host filter, 0x180001ee0 token test, 0x180002690 lifecycle |
| ev_29e9a29fd091a96a, ev_ab455afa115ecc65, ev_fbc05d35d8a60677 | procedure_pseudo_code | IDMShellExt64.dll load, path, forwarder |
| ev_1b68f0c1ac203a8c, ev_5a8a53b908a6852f | inspect_pe_imports, inspect_native_exports | IDMNetMon64.dll |
| ev_bdac8386f516f663, ev_85eda742e2e95969 | binary_overview, search_strings | IDMNetMon64.dll, 1,027 procedures, 1,085 strings |
| ev_91a34730560a76bb, ev_c2f65a72316ef5cf | procedure_pseudo_code | 0x180011320 ControlMonitoring, 0x1800114b0 traffic recording switch |
| ev_c7df21a3879faf59, ev_d5a64c7e11563e5a | procedure_pseudo_code | start 0x180012e60, stop 0x180012f80 |
| ev_c468ed33cfc89278, ev_99125902c796e675, ev_b81c94915110fc4a | procedure_pseudo_code | 0x180013aa0 pipe name, 0x180013260 pipe instance, 0x180013170 loopback listener |
| ev_f57da7062433b444, ev_2ad48da60ab002d6 | procedure_pseudo_code | 0x1800130b0 main thread, 0x180013320 event loop |
| ev_44a02f1c5df07434, ev_1e407feeb6857f64, ev_192f8b4a34a809d4 | procedure_pseudo_code | 0x180014870 input thread, 0x180014b50 key state, 0x180014df0 key evaluation |
| ev_5e7c4c0251352339, ev_73cd930a35d56a1c, ev_85618d1b18f2138d | procedure_pseudo_code | 0x180031810 driver open, 0x180031a60 event fetch, 0x1800146e0 verdict |
| ev_2202a15b250fa1f9, ev_a8d5e9f53221befb | procedure_pseudo_code | 0x180014580 port to process, 0x1800327b0 key state to driver |
| ev_f97371743721054d, ev_6e4cbcfd00938efc, ev_985f00cbfd329690 | procedure_pseudo_code | 0x180013e30, 0x1800143d0, 0x180018c00 driver event handling |
| ev_b39d5b3b331f00ee, ev_45846a0fea860e97 | procedure_pseudo_code | 0x180034050 pipe client, 0x180034560 socket client |
| ev_4df5ccead0f4882b, ev_1baf8f42e34d2c0d, ev_250122a67605bafb | procedure_pseudo_code | 0x180034990 HTTP and WebSocket front end, 0x180035da0 writer, 0x180036330 dispatcher |
| ev_c7812b4fd7c19dad, ev_451eab24f7e8e9b9, ev_5d4dac508a229901 | procedure_pseudo_code | 0x180037590 hello, 0x180037530 type 17, 0x180037110 type 101 |
| ev_8b2fe6ef1c2f1792, ev_959a8d4b91b621f7, ev_3157b95fcbc947a8 | procedure_pseudo_code | 0x18003beb0, 0x18003c050, 0x18003c390 pushes after hello |
| ev_4d4be79f34ca0aab, ev_68e0be76be110da2 | procedure_pseudo_code | 0x18003a320 type 15, 0x180038500 type 8 |
| ev_04ca203a8c8b2029, ev_0c60bf15ffdf33ab | procedure_pseudo_code | 0x180019600 one link to IDMan, 0x18003da30 link list to IDMan |
| ev_da79cfc2d311515f, ev_f43c31d0a18ec991 | read_bytes | IDMNetMon64.dll CLSID 0x1800615b8, IID 0x180061738 |
| ev_163cbab4aa8398ec, ev_d5760e2e254105b5, ev_e4e4adabd2fd45d5 | procedure_pseudo_code | 0x180019d00 WM_COPYDATA, 0x180042150 panel window lookup, 0x180042a70 environment read |
| ev_ec991a3f6672769a, ev_e2042a48d4b353e8, ev_bf61700917994acd, ev_b5a9f237a0fe6957 | read_bytes, procedure_pseudo_code | 0x1800607d0 setting table, 0x180015220 defaults, 0x1800159b0 loader, 0x1800186f0 text scale |
| ev_9f5c4c4c2f5e61fa, ev_d4368c88c6ec68f9 | procedure_pseudo_code, read_bytes | 0x180014ec0 focus client, 0x180014b10 window-event callback |
| ev_d96d2862d5ee1435, ev_e285989e685162f8, ev_31097b7d74830bc8 | binary_overview, search_strings, read_bytes | IDMNetMon.dll 32-bit, format strings, request class tables 0x1005d8e0 |
| ev_14234a506a836b34, ev_768abb2a6f87b64c, ev_6ad19cebcd528cc4 | xrefs | type 13 format user, all message senders, callers of the type 12 sender |
| ev_cb1d6ab9169ee7e7, ev_f860ed8904c2d4dd, ev_331e1e2dbce306df, ev_3315e86c45e616e0 | procedure_pseudo_code | 0x100334f0 type 13, 0x1001dd90 class and flags, 0x10023780 fields, 0x10022ef0 driver HTTP event |
| ev_2690a5763016276c, ev_492861ae34512e0d, ev_2c1befcc9c27d569, ev_bd11b0f69d390ea7 | procedure_pseudo_code | 0x10024160 classification, 0x10016670 decision, 0x10016b60 media path, 0x100276a0 manifests |
| ev_5085d99ba9e99d36, ev_4ae6d5cd3f5bf01f, ev_96145e3087fd19e7 | procedure_pseudo_code | 0x10015290 browser gate, 0x1001dfd0 duplicate test, 0x100151d0 minimum size |
| ev_cb2be57f798f1305, ev_ba2f4946dcddd69b, ev_6b1a43a1faf33231 | procedure_pseudo_code | 0x1001df80, 0x10012740, 0x10037550 verdict routing |
| ev_cb79ea53fe662f4d, ev_b03be4d4d5061349, ev_c1dafb54af412ddf | procedure_pseudo_code | 0x10036990, 0x10036a90 reply builders, 0x10030be0 writer |
| ev_157d363f935864e1, ev_a1397dec4397f115, ev_1b6b7b07e36353d7 | procedure_pseudo_code | 0x10034d70 answer to a query, 0x10026560, 0x1001fa30 |
| ev_087ecd049a9b7d47, ev_4acb27223c69d76b, ev_909af79e5c8d3332 | procedure_pseudo_code | 0x10016790 transfer, 0x10016880 thread start, 0x10016a10 COM thread |
| ev_aeab12084dca593b, ev_7c229bc13f65873e, ev_66a74060209127f4, ev_3c0d62ef0e35a7e8, ev_0cfaa8527de6d624 | procedure_pseudo_code | 0x10038920, 0x100389a0, 0x10038a40 pending list, 0x100376f0 disconnect, 0x10011380 event loop |
| ev_b996948f65e02f01, ev_1a557bf53f4b80b4, ev_0b345140edeccaf2, ev_f79b377860851a30 | procedure_pseudo_code | 0x10036e60 type 12 sender, 0x10026530, 0x1001e310, 0x10026420 its fields |
| ev_349c8cb6daf669eb, ev_82c92d73e48a4173, ev_ae4b9b41a50cf877, ev_3dcf914ffde87cc5, ev_d701c5f29f0a1200 | procedure_pseudo_code | types 14, 6, 16 answer, 19, 23 |
| ev_714d4c7b082f1056, ev_0ed8e601819f1620 | procedure_pseudo_code | 0x100321e0 hello, 0x100310a0 dispatcher (32-bit) |
| ev_97ba2951fee9de5b, ev_8bc8d6aaba54d80d, ev_467406b843cafa0a | procedure_pseudo_code | 0x10031ce0 type 100 answer, 0x10037010 type 100 sender, 0x10037d80 timer |
| ev_22d3e18b4751e8cd, ev_a2a557d19e8724e5, ev_99a69862e794f42a, ev_1d29a15c68b52b3a, ev_103b1f7c2c6365fc, ev_762870e7c28cd699 | procedure_pseudo_code | senders of types 3, 4, 18, 5, 8, 11 |
| ev_23a7eb77a5749bf6, ev_c7be06060bbd4c1a, ev_ce2053f6c9049239, ev_eddc9f1e87fb7170, ev_c96fb0c6ec1f3b21, ev_eea1fe65f444454e | procedure_pseudo_code | types 102, 150, 151, 152, 24, 153 |
| ev_7397edaa74c50bd2, ev_33f072fafcc378d9, ev_8963d59a3df554bb | procedure_pseudo_code | 0x100382c0 protocol kinds, 0x10017040 panel-controller fallback, 0x1002e700 panel open |
| ev_fe5f209365c35b2f, ev_1119e415ced550cf, ev_557823b0d6132d30 | binary_overview, list_strings, inspect_pe_imports | idmwfp64.sys |
| ev_04f1acdabb3831de, ev_4f65c499538902b2, ev_a6049bc5eac430b3, ev_0b39dd6730919861 | procedure_pseudo_code, read_bytes | idmwfp64.sys layer registration, filter creation, service parameters, default values |
| ev_364a7778e2a2e3b7, ev_8b665e7095e48e76, ev_6218d208ff37769c | procedure_pseudo_code | idmwfp64.sys port rewrite, reserved socket, virtual address recognition |
| ev_890fa004529e2a82, ev_986f00e3ebbb5319 | procedure_pseudo_code | idmwfp64.sys 0x140007920, 0x14000b710 answers to the browser |
| ev_4089ac57b5f9d4db, ev_dee65496588b55b2, ev_6b3c2a61405304e3, ev_004c30e0a0e9717a, ev_0f034c2d7cbedb81, ev_8c190e1f38888ecc, ev_11296f988e009ec2 | xrefs | idmwfp64.sys users of the layer identifiers |
| ev_29999ed89253bdb6, ev_0797534d79447ad6, ev_97633aa9e5a54fce, ev_ea78d601f1b978c1 | xrefs | idmwfp64.sys security text, process list, virtual address and port |
| ev_0f2ca3ea1cb65940 | inspect_pe_imports | idmtdi64.sys |
| ev_07def10e25a4d00d, ev_ba52ca206551997f, ev_aafb0ac1175bd015, ev_be287cf52c151c6c | inspect_pe_imports, inspect_native_exports, binary_overview, search_strings | idmbrbtn.dll |
| ev_40a4e48cf7a09948, ev_64db4c301f30d2a3, ev_42baf2d7f182c795, ev_ceb05380778b3121, ev_881c05f0543af585 | procedure_pseudo_code, find_xrefs_to_name | idmbrbtn.dll 0x100055d0, 0x100045f0, SetIDMButtonValue3, CreateIDMButton3, COM call sites |
| ev_5c2531faef7cd02c, ev_5b61e0998707d9ac, ev_a887374e3dbe813e, ev_0170a64cb510538e, ev_be8eec6bf8704652 | inspect_pe_imports, inspect_native_exports, search_strings, procedure_pseudo_code | idmmkb.dll |
| ev_9d054a9c6ddf609e, ev_b9845a6a47bdd92b, ev_a31e8a957fe560f6 | inspect_pe_imports, search_strings, procedure_pseudo_code | idmBroker.exe 0x404d10 |
| ev_2d93cd68e20861a1, ev_458f72b9c5227afe, ev_dd7a77e365bc7d6c | inspect_pe_imports, search_strings, procedure_pseudo_code | MediumILStart.exe 0x401000 |
| ev_10b8b4614fbec2d9, ev_887563ec63022ae1, ev_bbe0b05a409876ce | inspect_pe_imports, inspect_native_exports, search_strings | idmfsa.dll |
| ev_07733f23c88c285d, ev_803c138bd031b03c, ev_2a897d9c379a5ce5, ev_5c843599c9a8e217, ev_e7427d9284f35f0d | xrefs | idmfsa.dll policy, host, TLS, overlay and extension-policy strings |
| ev_c1bd6728e6bde131, ev_3c4447527b147da8, ev_5cc0562dbb6dc4da | inspect_pe_imports, inspect_native_exports, search_strings | idmnmcl.dll |
| ev_fa212c67988da78d, ev_4b14f55b5a8d9ee0, ev_2600aa9c970ca3c5 | inspect_pe_imports, inspect_native_exports, search_strings | idmftype.dll |
| ev_c61b9fb09e6a8afc, ev_cc2e988280ad6b36, ev_3d85d6fd265bfb31, ev_963e862032f973b4, ev_eeaf4fcee7846517 | inspect_pe_imports, inspect_native_exports | IDMIECC.dll, IEMonitor.exe, oldjsproxy.dll |
| ev_28b778e454916070, ev_13d5d7bec1b86c6d, ev_a05bf47ab1db09d8, ev_4707ad1e22355728 | inspect_native_exports | idmcchandler7_64.dll, idmmzcc7_64.dll, downlWithIDM64.dll, IDMGetAll64.dll |
| ev_ea3623836bf54539, ev_92bb5d6d474fd522, ev_789c6e7ebbc6e8b2, ev_265ff11696d719b8, ev_256a4246debf3b64, ev_8a3b1e04429f1c07 | search_strings | IDMan.exe integration strings |
| ev_67ffe1e622823cdf, ev_ce438057552e3073, ev_30ab3902c252e6ad, ev_d6c2f7c58ba53dfb | procedure_pseudo_code | IDMan.exe 0x413770, 0x41bad0, 0x420160, 0x4534c0 |
| ev_7464627e373604d1, ev_b59e11d51f36ef56 | procedure_pseudo_code | IDMan.exe 0x41b7c0 extension key, 0x418530 Firefox key |
| ev_cf1751f05b8c0cfb, ev_cb3ee3e326805196, ev_43bbd4ebd7d8b092 | read_bytes, xrefs | IDMan.exe 0x686838 class id, 0x6827b4 method table, callers of 0x42b010 |
| ev_e1dbdee5c3379e57, ev_92dd6b2f1bf89aef, ev_65d47ad5d20711dd, ev_0a6b1c213ae11437, ev_1a0b5f66346ec030 | procedure_pseudo_code, read_bytes | IDMan.exe 0x42da70, 0x42daf0, 0x42b010 receiver, result constants 0x42b766, 0x42b326 |

## Observed

### First pass (numbers fixed)

1. Native host manifests: name `com.tonec.idm`, type `stdio`, relative path `IDMMsgHost.exe`; Chromium manifest allows two extension ids (`ngpampappnmepgilojfohadhhmbhlaek`, `llbjbkhnmlidjebalopleeepgdfgcpec`), the Mozilla one allows `mozilla_cc3@internetdownloadmanager.com` — shipped files IDMMsgHost.json and IDMMsgHostMoz.json lines 2-6; the same ids in search_strings ev_92bb5d6d474fd522 at IDMan.exe 0x680004, 0x680028, 0x6800cc.
2. IDMMsgHost.exe is a small 32-bit asInvoker program with no network imports; it uses only files/pipes, registry read and COM — inspect_pe_imports ev_b68a95330932634f, list_strings ev_9a14363200db7a39.
3. The host is a pure relay between stdin/stdout and one local named pipe `\\.\pipe\IDMNetworkMonitor.<session id>` — procedure_pseudo_code ev_0b39033c7fd0ebb4 (0x402830), string 0x40471c in ev_9a14363200db7a39.
4. Before connecting, the host tests the mutex `Local\IDMEventMonitor`. If it does not exist and HKLM `Software\Internet Download Manager` value `InstallStatus` is 0 or 3, it starts IDMan through COM (local server {AC746233-E9D3-49CD-862F-068F7B7CCCA4}, interface {94D09862-1875-4FC9-B434-91CF25C840A1}, second method) with the pseudo address `idmcmd://startnetmon/` and flag value 8, then exits without relaying — procedure_pseudo_code ev_0b39033c7fd0ebb4, ev_8e7bed34207d5045 (0x403750), read_bytes ev_37d2d7bd45503a0f (0x404638).
5. Host framing: both sides use a 32-bit length prefix. A browser payload that is one JSON string is unescaped to raw text and re-framed for the pipe; a payload that is not a quoted string is passed unchanged; an empty JSON string is dropped. Pipe messages are JSON-escaped, quoted and re-framed for the browser — procedure_pseudo_code ev_0b39033c7fd0ebb4, ev_5ebfef3730287508 (0x402550), ev_defd73030ebcb19d (0x402420).
6. The host enforces no maximum message size: buffers start at 1 MiB (browser to IDM) and 64 KiB (IDM to browser) and grow by a quarter plus 16 bytes on demand — procedure_pseudo_code ev_0b39033c7fd0ebb4, ev_680b200ae13415ea (0x401c70).
7. Host concurrency: one event loop over four overlapped operations; two helper threads turn the blocking stdio handles into event-signalled operations — procedure_pseudo_code ev_db082106df1f1ff5 (0x403410), ev_fc348015616493bf (0x4034a0).
8. The host's first pipe message is generated by itself: type 17, protocol 9, with the browser's process id. It asks the stdin pipe for its server process when its own parent is the pipe client; on older Windows it skips a `\cmd.exe` parent. The parent id is checked against creation times to avoid a reused id — procedure_pseudo_code ev_6ec0ba005294cd83 (0x403530), ev_bb7ee92c35ecb213 (0x402300).
9. On any error the host closes the pipe, terminates its helper threads and returns exit code 0; no diagnostic is written to stdout or stderr on that path — read_bytes ev_f0c9b7347f359173 (0x4031b9), procedure_pseudo_code ev_0b39033c7fd0ebb4.
10. IDMan.exe does not own the pipe: the pipe name string is absent from IDMan.exe and present in IDMNetMon64.dll (0x180066660); IDMan.exe has only the mutex name, the DLL names and `ControlMonitoring` — search_strings ev_ea3623836bf54539, ev_85eda742e2e95969.
11. IDMan start on 64-bit Windows: if the mutex does not exist, it runs `IDMIntegrator64.exe -runcm`; it also registers IDMShellExt64.dll with regsvr32 when its COM class is missing. On 32-bit Windows it loads IDMShellExt.dll and calls `ControlMonitoring(1)` in its own process — procedure_pseudo_code ev_d6c2f7c58ba53dfb (0x4534c0).
12. IDMShellExt64.dll is a shell icon-overlay handler (class {CDC95B92-E27C-4745-A8C5-64A52A78855D}, key name with three leading tabs, `IDM Shell Extension`). It loads IDMNetMon64.DLL from its own folder and starts it; it disables itself in REGSVR32.EXE, EVERYTHING.EXE, Q-DIR.EXE and when the process token is fully elevated — list_strings ev_8eb6632f971ce472, procedure_pseudo_code ev_0dafd9f762515ee1 (0x180001bb0), ev_f264a23b540a9a54 (0x180001ee0), ev_29e9a29fd091a96a (0x180002a10).
13. IDMIntegrator64.exe is the alternative host. `-runcm` loads IDMNetMon64.DLL unless the overlay class is registered and the mutex already exists; it also registers IDMGetAll64, IDMIECC64 and downlWithIDM64. `-installdriver` and `-uninstdriver` run the INF through RUNDLL32/SETUPAPI. It exits with 0x661 on an ARM64 machine — procedure_pseudo_code ev_602edd3207e0ba9c (0x140001f50), ev_12cef60059cab304 (0x140001d10), ev_c95ccce7be3d3858.
14. Both hosts watch HKLM `SOFTWARE\Internet Download Manager` `InstallStatus`: 1 ends the monitor, 2 unloads it, 3 reloads it (after a one second wait when it had been unloaded). The overlay thread gives up when it is woken more than 20 times per second for 6 seconds — procedure_pseudo_code ev_935f3aa7217f847a (0x180002690), ev_602edd3207e0ba9c.
15. `ControlMonitoring(command, x, out)`: 1 start (1056 if already running, 8 no memory, 1054 when start fails), 2 stop, 3 return the worker thread handle, 4 and 5 switch the diagnostic traffic recording on and off; unknown command 1052, not running 1062 — procedure_pseudo_code ev_91a34730560a76bb (0x180011320), ev_c2f65a72316ef5cf (0x1800114b0).
16. The monitor is one instance per logon session, guarded by the mutex `Local\IDMEventMonitor`; it runs one worker thread and one input/window-event thread — procedure_pseudo_code ev_c7df21a3879faf59 (0x180012e60).
17. The worker thread is a single event loop over: driver event, configuration change, text-scale change, display-scale change, loopback socket accept, pipe connect, and one event per connected client, plus thread messages — procedure_pseudo_code ev_2ad48da60ab002d6 (0x180013320), ev_0cfaa8527de6d624 (0x10011380).
18. Pipe server parameters: duplex, overlapped, byte mode, up to 255 instances, output buffer 4 KiB, input buffer 128 KiB, default timeout 60 s, remote clients rejected on Windows Vista and later, default security descriptor. A new instance is created after each connection — procedure_pseudo_code ev_99125902c796e675 (0x180013260), name format in ev_c468ed33cfc89278 (0x180013aa0).
19. Loopback server: the monitor also listens on TCP 127.0.0.1 with a system-chosen port (not 1001) and hands that port to the driver in its registration request — procedure_pseudo_code ev_b81c94915110fc4a (0x180013170), ev_5e7c4c0251352339 (0x180031810).
20. The loopback front end speaks HTTP and WebSocket. A WebSocket upgrade must carry `Connection: upgrade`, `Upgrade: websocket`, version 13, `Host` equal to `127.0.0.1:1001` or `0.1.0.1:1001`, an allowed `Origin`, and the sub-protocol `plugin.v3.internetdownloadmanager.com`. Allowed origins are stored obfuscated: four exact 51-character values, one 16-character prefix, one 51-character prefix and one 28-character prefix; each maps the client to a browser family (3, 2 or 4) — procedure_pseudo_code ev_4df5ccead0f4882b (0x180034990).
21. HTTP paths of the front end: `POST /client/<id>` delivers a message body of at most 4 MiB to a connected client (404 `IDM Client <id> Not Found` otherwise); `GET /status/<text>` answers with that text as the HTTP status line; both answer with `Access-Control-Allow-Origin: *`, no-cache and close. A header `X-IDM-ProcessId` supplies the caller's process id — procedure_pseudo_code ev_4df5ccead0f4882b.
22. Wire text format: `MSG#<request>#<type>#<a>#<flags>` then `:`-separated numbers, then `,key=...` items, terminated by `;`. The same format is written as a length-prefixed pipe frame (quoted when the peer sent quoted JSON), as a binary WebSocket frame, or as an HTTP 200/300 body (with `X-IDM-Status` for one reply type) — procedure_pseudo_code ev_1baf8f42e34d2c0d (0x180035da0), ev_250122a67605bafb (0x180036330).
23. A connection must first say hello. Accepted first messages: type 2 (browser extension, at least 4 numbers), type 17 (process id announcement from the native host, at least 2 numbers), type 101 (client list viewer), type 150 (cookie/data client, at least 3 numbers). Anything malformed closes the connection — procedure_pseudo_code ev_250122a67605bafb, ev_0ed8e601819f1620 (0x100310a0).
24. After hello the dispatcher accepts types 1, 5, 6, 7, 8, 9, 10, 13, 14, 15, 16, 19, 21, 23, 100, 152 and 153, each with a minimum number of numeric fields; an unknown type that asks for an answer (flag bit 0) gets an error reply, others are ignored — procedure_pseudo_code ev_250122a67605bafb, ev_0ed8e601819f1620.
25. Hello fields: protocol number, second number, third number (capability mask, O52), process id, fifth number (default 0x01010903 when 0, O53), client id, keep-alive seconds, one more number; string items 112, 113 (product text, checked for `Chrome/` and `Mozilla/`), 114 (window class), 116 (interface language), 125 (text compared with an obfuscated 16-character literal). Defaults when the window class is missing: `Chrome_RenderWidgetHostHWND` or `MozillaWindowClass`. If no process id is given the monitor uses the announced one, the `X-IDM-ProcessId` header, or asks the driver which process owns the peer port — procedure_pseudo_code ev_c7812b4fd7c19dad (0x180037590), ev_714d4c7b082f1056 (0x100321e0), ev_451eab24f7e8e9b9, ev_2202a15b250fa1f9 (0x180014580).
26. When the hello protocol number is above 91 and no client id is given, the monitor allocates one from a counter named `MaxClientId` under HKLM `SOFTWARE\Internet Download Manager` — procedure_pseudo_code ev_c7812b4fd7c19dad, ev_714d4c7b082f1056, strings 0x180066f20, 0x180066fa0 in ev_85eda742e2e95969.
27. Straight after hello the monitor pushes one environment message (type 3: four 16-bit display values, DPI, pre-scaled by the text scale when the protocol number is below 91, a counter, client id, text scale in percent, one more value, and the IDM version as item 13), one settings message (type 4) and site-rule messages (type 18) — procedure_pseudo_code ev_8b2fe6ef1c2f1792 (0x18003beb0), ev_959a8d4b91b621f7 (0x18003c050), ev_3157b95fcbc947a8 (0x18003c390), ev_b5a9f237a0fe6957.
28. The settings message carries: feature bits, the force-key and prevent-key masks, IDM version, debug flags, and the lists for file extensions, media-panel types, page-resource types, compressed types, excluded sites, panel-excluded sites, selection-panel modifiers, content types and site-specific items — procedure_pseudo_code ev_959a8d4b91b621f7.
29. A single captured download reaches IDMan through COM: the monitor creates the local-server class {AC746233-E9D3-49CD-862F-068F7B7CCCA4} with interface {94D09862-1875-4FC9-B434-91CF25C840A1} and calls its second method with eight strings, a flag word and two variants, on a worker thread; the result returns to the event loop as a thread message; a failure other than "not implemented" shows the text `Cannot transfer the download to IDM` with the error code — procedure_pseudo_code ev_04ca203a8c8b2029 (0x180019600), read_bytes ev_da79cfc2d311515f, ev_f43c31d0a18ec991, string 0x180066250 in ev_85eda742e2e95969.
30. A list of links reaches IDMan through the third method of the same interface as a two-dimensional string array with 27 strings per link — procedure_pseudo_code ev_4d4be79f34ca0aab (0x18003a320), ev_0c60bf15ffdf33ab (0x18003da30).
31. The COM type library names the class CIDMLinkTransmitter, the interfaces ICIDMLinkTransmitter and ICIDMLinkTransmitter2, and the methods SendLinkToIDM, SendLinkToIDM2 and SendLinksArray with parameters url, referer, cookies, data, user, password, local path, local file name, flags, reserved1, reserved2, location, links array — shipped idmantypeinfo.tlb (text of the library); IDMan loads and registers it at start, procedure_pseudo_code ev_d6c2f7c58ba53dfb.
32. The monitor can also hand a request to a panel-controller window by WM_COPYDATA with the identifier 0x466 (details and limits in O103) — procedure_pseudo_code ev_163cbab4aa8398ec (0x180019d00).
33. Driver client: the monitor opens `\\.\IDMWFP` and falls back to `\\.\IDMTDI`; a handshake returns the driver revision and build, and revisions below 35 are refused. It then registers its event, session, own version (105, 331) and loopback port — procedure_pseudo_code ev_5e7c4c0251352339 (0x180031810).
34. Driver events seen by the monitor: 1 HTTP request, 2 FTP request, 3 RTMP request, 4 later data for an HTTP connection, 5 connection closed, 6 connection log, 7 data log. For 1-4 the monitor returns a verdict per connection — procedure_pseudo_code ev_2ad48da60ab002d6, ev_f97371743721054d (0x180013e30), ev_85618d1b18f2138d (0x1800146e0), ev_985f00cbfd329690.
35. Extension first: when an extension client is connected for the process that owns the connection, the driver event is passed through unless that client declared the matching capability bit (1 HTTP, 2 FTP, 4 RTMP). Processes of other sessions are ignored, except services when `CatchServices` is on — procedure_pseudo_code ev_f97371743721054d.
36. A process can be marked by the environment variable `IDM_BROWSER_INTEGRATION` set to `on`; the monitor reads it from the process's environment block — procedure_pseudo_code ev_f97371743721054d, ev_e4e4adabd2fd45d5 (0x180042a70).
37. Input tracking: one thread installs low-level keyboard and mouse hooks and two window-event hooks (foreground change, focus change), unless a debug flag disables the hooks. It keeps one byte of state: Shift 1, Ctrl 2, Alt 4, Insert 8, Delete 16, "=" key 32, left mouse button 128 — procedure_pseudo_code ev_44a02f1c5df07434 (0x180014870), ev_1e407feeb6857f64 (0x180014b50).
38. Force and prevent are evaluated by the monitor: each is active only when all configured keys are held; a change is pushed to the driver together with the foreground process id — procedure_pseudo_code ev_192f8b4a34a809d4 (0x180014df0), ev_a8d5e9f53221befb (0x1800327b0).
39. Settings are read from HKCU `SOFTWARE\DownloadManager`. The key `ConfigTime` is the change signal: the monitor waits on it and re-reads everything — procedure_pseudo_code ev_bf61700917994acd (0x1800159b0, setting table read_bytes ev_ec991a3f6672769a at 0x1800607d0), event 1 of the loop in ev_2ad48da60ab002d6.
40. Special-key settings live in the `SpecialKeys` subkey: `UseKeyToForce` with `ShiftF`, `CtrlF`, `AltF`, `InsF`, `CheckMouse`; `UseKeyToPrevent` with `ShiftP`, `CtrlP`, `AltP`, `DelP` — search_strings ev_85eda742e2e95969 (0x180066c88 to 0x180066d68), loader ev_bf61700917994acd.
41. Per-browser on/off lives in `IDMBI\<exe name>` value `Int`; enabled and disabled browsers are collected in two lists — search_strings ev_85eda742e2e95969 (0x180066d78), loader procedure_pseudo_code ev_bf61700917994acd (0x1800159b0).
42. Built-in default lists exist for capture extensions, media-panel types, page-resource types, compressed types, generic content types, excluded user agents, browser processes, excluded processes and proxy/antivirus processes — procedure_pseudo_code ev_e2042a48d4b353e8 (0x180015220), strings 0x1800609e0 to 0x1800614c0 in ev_85eda742e2e95969 (contents in the Data section).
43. Native host registration by IDMan: HKCU (or HKLM for one variant) `SOFTWARE\Google\Chrome\NativeMessagingHosts\com.tonec.idm` and HKCU `SOFTWARE\Mozilla\NativeMessagingHosts\com.tonec.idm`, default value = full path of the manifest; rewritten only when different. A 64-bit registry view is selectable — procedure_pseudo_code ev_67ffe1e622823cdf (0x413770).
44. Edge: HKCU `SOFTWARE\Microsoft\Edge\Extensions` and `...\Edge\NativeMessagingHosts\com.tonec.idm`; an older Chrome id under Edge is deleted. CocCoc gets the same pair under `Software\CocCoc\Browser` when one configuration value equals 42 — procedure_pseudo_code ev_ce438057552e3073 (0x41bad0).
45. Chrome Manifest V2: at start IDMan sets HKCU `SOFTWARE\Policies\Google\Chrome` `ExtensionManifestV2Availability` = 2 once (markers `bExtM2AvSet`, `bExtM2AvDeleted`), asks for a browser restart when chrome.exe runs, and removes it when Chrome integration is off — procedure_pseudo_code ev_30ab3902c252e6ad (0x420160), user text at 0x692800 in ev_92bb5d6d474fd522.
46. Advanced integration (driver): enabled through `EnableDriver` and HKLM `AdvIntDriverEnabled2`; installed by the elevated helper `Uninstall.exe -instdriv`; on Vista and later an old TDI driver is removed with `-uninsttdi` and a legacy Winsock provider with `-uninstlsp`; a missing or stopped Base Filtering Engine service is reported once — procedure_pseudo_code ev_30ab3902c252e6ad.
47. IDMan knows these browser executables by name: browser, palemoon, vivaldi, brave, MicrosoftEdgeCP, seamonkey, orca, MozillaFireBird, NETSCP, Flock, navigator, NETSCAPE, OPERA, launcher, Mozilla, waterfox, msedge, Firefox, chrome, iexplore — search_strings ev_265ff11696d719b8 (0x67f8e0 to 0x67fadc).
48. idmwfp.inf: service `IDMWFP`, start type automatic, depends on BFE, three architectures (x86, x64, ARM64). idmtdi.inf: service `IDMTDI`, system start, x86 and x64 — shipped INF text.

### Hello numbers and pushed messages

49. Message types the monitor sends (complete list of users of its message builder): 1, 3, 4, 5, 8, 11, 12, 18, 24, 100, 102, 151. Type 12 is sent only, never accepted (compare O24) — xrefs ev_768abb2a6f87b64c (0x1002eb40), type constants read in procedure_pseudo_code ev_22d3e18b4751e8cd (3), ev_a2a557d19e8724e5 (4), ev_99a69862e794f42a (18), ev_1d29a15c68b52b3a (5), ev_103b1f7c2c6365fc (8), ev_762870e7c28cd699 (11), ev_b996948f65e02f01 (12), ev_c96fb0c6ec1f3b21 (24), ev_23a7eb77a5749bf6 (102), ev_ce2053f6c9049239 (151).
50. Product text starting `Chrome/` sets family 3, `Mozilla/` family 2, only when the family is not already known. The default window class is used when the protocol number is below 90 or the class item is empty — procedure_pseudo_code ev_714d4c7b082f1056 (0x100321e0).
51. Second hello number (76, 73 or 72 in the shipped extensions): the monitor uses it as a version number for work-arounds: equal to 54 with a family-2 client, below 36, and below 27 when the product text starts `Edge/`. It is also passed with the browser path to 0x180017fe0 — procedure_pseudo_code ev_331e1e2dbce306df (0x10023780), ev_c7812b4fd7c19dad.
52. Third hello number (1031 or 1028) is a capability mask: bits 1, 2 and 4 say that driver events for HTTP, FTP and RTMP are still processed although an extension is connected for that process — procedure_pseudo_code ev_f97371743721054d (0x180013e30), ev_714d4c7b082f1056.
53. Fifth hello number (default 0x01010903) is used as a bit mask indexed by protocol kind (bit kind-1). Together with hello header flag 0x400 it makes the monitor skip driver-originated class 5 events and panel requests whose kind bit is set — procedure_pseudo_code ev_2c1befcc9c27d569 (0x10016b60), ev_3315e86c45e616e0 (0x10022ef0). Protocol kinds: 1 = http, https and the HLS/DASH link forms, 2 = ftp, ftps, 3 = rtmp, rtmpt, rtmpe — ev_7397edaa74c50bd2 (0x100382c0).
54. Type 4 item keys: 1 capture extensions, 2 page-resource types, 3 media types, 4 compressed types, 9 excluded sites, 10 generic content types, 11 panel-excluded sites, 12 selection-panel modifiers, 13 IDM version, 18 to 21 page and site data. Its header flags carry on/off options: 0x400 pass driver events through, 0x200 and 0x100 context-menu variants, 0x40 browser enabled, 0x20 panel mode, 0x2 web-page media — procedure_pseudo_code ev_959a8d4b91b621f7 (0x18003c050), ev_a2a557d19e8724e5 (0x10036420).
55. Type 100 is a keep-alive: it is sent to a client whose hello gave keep-alive seconds, when its timer is due; an incoming type 100 is answered with a type 100 — procedure_pseudo_code ev_467406b843cafa0a (0x10037d80), ev_8bc8d6aaba54d80d (0x10037010), ev_97ba2951fee9de5b (0x10031ce0).

### Capture message (type 13) and the decision

56. Type 13 numbers: request id, second id, time (64-bit, with an older seconds-plus-fraction form), a number used as HTTP status (names as in B1-extension.md O45), protocol kind (low 3 bits), class, a tab value, a 64-bit frame value. Fewer than 6 numbers close the connection. Kind 1 creates an HTTP request object, kind 2 an FTP one; any other kind is answered with failure flag 4 if a reply was wanted — procedure_pseudo_code ev_cb1d6ab9169ee7e7 (0x100334f0), format string 0x1005fbfc in ev_e285989e685162f8, xrefs ev_14234a506a836b34.
57. Items read from type 13 (22 keys): 2, 3, 4, 6, 7, 8, 11, 13, 14, 17, 18, 19, 50, 51, 54, 55, 100, 103, 121, 122, 127, 129 — procedure_pseudo_code ev_331e1e2dbce306df (0x10023780).
58. Class sets the download option word: 1 -> 8, 2 -> 0x10, 3 -> 0x800, 4 -> 0x100 plus a media mark; 0x100000 is always set. Message flags: 1 reply wanted, 0x10 sub-resource, 0x80 / 0x100 / 0x200 set the options 0x4000000 / 0x2000000 / 0x400000 — procedure_pseudo_code ev_f860ed8904c2d4dd (0x1001dd90).
59. URL prefixes `idmdwnl`, `idm0x` and `idmfc` are recognised and stripped, and a one-digit code is kept with the request — procedure_pseudo_code ev_331e1e2dbce306df.
60. The file name is taken from the `filename` parameter of the header tested for `attachment`, else from a `name` parameter of a second header; the extension is cut from that name — procedure_pseudo_code ev_2690a5763016276c (0x10024160).
61. Class 5 (content) is treated as a media manifest: F4M/F4F, M3U8 or a type ending in `mpegurl`, `application/vnd.lumberjack.manifest`, MPD, or a site format (YouTube and other named hosts); class 6 (redirect) records or updates an address pair; class 7 only marks a record — procedure_pseudo_code ev_bd11b0f69d390ea7 (0x100276a0), ev_2690a5763016276c.
62. For requests that did not come from the extension: class 1 or 2 with a media type becomes class 4 (panel) unless the resource host or the page host is in the panel-excluded list; with one configuration byte set, other sub-resources are ignored — procedure_pseudo_code ev_2690a5763016276c.
63. Host-specific code paths are compiled in: youtube.com, googlevideo.com, drive.google.com, docs.google.com, youtube.googleapis.com; facebook.com, workplace.com, fbcdn.net; instagram.com, cdninstagram.com; vimeocdn.com, vimeo.akamaized.net and adaptive.akamaized.net; ok.ru; hls-media.sndcdn.com; vkuser.net, mycdn.me — procedure_pseudo_code ev_2690a5763016276c.
64. Media items have a minimum size per type (table of up to 100 entries); a smaller known size means "leave" — procedure_pseudo_code ev_96145e3087fd19e7 (0x100151d0).
65. Final decision order: same request fingerprint decided within the last 5 seconds (50,000,000 ticks of 100 ns) -> repeat that verdict; empty URL -> 0; browser gate closed -> 1; media mark -> panel path; driver-originated and a question is wanted -> ask the extension (type 12) or the panel controller; otherwise transfer to IDMan — procedure_pseudo_code ev_492861ae34512e0d (0x10016670), ev_4ae6d5cd3f5bf01f (0x1001dfd0).
66. Browser gate: the process name is tested against the enabled, disabled, excluded and known-browser lists. An unlisted program is asked about with a Yes/No box only when `FindApps` is on; the answer is stored in HKCU `SOFTWARE\DownloadManager\IDMBI\<exe>` as `name` and `int` and added to the in-memory list — procedure_pseudo_code ev_5085d99ba9e99d36 (0x10015290).
67. Verdict values: 0 nothing decided, 1 leave to the browser, 2 media panel, 3 taken by IDM, 6 undecided / keep watching, -1 pending — procedure_pseudo_code ev_492861ae34512e0d, ev_157d363f935864e1, ev_ba2f4946dcddd69b.
68. A pending request waits 45 s when its class is below 4, otherwise 5 s; all pending requests sit in one list with one next-deadline timer — procedure_pseudo_code ev_492861ae34512e0d, ev_aeab12084dca593b (0x10038920), ev_66a74060209127f4 (0x10038a40).
69. Verdict routing: driver-originated requests get "take" for 3, "continue" for 6 and "pass" for every other value; extension-originated requests get a type 1 reply with request id and verdict (reply flag 2) — procedure_pseudo_code ev_ba2f4946dcddd69b (0x10012740), ev_6b1a43a1faf33231 (0x10037550).
70. No reply is sent when the message did not ask for one: the verdict is then dropped. When the message came through `POST /client/<id>` the reply goes back on that HTTP connection and the verdict is the `X-IDM-Status` value — procedure_pseudo_code ev_cb2be57f798f1305 (0x1001df80), ev_6b1a43a1faf33231, ev_c1dafb54af412ddf (0x10030be0).
71. Reply header flags: 2 done, 4 failed, 8 not found, 0x14 client busy; HTTP status 200, or 300 when flag 4 is set — procedure_pseudo_code ev_cb79ea53fe662f4d (0x10036990), ev_eddc9f1e87fb7170 (0x10037210), ev_c1dafb54af412ddf.
72. Transfer to IDMan runs on a new thread. COM success gives verdict 3, any other method result 1; the result returns as thread message 0xB1D7 and completes the pending request — procedure_pseudo_code ev_909af79e5c8d3332 (0x10016a10), ev_4acb27223c69d76b (0x10016880), ev_0cfaa8527de6d624 (0x10011380).
73. When a client disconnects, its open type 12 queries are finished with verdict 1 (leave) — procedure_pseudo_code ev_3c0d62ef0e35a7e8 (0x100376f0).

### Queries to the extension and the cookie path

74. Type 12 is sent with "reply wanted" and 9 numbers: event id, request id, third id, time, protocol kind, class, and for extension-originated requests a tab value and a 64-bit frame value (the ninth was not read); the strings include keys 16, 50 and 17. The query kind is the request class, the same enumeration as type 13 — procedure_pseudo_code ev_b996948f65e02f01 (0x10036e60), ev_0b345140edeccaf2 (0x1001e310), ev_f79b377860851a30 (0x10026420), ev_1a557bf53f4b80b4.
75. Type 12 has two callers: the final decision of driver-originated requests (0x10016670) and the media path (0x10016b60); the client must have finished its hello — xrefs ev_6ad19cebcd528cc4, procedure_pseudo_code ev_492861ae34512e0d, ev_2c1befcc9c27d569.
76. The answer to type 12 (type 1) carries code, window, element, tab and cookie length plus items 7, 8, 51, 101, 128, 137; title, cookies and options overwrite the request's own. Code 2 opens a panel at that window and element, code 3 starts the transfer; the request is then finished with the resulting verdict — procedure_pseudo_code ev_157d363f935864e1 (0x10034d70), ev_1b6b7b07e36353d7 (0x1001fa30), ev_a1397dec4397f115 (0x10026560), ev_8963d59a3df554bb (0x1002e700).
77. Type 101 makes a connection a client-list viewer; type 102 sends it one entry per connected client — procedure_pseudo_code ev_0ed8e601819f1620, ev_23a7eb77a5749bf6 (0x10031e20).
78. Type 150 is the hello of a local data client: two numbers are stored in the monitor, the request is answered and type 151 follows. Type 152 asks for the cookies of a URL for client N and is forwarded to that extension as type 24; an unknown client gives reply flag 8, a busy one 0x14. Type 153 asks for the last active browser client — procedure_pseudo_code ev_c7be06060bbd4c1a (0x10037130), ev_ce2053f6c9049239, ev_eddc9f1e87fb7170, ev_c96fb0c6ec1f3b21, ev_eea1fe65f444454e (0x100373a0).
79. idmnmcl.dll is the matching client: exports InitNMC, InitNMC2, GetCks, FreeCks, GetActiveOnWakeup; strings `\\.\pipe\IDMNetworkMonitor.`, `MSG#%u#%u#%u#%u` and the number formats of types 150 and 152 — inspect_native_exports ev_3c4447527b147da8, search_strings ev_5cc0562dbb6dc4da, inspect_pe_imports ev_c1bd6728e6bde131.
80. Type 6 (window announced): flags 0x200, 0x800 and 0x400 give window state codes -2, 1 and -1; item 117 is the title; when no window handle is given the monitor first builds the list of windows it already knows for that client — procedure_pseudo_code ev_82c92d73e48a4173 (0x10032a00).
81. Type 14 flag 0x10 marks one link of a batch: it fills one row of the two-dimensional array (columns 0, 1, 2, 3, 6, 11, 12, 13, 24, 25); without the flag one COM transfer is started. Type 16 hands a content body to a waiting request — procedure_pseudo_code ev_349c8cb6daf669eb (0x10033970), ev_4d4be79f34ca0aab, ev_ae4b9b41a50cf877 (0x100353a0).

### IDMan side

82. The class id {AC746233-E9D3-49CD-862F-068F7B7CCCA4} is stored at 0x686838 in IDMan.exe; the method table at 0x6827b4 holds, after the three standard methods, 0x42da70, 0x42daf0 and 0x427f10 (by the type library order: SendLinkToIDM, SendLinkToIDM2, SendLinksArray) — read_bytes ev_cf1751f05b8c0cfb, ev_cb3ee3e326805196.
83. SendLinkToIDM passes nine values; SendLinkToIDM2 reads further values from a SAFEARRAY variant; both end in one function, 0x42b010, with 34 parameters — procedure_pseudo_code ev_e1dbdee5c3379e57 (0x42da70), ev_92dd6b2f1bf89aef (0x42daf0), xrefs ev_43bbd4ebd7d8b092.
84. 0x42b010 maps `idmcmd://startnetmon/` to main-window message 0x2b49; a download record goes to the main window as message 0x2b3e, or 0x2b44 in one case, by an asynchronous post — procedure_pseudo_code ev_65d47ad5d20711dd.
85. When option bit 0x1000000 is set the 0x2b3e message is sent synchronously and its result decides the outcome — procedure_pseudo_code ev_65d47ad5d20711dd.
86. Result constants: 0x80004001 ("not implemented") on the refusal exit at 0x42b766, reached from an early test, from a check that returned -25, and from a synchronous result of 0; a general failure constant 0x80004005 at 0x42b326; success otherwise — read_bytes ev_0a6b1c213ae11437, ev_1a0b5f66346ec030, procedure_pseudo_code ev_65d47ad5d20711dd.
87. Chrome-family extension key: `<base>\<extension id>` value `path` = full path of `IDMGCExt.crx`, or `IDMEdgeExt.crx` for the second id; the id is chosen from the same two values as O1 — procedure_pseudo_code ev_7464627e373604d1 (0x41b7c0).
88. Firefox: HKCU `Software\Mozilla\Firefox\Extensions` is opened read-only; the package is `idmmzcc2.xpi` or `idmmzcc3.xpi`, chosen by a test before it — procedure_pseudo_code ev_b59e11d51f36ef56 (0x418530).

### Kernel filter, architecture only

89. Device `\Device\IDMWFP`, link `\DosDevices\IDMWFP`; the device security text is `D:P(A;;GA;;;AU)` (full access for authenticated users) — list_strings ev_1119e415ced550cf, xrefs ev_29999ed89253bdb6 (0x14000dc10).
90. Callout layers in one registration function: ALE flow established v4/v6, ALE receive-accept v4/v6, stream v4/v6; on Windows 7 and later additionally ALE connect-redirect v4 (two callouts), on Vista ALE auth-connect v4 plus outbound transport v4. The layer identifiers were matched byte by byte with the documented values — procedure_pseudo_code ev_04f1acdabb3831de (0x14000e2e0), xrefs ev_4089ac57b5f9d4db, ev_dee65496588b55b2, ev_0f034c2d7cbedb81, ev_11296f988e009ec2, ev_6b3c2a61405304e3, ev_004c30e0a0e9717a, ev_8c190e1f38888ecc.
91. The driver both observes and changes traffic: stream data copy, stream injection, clone plus transport-send injection, and per-flow context. It imports no cryptography library and contains only clear-text protocol words (HTTP headers, FTP-like replies, RTMP commands) — inspect_pe_imports ev_557823b0d6132d30, list_strings ev_1119e415ced550cf.
92. Virtual address: built-in default 0.1.0.1 (bytes 00 01 00 01 at 0x1400246c0) and port 1001 (0x3E9 at 0x1400246c4), overridden by the service parameters `RedirectAddr` and `RedirectPort`; if either is 0 the version value that selects the redirect layers is set to 0 — read_bytes ev_0b39dd6730919861, procedure_pseudo_code ev_a6049bc5eac430b3 (0x14000e690).
93. The driver keeps a kernel socket bound to 127.0.0.1 and the virtual port (0x140004050). A send-side function rewrites ports and the remote address between the virtual endpoint and 127.0.0.1 (0x140002fe0). The filter conditions use the same address and port — procedure_pseudo_code ev_8b665e7095e48e76, ev_364a7778e2a2e3b7, ev_4f65c499538902b2 (0x140003a50), xrefs ev_97633aa9e5a54fce, ev_ea78d601f1b978c1.
94. A clear-text WebSocket request whose Host is `127.0.0.1:1001` or `0.1.0.1:1001` is recognised, and the line `X-IDM-ProcessId: <pid>` is added to it — procedure_pseudo_code ev_6218d208ff37769c (0x14000d320).
95. A "take" verdict makes the driver answer the browser itself: `HTTP/1.0 204 Intercepted by the IDM Advanced Integration` with `Connection: close` (HTTP), and a `426 Intercepted by the IDM Advanced Integration` line (a three-digit reply form) — procedure_pseudo_code ev_986f00e3ebbb5319 (0x14000b710), ev_890fa004529e2a82 (0x140007920).
96. Control-code purposes seen from the monitor: handshake, register (event, version, port), get next event, two older verdict forms, key state with foreground process, verdict, process by port — procedure_pseudo_code ev_5e7c4c0251352339, ev_73cd930a35d56a1c, ev_85618d1b18f2138d, ev_2202a15b250fa1f9, ev_a8d5e9f53221befb.
97. A proxy/antivirus process list is also compiled into the driver. idmtdi64.sys imports TDI.SYS helpers and no filter-platform library, so it is the older form — xrefs ev_0797534d79447ad6 (0x1400029b0), inspect_pe_imports ev_0f2ca3ea1cb65940.

### Keys, button, panel

98. idmmkb.dll is a separate older key library: a keyboard hook (hook type 2) and a mouse hook, exports InstallHook, RemoveHook, GetAltState, GetCtrlState, InstallMouseHook, RemoveMouseHook, NeedPrevent, NeedForce. A key press counts for about one second; its process names are IE-family browsers and it refers to `IDMIECC.dll` — inspect_native_exports ev_5b61e0998707d9ac, search_strings ev_a887374e3dbe813e, procedure_pseudo_code ev_0170a64cb510538e (0x10002250), ev_be8eec6bf8704652 (0x10001e00).
99. The floating button/panel is window class `IDM Download Button class`, created as a child window (style child) of the window given to it, extended styles topmost and no-parent-notify, plus layered when one flag is set; its size and place come from fields computed first, then it is shown — procedure_pseudo_code ev_40a4e48cf7a09948 (0x100055d0 of idmbrbtn.dll), inspect_pe_imports ev_07def10e25a4d00d.
100. DPI: the library finds the monitor of the parent window and registers a scale-change event when the system offers it (`GetScaleFactorForMonitor`, `RegisterScaleChangeEvent` from `SHCORE.DLL`); a 500 ms timer runs for panels that stay — procedure_pseudo_code ev_40a4e48cf7a09948, search_strings ev_be287cf52c151c6c.
101. The button is updated through private window messages 0x40B to 0x410; SetIDMButtonValue3 finds the button by class name plus a stored id and sends 0x410. The panel text is passed at creation as separator-coded text — procedure_pseudo_code ev_42baf2d7f182c795 (0x100031d0), ev_64db4c301f30d2a3 (0x100045f0), ev_ceb05380778b3121 (0x10002eb0).
102. idmbrbtn.dll has its own COM call sites (0x100027c0, 0x10007690, 0x10007bdf) and texts for "cannot transfer", different elevation levels and a browser run as administrator; settings `PanelX`, `PanelY`, `MinPanelShowTime`, `SelectView`, `PanelView`, `ShowAllMediaOptions` — find_xrefs_to_name ev_881c05f0543af585, search_strings ev_be287cf52c151c6c, inspect_native_exports ev_ba52ca206551997f.
103. Panel-controller window: class `IDM_Download_Panel_controller2_class`, title = process id, searched for the process and up to 25 parents; WM_COPYDATA 0x466 is sent only with capability bit 4 and for protocol kind 3 (RTMP), otherwise the verdict is 1 — procedure_pseudo_code ev_d5760e2e254105b5, ev_33f072fafcc378d9 (0x10017040), ev_163cbab4aa8398ec.

### Elevation helpers, file types, settings

104. idmBroker.exe is an out-of-process COM server; on registration it writes per-user IE `Low Rights\ElevationPolicy\{15B851AF-A4B9-43EF-97D3-28E1B4A5DB9B}` with AppName, AppPath and Policy. Its strings are the panel, key, exclusion and file-type settings — procedure_pseudo_code ev_a31e8a957fe560f6 (0x404d10), search_strings ev_b9845a6a47bdd92b, inspect_pe_imports ev_9d054a9c6ddf609e.
105. MediumILStart.exe waits 500 ms, creates one out-of-process COM object (a second try after 1 s), releases it and exits — procedure_pseudo_code ev_dd7a77e365bc7d6c (0x401000), inspect_pe_imports ev_2d93cd68e20861a1, search_strings ev_458f72b9c5227afe.
106. idmfsa.dll is a COM library with proxy/stub code and interface names `IIDMEFSAgent`, `IIDMEFSAgent2`, `3`, `5`, `7`, `8`. It imports file copy, move, delete, folder creation, file time and token integrity functions, and refers to `DllHost.exe`, the UAC policy key, `Shell Extensions\Blocked`, Chrome `ExtensionManifestV2Availability` and SCHANNEL `TLS 1.3` client settings — inspect_native_exports ev_887563ec63022ae1, inspect_pe_imports ev_10b8b4614fbec2d9, search_strings ev_bbe0b05a409876ce, xrefs ev_07733f23c88c285d, ev_803c138bd031b03c, ev_5c843599c9a8e217, ev_e7427d9284f35f0d, ev_2a897d9c379a5ce5.
107. idmftype.dll exports `IDMFileType` and `IDMExtensionForMimeType`, names `IDMFType.dat` beside `ExePath`, and contains a content-sniffing engine (empty file, very short file, ASCII, UTF-8, UTF-16, ISO-8859 text, audio properties, ID3 fields) — inspect_native_exports ev_4b14f55b5a8d9ee0, search_strings ev_2600aa9c970ca3c5.
108. Data files: `IDMFType.dat` 185,031 bytes, magic `IDMFTYPE`, entropy 8.0 bits per byte; `idmfc.dat` 4,608 bytes, entropy 7.96; `defexclist.txt` 89 wildcard URL patterns (65 http, 24 https, 87 with `*`) for site noise; `idmfc.dat` is named in idmBroker.exe (0x419f9c) — file bytes read directly, inventory ev_a266430f60f6d397, search_strings ev_b9845a6a47bdd92b.
109. Monitor settings under HKCU `SOFTWARE\DownloadManager`: DebugFlags, EnableDriver, DriverPassThrough, FindApps, CatchServices, CatchLocalConnections, CatchSecureRTMP, ShowAllMediaOptions, RecordTraffic, idmvers, AppDataIDMFolder, ExePath, Extensions, ExceptionServers, PanelExceptionServers, ProxyApps; subkeys SpecialKeys, IDMBI\<exe>, DwnlPanel, DwnlSelPanel, menuExt — read_bytes ev_ec991a3f6672769a, procedure_pseudo_code ev_bf61700917994acd.
110. Built-in defaults: EnableDriver 0, FindApps 0, CatchServices 0, CatchLocalConnections 1, CatchSecureRTMP 0, RecordTraffic 0, text scale 100; list sizes: capture extensions 55, page resources 13, media-panel types 25, compressed 8, generic MIME 7, excluded user agents 13, browsers 60, excluded processes 46, proxy/antivirus 31 — procedure_pseudo_code ev_e2042a48d4b353e8 (0x180015220), search_strings ev_85eda742e2e95969.

## Inferred

1. The extension's address 127.0.0.1:1001 / 0.1.0.1:1001 is a virtual endpoint: 0.1.0.1 is the driver's default redirect address, the driver keeps port 1001 reserved on 127.0.0.1 and recognises the Host text, and the monitor's real port is system-chosen and only the driver knows it — because O19, O20, O92, O93, O94.
2. Without the driver the WebSocket/HTTP route cannot reach the monitor, so the native host is then the only route and the normal fallback — because O19 (unknown port), O92 (redirect off when values are 0), O110 (EnableDriver 0 by default), O3.
3. The monitor normally lives inside explorer.exe; IDMIntegrator64.exe is the fallback and IDMan.exe the 32-bit case — because O11, O12, O13.
4. HTTPS content is invisible to the driver, so for HTTPS only the extension supplies captures — because O91 (no cryptography, clear-text words only) and O34 (only HTTP, FTP, RTMP events).
5. Capability 1031 (Chrome, Firefox) lets the driver still handle HTTP, FTP and RTMP of that process; 1028 (Opera, Yandex) only RTMP — because O52 and the hello values in B1-extension.md O8.
6. A refused capture goes back to the browser only when the extension waits for the answer (reply wanted, or the synchronous HTTP form); otherwise the browser is not told — because O69, O70.
7. A user who cancels the IDMan dialog is not reported to the monitor or the browser, because the hand-off is an asynchronous post and success has already been returned; only the synchronous option bit could carry it — because O72, O84, O85, O86.
8. The button/panel library hands its choice straight to IDMan by COM, so its elevation warnings concern a browser running at a higher level than IDMan — because O102.
9. idmfsa.dll is an elevated "file system agent": a COM object in DllHost that does protected file work and a few policy changes — because O106.
10. MediumILStart.exe exists to start a COM server at medium integrity from an elevated installer, so IDMan does not run elevated — because O105 and its name; the class is not decoded.
11. idmnmcl.dll gives IDMan current browser cookies on demand — because O78, O79.
12. The 5-second fingerprint memory exists because the same request can arrive from the driver and from the extension — because O35, O65.
13. The send-side rewriting function is the Vista path of the redirect, because only the Vista layers need rewriting — because O90, O93.
14. The fifth hello number and header flag 0x400 let an extension that observes media itself avoid duplicates from the driver — because O53.

## Unknown

1. Verdict of a request whose 45 s / 5 s deadline passes. Settled by the expiry routine called from the event loop (0x10011380).
2. Allowed-origin literals and the hello item 125 literal (stored obfuscated). Settled by their de-obfuscated bytes; O1 gives the likely Chromium and Mozilla ids.
3. Conditions of the first refusal exit of 0x42b010 and the meaning of the result of message 0x2b3e (its handler 0x49b440 is not a known procedure). Settled by the test before 0x42b74a and by disassembling 0x49b440.
4. Remaining bits of the fifth hello number (8, 11, 16, 24), capability bit 0x400, and whether the second hello number is recorded by 0x180017fe0. Settled by that function and the family code.
5. Class and interface started by MediumILStart.exe (ids at 0x4092a0, 0x409290) and the interface of idmBroker.exe. Settled by reading those bytes and the type library.
6. Payload formats of `IDMFType.dat` and `idmfc.dat`. Settled by the decoders in idmftype.dll and idmBroker.exe.
7. Registry hive and caller of the Chrome policy change in idmfsa.dll. Settled by the calling code.
8. Security of the pipe and the loopback port at run time, the ninth number of type 12, and the priority value of its answer. Settled by a permitted runtime observation or the missing fields of 0x1001e310.
9. Differences of the ARM64 driver (idmwfpAA.sys) and the 64-bit message handlers: message behaviour was read on the 32-bit file. Settled by reading those files.
10. idmtdi64.sys beyond imports. Settled by its decompilation.
11. Whether Explorer loads the overlay on a given machine (overlay slots are limited). Settled by a permitted runtime check.
12. What happens when IDMan is not running and the mutex exists but the monitor is dead (pipe connect fails). Settled by the host's error path with a stopped monitor at run time.
13. Type 6 header flag 0x10 and the remaining bits of type 8 header value 1152 (0x480). Settled by the handlers 0x10032a00 and 0x18003beb0 fully read.

## Data the spec needs

### Endpoints and names

| item | value | Observed |
|---|---|---|
| native host | `com.tonec.idm`, stdio, 32-bit length prefix, no size limit | 1, 5, 6 |
| pipe | `\\.\pipe\IDMNetworkMonitor.<session id>`; 255 instances, 4 KiB / 128 KiB, 60 s, default security | 3, 18 |
| monitor mutex | `Local\IDMEventMonitor` | 4, 16 |
| virtual loopback | `127.0.0.1:1001`, `0.1.0.1:1001` (default redirect 0.1.0.1:1001) | 20, 92, 94 |
| WebSocket sub-protocol | `plugin.v3.internetdownloadmanager.com` | 20 |
| HTTP side paths | `POST /client/<id>` (4 MiB), `GET /status/<text>` | 21 |
| COM class / interface | {AC746233-E9D3-49CD-862F-068F7B7CCCA4} / {94D09862-1875-4FC9-B434-91CF25C840A1} | 4, 29, 82 |
| panel-controller window | `IDM_Download_Panel_controller2_class`, WM_COPYDATA 0x466 | 103 |
| driver device | `\\.\IDMWFP` (fallback `\\.\IDMTDI`) | 33, 89 |

### Timers and limits

| item | value | Observed |
|---|---|---|
| pending verdict | 45 s (class below 4), else 5 s | 68 |
| duplicate memory | 5 s | 65 |
| HTTP client body | 4 MiB | 21 |
| overlay thread guard | 20 wake-ups per second for 6 s | 14 |
| button timer | 500 ms | 100 |
| keep-alive (type 100) | client-chosen seconds | 55 |
| key memory in idmmkb | about 1 s | 98 |
| driver revision accepted | 35 and up | 33 |

### Hello numbers

| position | content | Observed |
|---|---|---|
| 1 | protocol number; thresholds seen: 90, 91 (older ones 6, 8, 12 in saved evidence) | 25, 26, 27 |
| 2 | extension version number (54, below 36, below 27 special cases) | 51 |
| 3 | capability mask: 1 HTTP, 2 FTP, 4 RTMP also handled by the driver; 0x400 undefined | 52 |
| 4 | process id (0 = find out) | 25 |
| 5 | protocol-kind mask, default 0x01010903 | 53 |
| 6 | client id (0 = allocate) | 25, 26 |
| 7 | keep-alive seconds | 55 |
| 8 | one more number, default 2 | 25 |

### Message types on this channel

| type | direction | purpose |
|---|---|---|
| 1 | both | answer; header flag 2 done, 4 failed, 8 not found, 0x14 busy |
| 2, 17, 101, 150 | in | hello of extension, native host, list viewer, data client |
| 3, 4, 18 | out | environment, settings and lists, site rules |
| 5, 6, 7, 8, 9, 10 | in (5 and 8 also out) | window, panel, rectangle traffic |
| 11, 12 | out | 12 = classify or locate |
| 13 | in | captured, media, content or redirect request |
| 14, 15, 16 | in | one link, batch header, content body |
| 19, 21, 23 | in | page variables, tab title, player announcement |
| 24 | out | cookies for an address |
| 100 | both | keep-alive |
| 102, 151 | out | client list, answer to the data client |
| 152, 153 | in | cookies for a client, active client |

### Verdicts, classes, protocol kinds

| value | meaning | Observed |
|---|---|---|
| verdict 0, 1, 2, 3, 6, -1 | nothing, leave, panel, taken, keep watching, pending | 67 |
| class 1, 2, 3, 4, 5, 6, 7 | captured before headers, captured at headers, forced, media, content manifest, redirect record, mark only (class names 1-6 from B1-extension.md data table; 5, 6, 7 also seen here) | 58, 61 |
| protocol kind 1, 2, 3 | http(s) and HLS/DASH link forms, ftp, rtmp | 53 |

### COM hand-off

| item | value | Observed |
|---|---|---|
| fields | url, referer, cookies, data, user, password, path, file name, flags; extra fields in an array variant; batch = two-dimensional array, 27 strings per link, columns 0, 1, 2, 3, 6, 11, 12, 13, 24, 25 used by the capture path | 29, 30, 81, 83 |
| result mapping | success = taken (3), anything else = left to the browser (1) | 72 |
| option bits set by the monitor | 8, 0x10, 0x100, 0x800, 0x100000, and 0x400000 / 0x2000000 / 0x4000000 from message flags | 58 |

### Default lists (shipped; 0x180015220 and 0x1800609e0 to 0x1800614c0, O42, O110)

- Capture extensions (55 entries): `3GP|7Z|A0*|A1*|AAC|ACE|AIF|APK|ARJ|ASF|AVI|BIN|BZ2|EXE|FLAC|GZ|GZIP|IMG|ISO|LZH|M4A|M4V|MKV|MOV|MP3|MP4|MPA|MPE|MPEG|MPG|MSI|MSU|OGG|OGV|PDF|PLJ|PPS|PPT|QT|R0*|R1*|RA|RAR|RM|SEA|SIT|SITX|TAR|TIF|TIFF|WAV|WMA|WMV|Z|ZIP`
- Media-panel types (25 entries): `3GP|ASF|AVI|F4V|FLV|M4A|M4V|MKV|MOV|MP3|MP4|MPEG|MPG|OGG|OGV|QT|RA|RM|TS|TSA|TSV|WAV|WEBM|WMA|WMV`
- Page-resource types (13 entries): `CSS|JS|JSON|CRL|OCSP|APNG|GIF|ICO|JPEG|JPG|PNG|SVG|WEBP`
- Compressed types (8 entries): `JSON|GZ|Z|BZ2|BIN|ZIP|GZIP|LZH`
- Generic MIME types (7 entries): `application/download`, `application/force-download`, `application/x-msdownload`, `application/octet-stream`, `binary/octet-stream`, `text/plain`, `text/html`
- Excluded user agents and plug-ins (13 entries): `CAB|CLASS|SWF|XAP|NSPlayer/*|Windows-Media-Player/*|RMA/*|SlingMediaClient/*|DivXWebPlayer/*|DivXPlusWebPlayer/*|DivX|veoh-*|*Player`
- Page data list 20 (13 entries): `TXT|HTM|HTML|CSS|JS|APNG|GIF|ICO|JPEG|JPG|PNG|SVG|WEBP`; list 21: `/*-internal-*/**`
- Browsers (60 entries): `chrome|new_chrome|old_chrome|gcswf32|MicrosoftEdgeCP|msedge|browser|UCBrowser|centbrowser|maelstrom|citrio|chromodo|iexplore|firefox|palemoon|plugin-container|Safari|WebKit2WebProcess|FlashPlayerPlugin_*|MozillaFirebird|fastbrowser|gsfbwsr|iron|k-meleon|MYIE|Spider-Man*|NETSCAPE|msn6|msn|waol|AOLDesktop|aolbrowser|NetCaptor|alhlp|dragon|Maxthon|TheWorld|seamonkey|flock|orca|avant|webfreer|navigator|sbrowser|SBRender|epic|qupzilla|torch|vivaldi|scout|SZBrowser|AvastBrowser|brave|slimjet|Sleipnir|iridium|waterfox|whale|cliqz|2345Explorer`
- Proxy and antivirus processes (31 entries): `proxy|*proxy|proxy*|avp|avwebgrd|AvastSvc|avgnsx|ekrn|AdMunch|TmProxy|privoxy|Proxomitron|WebProxy|aoltpsd3|3proxy|FreeProxy|polipo|ASProxy|RPS|ServicepointService|EasyRedirect|SrCoreSvc|astrill|PsClikSeguro|AdguardSvc|AllProxyService|AdAwareService|LavasoftTcpService|ISUSPM|BHipsSvc|Proxifier`
- Excluded processes (46 entries): `idman|services|svchost|lsass|wininit|mnmsrvc|wermgr|dexplore|msfeedssync|dap|regetdx|regetjr|regetpro|ida|fdgo|flashget|NetAnts|NetLeech|stardown|getright|navapw32|vpc32|SymProxySvc|morpheus|LuComServer*|ccApp|avguard|avgupd|ccSvcHst|update|zlclient|icq|qip|pcictlui|prevx|vsmon|iswupde|roadie|npswf32_flashutil|avgmfapx|divxwebplayerinstaller|getplusplus_adobe|SDKSetup|streamtransport|setupdownloader|windbg`
- Site exclusions: `defexclist.txt`, 89 wildcard URL patterns (O108).

### Registry and policy points

| key | use | Observed |
|---|---|---|
| HKCU `SOFTWARE\DownloadManager` (`ConfigTime` = change signal) | all monitor settings | 39, 109 |
| HKCU `...\DownloadManager\IDMBI\<exe>` `Int`, `name` | per-browser on/off and answer to the ask box | 41, 66 |
| HKCU `...\SpecialKeys` `UseKeyToForce/Prevent`, `ShiftF/P`, `CtrlF/P`, `AltF/P`, `InsF`, `DelP`, `CheckMouse` | force and prevent keys | 40 |
| HKLM `SOFTWARE\Internet Download Manager` `InstallStatus`, `MaxClientId`, `AdvIntDriverEnabled2` | lifecycle signal, client ids, driver switch | 4, 14, 26, 46 |
| HKCU `SOFTWARE\Policies\Google\Chrome` `ExtensionManifestV2Availability` = 2 | keeps a Manifest V2 extension usable | 45 |
| HKCU (or HKLM) `...\NativeMessagingHosts\com.tonec.idm`, `...\Extensions\<id>` `path` | browser installation | 43, 44, 87, 88 |
| service parameters `RedirectAddr`, `RedirectPort` | virtual address of the driver | 92 |

### Answers to the unknowns of B1-extension.md

| B1 unknown | answer | Observed |
|---|---|---|
| 1 (who serves 127.0.0.1:1001) | the monitor DLL; the driver redirects the virtual address and adds the process id | 19, 20, 92-94, Inferred 1 |
| 2 (76/73/72, 1031/1028, 0x01010903) | extension version number; driver-allowed protocols; protocol-kind mask used with flag 0x400 | 51, 52, 53 |
| 3 (list contents) | see Default lists | 42, 110 |
| 4 (query kinds, reply codes) | query kind = class; answer code 2 panel, 3 transfer; reply flags 2 ok, 4 failed; type 6 flags = window states; types 6/8 full flags partly open | 67, 71, 74, 76, 80, Unknown 13 |
| 7 (refused Chromium capture) | answered only if a reply was asked; no re-opening of the address was found | 69, 70, Inferred 6 |
| 8 (type 100) | keep-alive, period from hello number 7 | 55 |
| 12 (host manifest, origins, relay) | manifests, two Chromium ids, one Mozilla id, plain relay | 1-9 |

### Legacy components that can be dropped

- IE only: IDMIECC.dll / IDMIECC64.dll (exports InstallNSH, GetListenerState; WinINet and urlmon imports), IEMonitor.exe, IEExt.htm, IEGetAll.htm, IEGetVL.htm, IEGetVL2.htm, idmBroker.exe (IE protected-mode policy, O104), IDMGetAll(64).dll and downlWithIDM(64).dll (COM registration exports only) — inspect_native_exports ev_cc2e988280ad6b36, ev_a05bf47ab1db09d8, ev_4707ad1e22355728, inspect_pe_imports ev_c61b9fb09e6a8afc, ev_3d85d6fd265bfb31, inventory ev_a266430f60f6d397.
- Old Firefox / Netscape / Opera: idmcchandler2(_64).dll, idmcchandler7(_64).dll (exports `IDMMzCC_*`), idmmzcc7(_64).dll, idmmzcc.xpi, idmmzcc2.xpi, IDMOpExt.nex, IDMGCExt59.crx, idmmkb.dll — inspect_native_exports ev_28b778e454916070, ev_13d5d7bec1b86c6d, inventory ev_a266430f60f6d397, O98.
- Old driver and proxy helpers: idmtdi32/64.sys, oldjsproxy.dll (proxy auto-config exports) — inspect_pe_imports ev_0f2ca3ea1cb65940, ev_963e862032f973b4, inspect_native_exports ev_eeaf4fcee7846517.

## Weaknesses and gaps

1. The capture brain runs inside explorer.exe through a shell icon-overlay class with a limited number of slots; a crash or unload there stops capture for the whole desktop (O11, O12, O14).
2. The native host exits after launching IDMan and relays nothing that time; the browser sees a dead connection and no reason (O4, O9).
3. Pipe and loopback server use default security and no peer authentication that was seen: a local process can connect, say hello and receive the settings push; a loopback TCP listener is open to every local process (O18, O19, O20, O23, O27, O28).
4. `POST /client/<id>` and `/status/` answer with `Access-Control-Allow-Origin: *` and need only a small integer id, so a local program or a web page that reaches the port could address a client (risk, not tested) (O21, O22, O94).
5. The wire format is positional numbers in text inside a JSON string; hello, type 13, type 14 and type 12 depend on field positions and version thresholds (O22, O25, O50, O56, O74).
6. The host sets no message size limit; the sender controls memory use (O6).
7. The driver sees only clear-text HTTP, FTP and RTMP; HTTPS capture depends on the extension alone (O34, O91, Inferred 4).
8. Low-level global keyboard and mouse hooks run in a process that normally lives in Explorer (O37, O12).
9. A verdict can wait up to 45 s, and a refused or cancelled capture is often not told to the browser (O68, O70, Inferred 6, 7).
10. Browser, site and process lists are compiled in and dated (NETSCAPE, MSN, AOL, Flash plug-ins, old download managers); new browsers need a program update (O42, O47, O63, O110).
11. A Manifest V2 extension is kept usable by writing a Chrome policy value into the user's registry; this ends when the browser drops the policy or an administrator controls it (O45, O106).
12. Configuration travels through the registry with a time value as the change signal, and a per-browser answer is written there; any process of the user can change it (O39, O41, O66).
13. The elevated surface is wide: a COM agent with file copy/move/delete and policy rights, an IE elevation policy for a broker, an installer that adds drivers (O46, O104, O106).
14. ARM64 has no integrator path (IDMIntegrator64.exe refuses it) and the driver is a separate build (O13, O48).
15. Site logic is in the native library: a page change needs a new binary; a data-driven replacement could update alone (O61, O63).
16. Diagnostics are weak: exit code 0 on host failure, verdicts dropped without a reply, one fixed error box for most COM failures (O9, O70, O72).
17. The driver's device accepts full access from any authenticated user, so any program in a session can talk to it (O89).
18. The button is a child window of a foreign window with topmost style (O99): cross-process child windows share input state, so a hung monitor can affect the browser's input (inferred risk from the window style, not tested).
