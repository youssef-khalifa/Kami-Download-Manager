# Queues, scheduler, interface and automation findings

Target: IDMan.exe 6.42.35.2 (32-bit, image base 0x400000), its shipped resources, `Languages\*.lng` files and `idmantypeinfo.tlb`. Static and read-only throughout. Addresses are IDMan.exe virtual addresses. "lng N" means key N of the shipped file `Languages\template.lng`. "dialog N [id]" means a PE dialog resource of IDMan.exe and a control id inside it. "value X" means a registry value under `HKCU\Software\DownloadManager` unless another key is named. Registry value names are quoted as observed, including the program's own spellings ("Pasword", "Pasive", "Visiblity").

Method note: option values were mapped by listing every procedure that calls the registry value APIs (xrefs of their imports) and reading the procedure code of the option pages. Where a value was seen in a page's code but not tied to a control, it is marked as such in Inferred or Unknown.

## Evidence index

| evidence_id | tool | what it covers |
|---|---|---|
| ev_0b37ba73395d6459 | inspect_pe_resources (IDMan.exe) | every dialog, menu, toolbar, string table, DLGINIT and the manifest |
| ev_6892412d74d00ceb | inspect_pe_resources (IDMGrHlp.exe) | grabber helper resources |
| ev_8329a472fbad8e98 | inspect_pe_imports (IDMan.exe) | imported Windows APIs (including power and shutdown calls) |
| ev_841c3c9fa81f5cb4 | search_strings | 440 C++ class names |
| ev_9ffa2941689493b3, ev_86dd30b12ea48abc | search_strings + xrefs | registry paths and the procedures using them |
| ev_adf9afd033f3922e, ev_0baef13c4489734b | search_strings | setting-name strings and their addresses |
| ev_e8c718e585c44763, ev_d332793851cf072a, ev_72f079b868854495, ev_e69edb4669bb0fbe | xrefs of RegSetValueExA/W and RegQueryValueExA/W | every procedure that reads or writes registry values |
| ev_558a234f24b4cb21 | search_strings | queue and scheduler strings |
| ev_8943f78a6a44f3bd, ev_403e59d229e23d57 | procedure_pseudo_code 0x528f70, 0x49f500 | schedule defaults, queue construction |
| ev_682784d8789dac1b, ev_e158da9a80a13111, ev_59f6f48eff7fda28, ev_cf28b773cc83d2bd, ev_ac8e7c451fdc5d70 | pseudo code 0x49ea50, 0x529140, 0x529ee0, 0x49e480, 0x49e5c0 | queue and schedule files |
| ev_e4422dff0e7223e7, ev_a4ab1c3742853843, ev_a86006f460680441, ev_64c125caee13e9a8 | pseudo code 0x528a60, 0x528c70, 0x49df40, 0x49f040 | registry mirror of the main queue |
| ev_5611eea105d0999b | pseudo code 0x49d180 | download limits |
| ev_cd967600c325f1bc, ev_a4afa6b30389f65d | pseudo code 0x52c4f0, 0x52bf00 | Schedule tab |
| ev_123a4ae010e5692b, ev_21fc25a72ff04753, ev_48760e70eabe4936, ev_43698694f434ce89 | pseudo code 0x51c240, 0x51bc30, 0x51b980, 0x49e6a0 | queue array |
| ev_94b63caa6c85e757, ev_849c07b85fe4bd14, ev_957692fcccc4e5fa, ev_b70d46ac6bdd2413, ev_b15260638d0b92e1 | pseudo code 0x49ecb0, 0x49edd0, 0x49f470, 0x49f2a0, 0x49f3a0 | queue item edits |
| ev_956cebe9d6ebb28b, ev_0fb5e3c7cd39eb91, ev_7b69ac255e678c5a, ev_fcea5bdd43fca7ba, ev_920a2f7f43dd55c3 | pseudo code 0x467550, 0x49dfc0, 0x49f330, 0x49e1a0, 0x49efd0 | queue pump |
| ev_76da3fffe83f07ba, ev_66331d7b5737e663, ev_2fba62cd607211d6, ev_95b58dd50e83251e, ev_ec7e8d52c2dedc53, ev_48e44526ede2694d, ev_5fb9ea80316d6453, ev_807efb60769e2ac5, ev_d1857def11ecfccc | pseudo code 0x472290, 0x4806e0, 0x480ad0, 0x51bf30, 0x529410, 0x529db0, 0x4c6170, 0x52a5a0, 0x52a7f0 | start, stop/finish, periodic check, schedule evaluation, grabber schedule |
| ev_20862ee004656dd3, ev_b626270535894a50 | pseudo code 0x529660, 0x51bfc0 | next start and nearest queue |
| ev_c73dca3326686406, ev_006714ce734778cc, ev_3f4a14ddc6a4ccec, ev_05cbc9f2babb3d95, ev_2b05df27825e8802, ev_98554c92d8d89704, ev_33836f5914c62fb6 | pseudo code 0x478470, read_bytes 0x458580, pseudo code 0x478100, 0x4781f0, search, read_bytes 0x496a31 | power events, wake timer, warning, wake command |
| ev_45d385fb8ea66b52, ev_87b588e156b18cbd, ev_689b6f454b961297 | search_strings, xrefs of imports | no Task Scheduler names; shutdown, sleep and keep-awake calls |
| ev_899b70df45e8d3e4, ev_b5e80285101f0b7a, ev_9a022e8c10938378, ev_8030efe490c39e0d, ev_b7d376900ba53a9f, ev_c5ae5978f5a80708, ev_c786512b0bd2d555, ev_c0fc6866a27eacbd | read_bytes 0x4873f0 (three chunks), 0x488b70, 0x488ad0, 0x488700; pseudo code of start-up | main window timers |
| ev_eb525fd37881bcbe, ev_f0e63f3e526ac84c, ev_d26161aeb1299ac5, ev_3b7254309504258b | pseudo code 0x454e40, 0x455210, 0x4556c0, 0x454cc0 | command-line parser |
| ev_0b9c38895c174828, ev_01d5e90125bddf8b, ev_a829009e647957fc, ev_371f0114bab13af3, ev_acd59aa687c2767d, ev_f0a7a74c72d725e8, ev_6f16487a9f02bf36, ev_ecdecdde070fd4fd | pseudo code 0x44dbd0, read_bytes 0x4900c7, pseudo code 0x48aef0, 0x481a40, read_bytes 0x4923d5, pseudo code 0x489c70 | single instance, forwarding, exit / hang-up after a download |
| ev_f46f42a20f296a55, ev_72a5058fa9cace67, ev_a53558faf635471c, ev_f6a50f3e4e2baae0, ev_f384f57b6d9084e8 | procedure_assembly 0x48fe30, read_bytes jump tables | dynamic command ids |
| ev_94fa260d5e37d75b | read_bytes 0x68a5a8.. | main window message map, 154 entries |
| ev_7c52566b0857f430, ev_d6c2f7c58ba53dfb, ev_3390b657d0b9823f, ev_84ef807bb20d8cc1, ev_db6a9111470cdb2b, ev_0f9eccf04ee6b0db, ev_201d25a65fb1952a | pseudo code 0x44cb30, 0x4534c0, search_strings, read_bytes 0x682730, 0x682760, 0x686838, 0x682720 | COM registration, class and interface ids |
| ev_14dcb45a781b1bda, ev_fdfd78518f6cb7e8, ev_b5086adc6b9bf209, ev_13ff4c3bed6cbe9a, ev_0313b5ca7c24f03d, ev_aeb1dbd4b3e4aac1, ev_eef57115f7871fa9, ev_3b19f3c0055d02bd | pseudo code 0x45e630, 0x508160, 0x509510, 0x508230, 0x508580, 0x5091d0, 0x509980, 0x509ff0 | options sheet and General page |
| ev_fc6fd9cc70374529, ev_8f546148976c1367, ev_306c75b9f490f422 | pseudo code 0x507430, 0x507630, 0x507830 | File types page |
| ev_fc99c66ce6b416f2, ev_c6e66ae2f49fd92e, ev_96ce04267edf4d95, ev_96701653fbba9531 | pseudo code 0x50e260, 0x50e550, 0x50eb20, 0x50f350 | Save to page |
| ev_ee6808baacde6685, ev_2a63a05f982cb5b0, ev_8235294be207e1dd, ev_bf2180d6f4652f05, ev_1d6a5190307ad640, ev_adcfc88ba3ab210d, ev_fc5aa0550e273dfe | pseudo code 0x510010, 0x51a560, 0x5107e0, 0x549110, 0x549260, 0x554f60, 0x5551d0 | Downloads page, virus checker |
| ev_df1cb71da307d633, ev_e27f76c51d0313cf, ev_634abe6a9ee5ddd1, ev_875af18ae756383e, ev_9bc81894d06084c2 | pseudo code 0x4fdd80, 0x4fe3e0, 0x4fe720, 0x4fe9c0, 0x5055e0 | Connection page |
| ev_83252d57aaa19c45, ev_7ae83d37ccef7e1a, ev_3711c102c19016cc, ev_dff12cf1bf9f4db1, ev_18280598d235623f, ev_763c1bee9ef123d6, ev_8966f143da5425b9, ev_32fd97aede2fb022, ev_471259410e551258, ev_e8476b5d1fbe5b35 | pseudo code 0x50bac0, 0x50ce20, 0x549c20, 0x54ad20, 0x54b010, 0x54a050, 0x54a890, 0x54aef0, 0x50acf0, 0x50add0 | Proxy page |
| ev_770349efcc5225d9, ev_2e7c1f19c3bd2425, ev_94ae954f052bcfa7, ev_54c44be6f85cd43b, ev_12abe850eb4e23e1 | pseudo code 0x515b00, 0x515d70, 0x439800, 0x4399c0, 0x536110 | Sites Logins, Dial Up, Sounds pages |
| ev_598d4e5a5844737a, ev_8101564c7764ca7f, ev_90f2264b8c11ca67, ev_ab76b4d70ebc71a5, ev_195d2080e394d2a8 | pseudo code 0x536510, 0x536670, 0x537210, 0x435b60, 0x435e40 | keys dialog, speed limiter, progress dialog settings |
| ev_dba2dc9a86fb572f, ev_cdcf55282891224d | pseudo code 0x465df0, 0x4a8350 | duplicate-link decision |
| ev_516eab6c65911dd0, ev_a81528f9f91d5288, ev_ba1b461bfa16c3bd, ev_fd27a442c7e6a593, ev_7bcfb620ea575413, ev_6897241046168bfa, ev_2a81a6081f15cef0 | pseudo code 0x4c7c00, 0x4c8cf0, 0x4c7650, 0x4c7750, 0x4c7850, 0x4c8b10, 0x4ce990 | category tree storage |
| ev_7afc17e8b933b514, ev_9962b6f7fb8bb9d4 | pseudo code 0x4caa60, 0x4cb5f0 | list column settings |
| ev_f9f1b1b20a5771a2, ev_cd574b1e0b51c5d4, ev_3eb4beb8331ff0ff, ev_e0a94152e537b2b3, ev_245d81b1315598c0, ev_d7dd210e1fc832bd, ev_7d3f7b37b199681b, ev_12cfd118694612c5, ev_e4d2da465f61718d | pseudo code 0x5d6a80, 0x5baff0, 0x5b8370, 0x5b84c0, 0x5d4f80, 0x5b9510, 0x5624ce, 0x561020, 0x5bb440 | per-download registry values |
| ev_2527df917e522d63, ev_407b8177e881a5a7, ev_9755376c226df56a, ev_037313950e912db8, ev_f7f21e1193948cf9, ev_4b344c1208a4b649, ev_8758e7165cf47b90, ev_0b165051e857768b, ev_8ce0e5f7cbe6a1b9, ev_613a557551ce0a6c, ev_29cef4f177b4551b, ev_7555f04d34ad31db, ev_50d021f46f21bdde | pseudo code 0x53b900, 0x53b620, 0x4c5760, 0x53b2c0, 0x4d7120, 0x4db620, 0x51f420, 0x51f560, 0x5be650, 0x5ca6f0, 0x5d8320, 0x5bf420, 0x4d83e0 | grabber settings and projects |
| ev_8fe2d82b9db70106, ev_5eb3d29525204f09, ev_05949778fc94c590, ev_6b95cdc1703ededb | pseudo code 0x4d6850, 0x4d84e0, 0x469610, search_strings | grabber helper launch |
| ev_dddae09db55dc752, ev_b471ff999314fb62, ev_c99219286f1b8cdc, ev_6a7f7004a6519091 | pseudo code 0x478b90, 0x54f450, search_strings | import and export |
| ev_4a9a339803a868a1, ev_660d7ae62f91e503, ev_afe7b620921ed517, ev_db85db68a91b3b0c | read_bytes 0x486ec0, pseudo code 0x483f60, 0x488ca0, search_strings | clipboard monitor, batch |
| ev_2bc95214618455e8, ev_032642c43739f698, ev_4551add12f74fe96, ev_9f527e1827c327a9, ev_85a5018dea36c3fe, ev_75a6a1aca8dc7e6d, ev_835c21d1b8659981, ev_5948ada7169b9bb9, ev_8ee60e56c05fd2c6 | pseudo code 0x437750, 0x437b60, 0x45d8e0, 0x4a7b80, 0x45b2b0, 0x436c10, search_strings | toolbar skins, dark mode, font, drop target, tray |
| ev_20bb56330554c846, ev_0a6546cbe4cc5f00, ev_d5cbfb9db43ba0e2, ev_3ee2c2be3dc7eae0 | pseudo code 0x4f6220, 0x4f6470, 0x4ea910, 0x4e9d30 | language selection and loading |
| ev_c18adea506e1ce70, ev_95ec662cce33799b, ev_1a4e800c4ba24a90, ev_543426f94e2975e2, ev_be75a25696cdc488 | search_strings | protocol-handler, shell-verb, internal-scheme, CopyData and RTL-layout strings |
| ev_2a63a05f982cb5b0 | pseudo code 0x51a560 | option saver that also writes key `ConfigTime` |

## Observed

Main window and download list

1. The main window is dialog 102: a tree (control 1276) on the left and a report list (control 1002), with menu 129, a 12-button toolbar (resource 166, 56x42 images) and a search bar (dialog 505). — inspect_pe_resources, ev_0b37ba73395d6459, dialog 102, menu 129, toolbar 166, dialog 505.
2. The list has 12 named columns: queue marker (lng 20369), File Name, Status, Size, Time left, Transfer rate, Description, Date Added, Last Try Date, Save To, Referer, Parent Web Page; the column dialog (209) chooses and orders them. — lng 20369–20375, 20503–20506, 21216; ev_0b37ba73395d6459 dialog 209.
3. Column state is read and written as registry values FileName, DateAdded, Queue, Size, Status, Timeleft, TransferRate, LastTry, Description, SaveTo, Referer, Parent_wp and Order / Order639 in key `ListSettings` (names; meaning of Order639 not determined). — 0x4caa60 ev_7afc17e8b933b514, 0x4cb5f0 ev_9962b6f7fb8bb9d4.
4. The tree's top-level nodes are All Downloads, Unfinished, Finished, Grabber projects and Queues; category nodes hang below them. — lng 20258–20260, 20591, 20783; ev_0b37ba73395d6459 dialog 102.
5. Main-window commands (menu or message map) and handlers: add URL 32771 (0x4803a0), batch 34024 (0x488ca0), clipboard batch 34036 (0x483f60), grabber 33010 (0x47a4b0), drop target 32809 (0x4583b0), export ef2 32821 (0x483280), export text 32823 (0x483270), import ef2 32816 (0x483290), import text 32818 (0x4832a0), pause all 32778 (0x477bb0), stop all 32779 (0x486b60), delete completed 32794 (0x477ee0), redownload 33009 (0x460010), resume 32776/32790 (0x464350), stop 0x4774e0, remove 0x471940, find 34040 (0x489a30), find next 34041 (0x47ce80), options 32781/32795 (0x45e630), scheduler 32798/32801 (0x472280), start/stop main queue 34030/34031 (0x472380/0x488be0), columns 33002 (0x45ff50), toolbar customise 33001 (0x4597b0), large/small toolbar 34011/34010, hide categories 1278 (0x461c20), speed limiter on/off/settings 34033/34034/34035, tray 34037–34039, dark mode 34042, choose/reset font 34045/34046. — read_bytes message map, ev_94fa260d5e37d75b.
6. Menu 129 groups: Tasks (add, batch, clipboard batch, grabber, drop target, export, import, exit), File (stop, remove, download now, redownload), Downloads (pause all, stop all, delete completed, find, scheduler, start/stop queue submenus, speed limiter, options), View (hide categories, arrange by, toolbar customise/large/small/look for new toolbars, tray icon style, customise URL list, dark mode, font choose/reset, language submenu), Help. — inspect_pe_resources menu 129, ev_0b37ba73395d6459.
7. Arrange-by entries: Order Of Addition, File Name, Size, Status, Time Left, Transfer Rate, Last Try Date, Description, Save Path, Referer, Parent Web Page (handlers 0x45ee40–0x45ef80). — ev_94fa260d5e37d75b; menu 129.
8. Dynamic command ranges: language 0x8049 + index (up to 150, restart prompt), add to queue 0x2735–0x27fb, new queue 0x27ff, start queue 0x2807 + index, stop queue 0x28d2 + index (up to 200 queues), toolbar skin 0x82e6 + index (up to 250). — procedure_assembly 0x48fe30, ev_f46f42a20f296a55; jump tables ev_72a5058fa9cace67 and others.
9. Other list dialogs: download properties (135), delete confirmations (338, 339), duplicate links (298), export selection (191), find (506), waiting for refreshed address (344), add URL (148), download info (130), progress (103 with tabs 363/364/365), complete (286), all links (228), batch (280), drop target (187), shutdown countdown (150), reboot prompt (292). — ev_0b37ba73395d6459.
10. The find box state (`szSearchString`, `dwSearchFlags`) and window placement and sort order (`windowPlacementV6`, `sortOrder`) are stored as values. — 0x455aa0 ev_c0b97e563550391a; 0x456d90, 0x459930 (xref map).
11. Each download has its own numeric subkey. Values written when a download is created or changed include Host, Path, FileName, User, WDescription, Description, LastModified, UA, mdtm, Referer, Cookie, PD, PDCType, TPswitch, Port, categoryID, CISBU, bPHSBU, bFLSBU, bRPCHK, bMUIMPV, bUNRA, cFlags, FileSize, cFromDll, cFPBrExe, nAggrV, bstrInfo, nAggr2, bPFAV, nAATDID, bChCnt. — 0x5d6a80, ev_f9f1b1b20a5771a2.
12. Other per-download values seen: Status (0x5baff0 ev_cd574b1e0b51c5d4), Downloaded (0x5bb440 ev_e4d2da465f61718d), Duration and nAggrV (0x5b8370 ev_3eb4beb8331ff0ff), nExpectedSize (0x5b84c0 ev_e0a94152e537b2b3), FileSize (0x561020 ev_12cfd118694612c5), LocalFileName, LocalPath, LogFileName (0x5bb440), queueID (0x49ecb0 ev_94b63caa6c85e757); each download's part list is the subkey `ChList`. — as cited; `ChList` in 0x4a1be0 (map) and 0x5be650 ev_8ce0e5f7cbe6a1b9.
13. A global counter value maxID allocates download ids. — key `maxID`, 0x4c8cf0 ev_a81528f9f91d5288 and 0x5bb440 ev_e4d2da465f61718d.

Categories and save folders

14. Category storage: each category is a subkey of `FoldersTree` with values ID, mask, pathW, rememberLastPath, forSiteOnly and sites; the tree stores Visiblity; the delete path writes AFD, and a QAUWA flag is kept on the tree. — 0x4c7c00 ev_516eab6c65911dd0, 0x4c8cf0 ev_a81528f9f91d5288, 0x4c7650 ev_ba1b461bfa16c3bd, 0x4c7750 ev_fd27a442c7e6a593, 0x4c7850 ev_7bcfb620ea575413, 0x4c8b10 ev_6897241046168bfa.
15. Built-in categories and extension masks: Compressed "zip rar r0* r1* arj gz sit sitx sea ace bz2 7z"; Documents "doc pdf ppt pps docx pptx"; Music "mp3 wav wma mpa ram ra aac aif m4a tsa"; Programs "exe msi"; Video "avi mpg mpe mpeg asf wmv mov qt rm mp4 flv m4v webm ogv ogg mkv ts tsv"; General has no mask. — 0x4c8cf0 ev_a81528f9f91d5288.
16. Category save-folder values: `pathW` (folder), `rememberLastPath` (remember the last folder), `forSiteOnly` with `sites` (a category restricted to a site list). — 0x4c7c00 ev_516eab6c65911dd0.
17. Options page Save to: category combo [1282] with New [1344] and Edit [1346], read-only type list [1038], default directory [1032] + Browse [1049], change folder to last selected [1190], set file creation date as provided by server [1795], temporary directory [1217] + Browse [1054]; category edit dialog 204. — dialogs 143, 204, ev_0b37ba73395d6459.
18. Save-to page values: `LocalPathW` and `LocalPath` (default directory), `RememberLastSave` (DWORD, the "last selected" checkbox), `TempPath` (REG_SZ wide, temp directory), `bSetServerTimeToFile` (DWORD, server date on file). — 0x50e260 ev_fc99c66ce6b416f2, 0x50eb20 ev_96ce04267edf4d95, 0x50e550 ev_c6e66ae2f49fd92e, 0x50f350 ev_96701653fbba9531.
19. Default auto-start extension list (File types page): 3GP 7Z AAC ACE AIF APK ARJ ASF AVI BIN BZ2 EXE GZ GZIP IMG ISO LZH M4A M4V MKV MOV MP3 MP4 MPA MPE MPEG MPG MSI MSU OGG OGV PDF PLJ PPS PPT QT R0* R1* RA RAR RM RMVB SEA SIT SITX TAR TIF TIFF WAV WMA WMV Z ZIP. — 0x507830 ev_306c75b9f490f422.

Queues

20. Classes: CQueuesArray, CDownloadQueue, CSchedulerInfo, CNewSchedulerDlg, CQueueTab, CScheduleTab, CChooseQueueDlg, plus CDownloadLimits/CLimitMonitor and CGrabbersSchedulers/CSchedulerOfGrabberProject. — search_strings, ev_841c3c9fa81f5cb4.
21. A queue has an ordered item list (download id, failed-try count, done flag), a running flag, a resume flag, one schedule record and a numeric id. — 0x49ea50 ev_682784d8789dac1b, 0x472290 ev_76da3fffe83f07ba, 0x467550 ev_956cebe9d6ebb28b.
22. Two queues always exist: id 1 (main download queue) and id 2 (synchronization queue); user queues get larger ids. Load creates ids 1 and 2, then loads each `q_*.dt` with a larger id, sorted. — 0x51c240 ev_123a4ae010e5692b, 0x51bc30 ev_21fc25a72ff04753; lng 20768, 20769.
23. A queue's items are stored in `<data>\Scheduler\q_<id>.dt` (text, decimal download ids, space separated). — 0x49ea50, ev_682784d8789dac1b.
24. A queue's schedule is stored in `<data>\Scheduler\s_<id>.dt`: a 0x30-byte header of interval minutes, files at the same time, retries, two string offsets, start time, start day, stop time, days mask, then flag bytes (one-time, start-again enabled, open-file enabled, hang up, exit, turn off, force, once, start enabled, stop enabled), then string 1 (file to open when done) and string 2 (queue name; optional `utf8''` prefix), then two bytes: start on IDM startup and power mode (0, 0x10, 0x20). Files under 0x38 bytes are rejected. — 0x529140 ev_e158da9a80a13111, 0x529ee0 ev_59f6f48eff7fda28.
25. Schedule defaults: interval 120 minutes, one-time, 1 file at a time, all seven days, start 23:00, stop 07:30, all enable flags off, power mode 0; the two built-in queues default to 4 files. — 0x528f70 ev_8943f78a6a44f3bd, 0x49f500 ev_403e59d229e23d57.
26. The main queue is also kept in registry key `Scheduler` (isStartEnabled, isStopEnabled, isStartDilay, startDaysOfWeek, isForceTurnOff, isHangUpModem, isTurnOffComputer, isExitIDMWhenDone, startTime, startDay, stopTime) and key `Queue` (value Queue, REG_SZ of ids; FilesAtTheSameTime, default 4). — 0x528a60 ev_e4422dff0e7223e7, 0x528c70 ev_a4ab1c3742853843, 0x49df40 ev_a86006f460680441, 0x49f040 ev_64c125caee13e9a8.
27. Adding an item writes queueID into that download's subkey; deleting a queue sets its items' queueID to 0 and deletes both files. — 0x49ecb0 ev_94b63caa6c85e757, 0x49e6a0 ev_43698694f434ce89.
28. The pump starts items in list order up to files-at-the-same-time (value FilesAtTheSameTime); a failed item moves to the tail; the failed-try count is only used when a retry limit is set. — 0x467550 ev_956cebe9d6ebb28b, 0x49dfc0 ev_0fb5e3c7cd39eb91, 0x49f330 ev_7b69ac255e678c5a.
29. A one-time queue removes an item when complete; the synchronization queue marks it done and re-requests completed files on later passes. — 0x49efd0 ev_920a2f7f43dd55c3, 0x467550 ev_956cebe9d6ebb28b.
30. Reordering is move up, move down and drag-to-position. — 0x49f470 ev_957692fcccc4e5fa, 0x49f2a0 ev_b70d46ac6bdd2413, 0x49f3a0 ev_b15260638d0b92e1.
31. Starting a queue clears try counters and done flags unless it is a resume. — 0x472290 ev_76da3fffe83f07ba.
32. Schedule rules: the main queue loads forced to one-time and the synchronization queue forced to periodic; the Schedule tab disables the one-time radio for queue 2 and the periodic radio for queue 1. — 0x528c70 ev_a4ab1c3742853843, 0x52c4f0 ev_cd967600c325f1bc, 0x52bf00 ev_a4afa6b30389f65d.
33. Queue panel: the download-later and batch dialogs can ask for a queue using values bQueueSelPnlOnDlLt, bQueueSelPnlOnGAL and, for each, a state (…St) and queue id (…QID); the add-to-queue panel dialog is 345 (queue combo, "start queue processing", "don't ask again", a "+" button). — 0x426040 ev_06215b7180d6b1f2, 0x426610 ev_64fd889c9cc5735d; dialog 345 ev_0b37ba73395d6459.

Scheduler

34. Scheduler dialog (308): a tree of queues with New queue, Delete, Start now, Stop, Apply, Close, Help; tabs "Schedule" (306) and "Files in the queue" (307); queue name dialog (310). — inspect_pe_resources, ev_0b37ba73395d6459.
35. Schedule tab (306): One-time downloading / Periodic synchronization; Start download at (time); Start again every (hours, minutes); Once at (date) / Daily; weekday checks Sunday to Saturday; Stop download at (time); Number of retries for each file; Open a file when done; Hang up modem, Exit IDM, Turn off computer, Force processes to terminate (with a power combo [1443]); Start download on IDM startup [1729]. — dialog 306 ev_0b37ba73395d6459.
36. Files-in-queue tab (307): files at the same time (number + spin), the list, and three buttons. — dialog 307 ev_0b37ba73395d6459.
37. Download-limits group (dialog 309): Download no more than [1046] MBytes every [1074] hours, show warning before stopping. — dialog 309 ev_0b37ba73395d6459.
38. Limits values: isLimitEnabled, m_MBytes, m_hours (1–23), showLimitExceededWarning; the limit triggers at 98 % of the MB value. — 0x49d180 ev_5611eea105d0999b; lng 20232.
39. Days mask: Monday 1, Tuesday 2, Wednesday 4, Thursday 8, Friday 0x10, Saturday 0x20, Sunday 0x40. — 0x52c4f0 ev_cd967600c325f1bc; 0x529410 ev_ec7e8d52c2dedc53.
40. Power choices when done: Shut down (0), Sleep (0x10), Hibernate (0x20). — 0x52c4f0 ev_cd967600c325f1bc; lng 21153–21155.
41. Start evaluation: for each queue with start enabled, it does nothing within 59 seconds of the last start (stored at schedule offset 0x5c); otherwise the day must match (once-date flag set: exact year, month and day; else weekday mask); it starts when the current hour and minute equal the start time. — 0x529410 ev_ec7e8d52c2dedc53.
42. Repeat rule: for a periodic schedule with the start-again flag, it also starts when the minutes elapsed since start are a positive multiple of the interval, unless a stop time is set and has passed. — 0x529410 ev_ec7e8d52c2dedc53.
43. Stop evaluation: with stop enabled, it stops when the current hour and minute equal the stop time exactly. — 0x529db0 ev_48e44526ede2694d.
44. The check runs from timer 4: the timer is re-armed at 30 000 ms after each pass (10 000 ms after a stop); each pass checks every queue (0x51bf30) and posts WM_COMMAND 0x1452 (start, with the queue id) or 0x1453 (stop); the same pass checks grabber projects (0x4c6170) and posts 0x1444/0x1445 with the project id. — 0x51bf30 ev_95b58dd50e83251e, 0x4c6170 ev_5fb9ea80316d6453, ev_c786512b0bd2d555, 0x4806e0 ev_66331d7b5737e663.
45. Grabber projects carry the same schedule rules (weekday mask, once-date, 59-second guard). — 0x52a5a0 ev_807efb60769e2ac5, 0x52a7f0 ev_d1857def11ecfccc; CSchedulerOfGrabberProject class ev_841c3c9fa81f5cb4.
46. A finished queue is detected by the check (0x480ad0) and handled by the stop/finish routine, which: opens the chosen file through ShellExecuteEx if it exists; hangs up with confirmation; turns the computer off (200 ms timer 0x19, honouring the force flag and power mode); then exits IDM with confirmation when other downloads are running. — 0x480ad0 ev_2fba62cd607211d6, 0x4806e0 ev_66331d7b5737e663.
47. Start on wake: on suspend, a thread sets a waitable timer with a relative due time and the resume flag, after checking the power scheme's "allow wake timers" settings through PowrProf; when it fires, the main window receives WM_COMMAND 0x1454 with the queue id, which starts that queue. — 0x478470 ev_c73dca3326686406, read_bytes 0x458580 ev_006714ce734778cc, ev_98554c92d8d89704, read_bytes 0x496a31 ev_33836f5914c62fb6.
48. If wake timers are disabled the program shows a warning dialog (332) that a scheduled start needs them. — 0x478100 ev_05cbc9f2babb3d95; dialog 332 ev_0b37ba73395d6459.
49. The binary contains no Task Scheduler names. — search_strings ev_45d385fb8ea66b52.
50. Next start and the nearest queue are calculated from start-enabled, non-empty queues. — 0x529660 ev_20862ee004656dd3, 0x51bfc0 ev_b626270535894a50.

Command line and single instance

51. Switches are introduced by `-` or `/`: d <url> (http, https, ftp, mms, rtmp, rtmpt only), p <path>, f <name>, s (start main queue), q (exit after that download), n (silent), h (hang up after), a (add to list only). — 0x454e40 ev_eb525fd37881bcbe, 0x4556c0 ev_d26161aeb1299ac5.
52. Internal switches: setlngid, fulllngfile, onsilentsetup, onboot, download, rtr, forcerbt, rbmsg, isupdt, Embedding; plus the standard COM switches Regserver, Unregserver and Automation. — 0x455210 ev_f0e63f3e526ac84c; ev_d26161aeb1299ac5.
53. Single instance: mutex `Tonec_Internet_Download_Manager_MTX`; a second start finds the window titled "Internet Download Manager 6.42" (else by enumeration), stores arguments in LastUrlCmdLine, LastDirCmdLineW and LastFileCmdLineW, and sends WM_COMMAND 0x13be with bits (n = 1, h = 2, a = 4); `/s` sends 0x1398; no arguments sends 0x2714. `/q` is not forwarded. — 0x44dbd0 ev_0b9c38895c174828.
54. The receiver reads those values and calls the add-URL routine; `/q` and `/h` are bound to one download id and act when that download completes. — read_bytes 0x4900c7 ev_01d5e90125bddf8b, 0x48aef0 ev_371f0114bab13af3, 0x481a40 ev_acd59aa687c2767d, 0x4923d5 ev_f0a7a74c72d725e8.
55. The "start on boot" option writes a Run-key value named IDMan holding `<program path> /onboot`, and deletes both the IDMan and IDM values when off. — 0x509ff0 ev_3b19f3c0055d02bd.

COM automation

56. ProgID `IDMan.CIDMLinkTransmitter`, class {ac746233-e9d3-49cd-862f-068f7b7ccca4}, registered as LocalServer32 with an AppID that uses RunAs "Interactive User" and ROTFlags. — 0x44cb30 ev_7c52566b0857f430, ev_3390b657d0b9823f.
57. GUID table in the binary: ICIDMLinkTransmitter {4bd46aae-c51f-4bf7-8bc0-2e86e33d1873} at 0x682730, ICIDMLinkTransmitter2 {94d09862-1875-4fc9-b434-91cf25c840a1} at 0x682740, type library {ecf21eab-3aa8-4355-82be-f777990001dd} at 0x682750, class {ac746233-e9d3-49cd-862f-068f7b7ccca4} at 0x682760 and 0x686838. — read_bytes ev_84ef807bb20d8cc1, ev_db6a9111470cdb2b, ev_0f9eccf04ee6b0db, ev_201d25a65fb1952a.
58. Interface methods (type library file `idmantypeinfo.tlb`, read with OLE LoadTypeLibEx without registration; library IDManLib 1.0): ICIDMLinkTransmitter.SendLinkToIDM(bstrUrl, bstrReferer, bstrCookies, bstrData, bstrUser, bstrPassword, bstrLocalPath, bstrLocalFileName, lFlags); ICIDMLinkTransmitter2 adds SendLinkToIDM2 (same nine arguments plus two VARIANT reserved arguments) and SendLinksArray(location, array VARIANT). All [in], HRESULT, oleautomation, IUnknown-derived, no IDispatch. — tlb as read; ids match Observed 57.
59. At start the process registers the type library and a multi-use class object, runs regsvr32 for shell-extension, get-all-links and IE integration DLLs, and uses the event `Local\IDMEventMonitor`. — 0x4534c0 ev_d6c2f7c58ba53dfb.

Options dialog, every tab (dialogs: ev_0b37ba73395d6459; values: cited per item)

60. The options sheet class is CAllControlsSheet; page classes: COptGeneral and COptGeneralOld, COptFileTypes, COptSave, COptSave2, COptConn, COptProxy, COptSitesPasswords, COptDialUp, COptSounds. — search_strings ev_841c3c9fa81f5cb4 (type names); sheet launched from 0x45e630 ev_14dcb45a781b1bda.
61. General (dialog 231, older variant 139): Launch on startup [1056]; IE-based browser monitoring module [1650]; auto-start URLs copied to the clipboard [1061]; use advanced browser integration [1381]; browser list with Reintegrate All [1634], Add browser [1633], Details [1632]; Keys dialog [1367]; context-menu items [1688]; download panels [1721]; a message when the browser integration is missing. — dialog 231.
62. General values: LaunchOnStart (DWORD; also a Run-key entry, Observed 55), MonitorUrlClipboard (DWORD, controls the clipboard viewer), RunIEMonitor2 (DWORD, IE monitoring). Each is read through the settings loader as well. — 0x508160 ev_fdfd78518f6cb7e8, 0x509510 ev_b5086adc6b9bf209, 0x508230 ev_13ff4c3bed6cbe9a, 0x5091d0 ev_aeb1dbd4b3e4aac1.
63. Keys dialog (229): prevent capture while held [1361] (Alt, Shift, Ctrl, Del), force capture while held [1067] (Alt, Shift, Ctrl, Ins), left mouse button check [1366], "don't take web pages, pictures and scripts" while held [1753]. Stored in subkey `SpecialKeys` as UseKeyToPrevent, UseKeyToForce, AltP, ShiftP, CtrlP, DelP, AltF, CtrlF, ShiftF, InsF, CheckMouse, SkipHtml. — dialog 229; 0x536510 ev_598d4e5a5844737a.
64. Keys defaults in code: prevent on, force off, Del the prevent key, Ins the force key, mouse check off, skip-html on (older values bUseAltKey and bUseControlKey read as a fallback). — 0x536670 ev_8101564c7764ca7f.
65. Download panels: web-player panel (dialog 340): full or mini, file-type list with Add, minimum size (dialog 488), Check all / Clear all, exceptions (370), "don't capture from web players" [1720], show for protected content [1762]; selected-links panel (348): full or mini and any / none / only listed sites, per-site rows (values PanelView, SitesEdited, PanelMode and key `DwnlSelPanel\<site>` value m). — dialogs 340, 348, 488; 0x54b6e0 ev_689a23842b3bdb99.
66. File types (dialog 294): auto-start types [1071] with Default [1077]; sites not to start from [1031] (space separated) with Default [1629]; address exceptions [1656] (dialogs 303, 304); the "cancelled twice" prompt is dialog 302. Value: Extensions (REG_SZ; default list in Observed 19). — dialogs 294, 303, 304, 302; 0x507430 ev_fc6fd9cc70374529, 0x507630 ev_8f546148976c1367, 0x507830 ev_306c75b9f490f422.
67. Save to (dialog 143): see Observed 17 and 18. — dialog 143; ev_96701653fbba9531.
68. Downloads (dialog 291): Show start-download dialog [1059]; do not start, only add to queue [1862]; Show complete dialog [1236] (note that it does not apply to queue processing); start downloading immediately while showing the file-info dialog [1623]; queue panel on Download Later [1739] and on closing batch dialogs [1738]; ignore file modification time on resume [1615]; duplicate link choice [1443]; user agent for manually added downloads [1840]; virus checking [1841] (dialog 494: program [1044], parameters [1073]); progress-dialog customise [1688] (dialog 367). — dialogs 291, 367, 494.
69. Downloads values: StartDlgShowing, ComplDlgShowing, bQueueSelPnlOnDlLt, bQueueSelPnlOnGAL, bIgnMTCh, RememberDuplLinksA and DuplLinksA (DWORDs), szCustomUserAgent (REG_SZ), VScannerProgram and VScannerParameters (REG_SZ); startImmediately, StImmMsg and StImmOATQ are read as DWORDs by the same dialogs. — 0x510010 ev_ee6808baacde6685, 0x51a560 ev_2a63a05f982cb5b0, 0x5107e0 ev_8235294be207e1dd, 0x554f60 ev_adcfc88ba3ab210d, 0x549110 ev_bf2180d6f4652f05.
70. Duplicate handling: value DuplLinksA = 1 numbered name, 2 overwrite, 3 (default, also used when the value is 0) show the complete dialog or resume; RememberDuplLinksA = 1 applies the stored choice without asking, otherwise a dialog (298) asks and returns the choice. — 0x465df0 ev_dba2dc9a86fb572f, 0x4a8350 ev_cdcf55282891224d; lng 20742–20745.
71. Connection (dialog 141): default maximum connections [1206] (1, 2, 4, 8, 16, 24, 32); per-server exceptions list [1023] with New/Edit/Delete (dialog 226: http, https, ftp, rtmp, mms, server wildcard and maximum); download limits group [1254] (MBytes [1046], hours [1074], warning [1268]); "use TLS 1.3 from Microsoft (Experimental)" [1842]. Values: MaxConnectionsNumber (DWORD), and one subkey per server in key `MCN` with value number; the page also reads the system SCHANNEL TLS 1.3 `Enabled` value. — dialogs 141, 226; 0x4fdd80 ev_df1cb71da307d633, 0x4fe720 ev_634abe6a9ee5ddd1, 0x4fe9c0 ev_875af18ae756383e, 0x5055e0 ev_9bc81894d06084c2.
72. Proxy / Socks (dialog 140): radios No proxy [1826], system [1825], automatic script [1796] with address [1660], manual [1823] (host 1103, port 1104, user 1105, password 1106); http/https/ftp checks [1782/1783/1784]; use browser's proxy on errors [1844]; Get System [1863]; bypass list [1376]; FTP PASV [1116]; Advanced [1777] (dialog 369: separate HTTP/HTTPS/FTP proxies, SOCKS5/SOCKS4 with port, user, password, proxy DNS [1833]). — dialogs 140, 369.
73. Proxy values: nProxyMode (DWORD, read at 0x54ad20 and written at 0x549c20), kbUPFBoErfCD (DWORD, browser-proxy-on-errors), UseHttpProxy, UseHttpsProxy, UseFtpProxy, HttpProxy, HttpPort, HttpUserName, HttpPasword, HttpsProxy, HttpsPort, HttpsUserName, HttpsPasword, FtpProxy, FtpPort, FtpUserName, FtpPasword, FtpPasive, SocksHost, SocksPort, SocksUser, SocksPass, bUseSocks, SocksType, Socks5ProxyDNS, per-server proxy subkeys `ProxyServers\<host>` (User, EncPassword, HttpProxy, HttpPort, HttpUserName, HttpPasword, HttpEncPassword), and lAutoConfAddr under `ProxyServers` for the script address. — 0x50bac0 ev_83252d57aaa19c45, 0x50ce20 ev_7ae83d37ccef7e1a, 0x549c20 ev_3711c102c19016cc, 0x54ad20 ev_dff12cf1bf9f4db1, 0x54a050 ev_763c1bee9ef123d6, 0x54aef0 ev_32fd97aede2fb022.
74. Sites Logins (dialog 145, editor 146: scheme https/http/ftp/mms, server/path, user, password): subkeys of key `Passwords` with values User, Password, EncPassword. — dialogs 145, 146; 0x515b00 ev_770349efcc5225d9, 0x515d70 ev_2e7c1f19c3bd2425.
75. Dial Up / VPN (dialog 185): use RAS [1058], connection [1208], user, password, save password [1037/1045/1237], Apply, redial attempts (0 = endless) [1212], interval seconds [1249]; values isUseWinDialUp, mAttempts, mRedialTime, DialUpEntry. — dialog 185; 0x439800 ev_94ae954f052bcfa7, 0x4399c0 ev_54c44be6f85cd43b.
76. Sounds (dialog 195): event list [1028], Browse, Play; events Download complete, Download failed, Queue stopped/finished, Queue started; values evDownloadComplete, evDownloadFailed, evQueueFinished, evQueueStarted. — dialog 195; lng 20246–20249; 0x536110 ev_12abe850eb4e23e1.
77. Progress dialog customise (367): show Speed Limiter tab [1768], show On completion tab [1769], Hide-tab buttons [1773], start view [1207] (normal, minimized, do not show); values bHideTabsBtn, bHideSLTabOnDwnlDlg, bHideCTabOnDwnlDlg, PrgrDlgVisiblity. — dialog 367; 0x435b60 ev_ab76b4d70ebc71a5, 0x435e40 ev_195d2080e394d2a8; lng 20447–20449.
78. Speed limiter (dialog 337): KB/s per file [1660], always on at startup [1704]; values sls_maxSpeed, sls_bTOOst, sls_bShChb, sls_bRemIndEx. — dialog 337; 0x537210 ev_90f2264b8c11ca67.
79. Options saver also stamps key `ConfigTime` (default value) when the sheet is applied. — 0x51a560 ev_2a63a05f982cb5b0.
80. Other options on the same menu: tray icon style and visibility (`TrayIcon`, menu items 3D style, Classic style, Don't show), dark mode (`bDkMdAllowed`, `bTbChOnDkMd`), UI font (`selectedFont`, default fonts Segoe UI and Tahoma), toolbar style and large buttons (`ToolbarStyle`, `LargeButtons`), drop target (`ShowDropTarget`). — 0x45b2b0 ev_85a5018dea36c3fe, 0x437b60 ev_032642c43739f698, 0x45d8e0 ev_4551add12f74fe96, 0x437750 ev_2bc95214618455e8, 0x4a7b80 ev_9f527e1827c327a9; menu 129.

Bulk input, import and export

81. Batch dialog (280): address with a combo; replace asterisk with numbers or letters; from, to, wildcard size; authorization user and password; previews of first, second and last file. — dialog 280 ev_0b37ba73395d6459; zero-padded number formatting at 0x488ca0 ev_afe7b620921ed517.
82. A batch is limited to 1000 files. — lng 20647.
83. Clipboard monitoring: the clipboard viewer handler uses MonitorUrlClipboard, guards repeated events with a 700 ms timer, and asks to download one link ("Download link was found in clipboard. Do you want to download it?") or many ("Several URLs found in clipboard. Do you want to download them?"). — read_bytes 0x486ec0 ev_4a9a339803a868a1; strings ev_db85db68a91b3b0c (0x6a05b8, 0x698d3c).
84. Export and import dialogs filter `*.ef2; *.ief` and `*.txt`; the last folder is kept in ExpImpIniPath. The import record parser expects an opening `<`, a closing `\r\n>\r\n`, and the optional lines "referer: ", "cookie: " and "User-Agent: ". — 0x478b90 ev_dddae09db55dc752, 0x54f450 ev_b471ff999314fb62; search ev_c99219286f1b8cdc.
85. Error strings name the routines ExportListToFile and ImportListFromFile. — search_strings ev_05b6c8160bb914f0 (0x689478, 0x689530).
86. Internal link schemes exist for media hand-over: yta2toidm, yta3toidm, yta5toidm, ytatoidm, mpdtoidm, mpdatoidm, hlstoidm, hls2toidm, dhstoidm, dhs2toidm, ssidm (all `<name>://` or `:///`). — search_strings ev_1a4e800c4ba24a90 (used at 0x427f10, 0x42b010).
87. No "URL Protocol" string and no "shell\open\command" string exist in IDMan.exe. — search_strings ev_c18adea506e1ce70, ev_95ec662cce33799b.

Site grabber

88. Wizard steps: 257 (project name, start page, template combo, authorization, manual-login and don't-open-logout page options), 259 (save to: by category / one category folder / fixed folder, use original subfolders; convert links for offline browsing; overwrite existing; add checked files to the main list and queue on closing), 264 (explore whole site, number of levels on the base site and on other sites, ignore popups, do not explore parents, whole domain, process JavaScript, include/exclude path filters), 240 (include and exclude file-type filters, search this site only, hide duplicates, start downloading all matched, minimum and maximum size, include/exclude paths); frame 239, main window 241, project settings 262. — dialogs, ev_0b37ba73395d6459.
89. Grabber settings (262 and `GrabberSts`): files to explore at once and to download at once (1–10 in the dialog), bUseIEC (look in IE cache), bUseTL (link texts as descriptions), bUseAdvWPP (advanced page processing), bAutoAddFOnCl (add checked files on closing), bDontShowCnfNameDlg, nLevels, nATSTFiles, nDwnlATSTFiles, includeFilter, excludeFilter. — dialog 262; 0x53b900 ev_2527df917e522d63.
90. Grabber filters are stored under `GrabberSts\IncludeFilters` and `ExcludeFilters` with numbered values ("%ld %s"); the next id is value nextFilterID. — 0x53b620 ev_407b8177e881a5a7, 0x4c5760 ev_9755376c226df56a.
91. Templates: custom, all pictures, audio from the start page and one level, all video, all files except web pages and images, the whole site, and further entries (lng 20589, 20659, 20660). — lng 20580–20585, 20589, 20659, 20660.
92. Projects are stored under `GrabberSts\Projects\<project id>\<download id>` with LocalFileName, LocalPath, LogFileName and a ChList subkey; project ids come from maxProjectID; recent projects have their own list. — 0x5ca6f0 ev_613a557551ce0a6c, 0x5be650 ev_8ce0e5f7cbe6a1b9, 0x4d7120 ev_f7f21e1193948cf9, 0x4db620 ev_4b344c1208a4b649, 0x51f420 ev_8758e7165cf47b90, 0x51f560 ev_0b165051e857768b.
93. Grabber status texts: Exploring site, Downloading, Complete, Stopped. — lng 20611–20614.
94. Helper process: IDMGrHlp.exe is started with CreateProcessW and command-line arguments: `/a 1 /w <window> /i 2000000000 /<switch> "<text>" /ct "<text>" /u "<text>"` (plus /cp, /lb, /ok, /cb captions) and `/a 2 /w <window> /fl <flags> /i <id> /<switch> "<text>" /ct "<text>" /u "<text>"`. — 0x4d6850 ev_8fe2d82b9db70106, 0x4d84e0 ev_5eb3d29525204f09; exe name 0x681738, ev_6b95cdc1703ededb.

Appearance and localisation

95. Toolbar skins are text files `Toolbar\<name>.tbi` (the shipped `3d_style_3.tbi` has keys v, name, large, largeHot, small, smallHot, hdpi, hdpiHot naming bitmaps, including 150 % bitmaps); the loader scans `Toolbar\*.tbi`. — 0x436c10 ev_75a6a1aca8dc7e6d; search ev_8ee60e56c05fd2c6; shipped file.
96. Toolbar names in code: ClassicOld, Neon, 3D Style; a toolbar change is flagged for dark mode (`bTbChOnDkMd`). — 0x437750 ev_2bc95214618455e8.
97. Dark mode is a setting (`bDkMdAllowed`) applied through DWM/uxtheme calls (`SetWindowCompositionAttribute`, `DarkMode_Explorer` theme, "UseImmersiveDarkModeColors", "ImmersiveColorSet"). — 0x437b60 ev_032642c43739f698, 0x437aa0, search ev_835c21d1b8659981.
98. Manifest: asInvoker, common controls v6, Windows Vista to 10 supported OS, `dpiAware=true` (system DPI awareness only). — ev_0b37ba73395d6459 manifest.
99. Language files: the program loads `Languages\idm_*.lng` (main) and `Languages\inst_*.lng` (installer strings); `LanguageID` (DWORD) selects the language and value `LIDwa` is also kept. — 0x4ea910 ev_d5cbfb9db43ba0e2, 0x4e9d30 ev_3ee2c2be3dc7eae0, 0x4f6470 ev_0a6546cbe4cc5f00, 0x4f6220 ev_20bb56330554c846.
100. `.lng` format: text `key=value` lines, no sections; first line `lang=0xNN Name`; numeric keys are dialog, control and string ids, prefix letters t (tooltip), m (menu popup), q (question); `//` comments; ANSI code page (UTF-8 allowed since 6.32 per the file's own comments); placeholders keep their order. 37 idm_*.lng, 43 inst_*.lng, 2 templates, 18 tips files. — `Languages\template.lng` header; `Languages\` directory listing.

## Inferred

1. Queue scheduling works only while IDM is running, because the checks run from the program's own timer (Observed 44), the wake path only resumes a sleeping machine through a waitable timer set by the running program (Observed 47), and there is no Task Scheduler use (Observed 49).
2. A scheduled start is missed if IDM is not running or is suspended during the exact start minute, because the test is an equality on hour and minute (Observed 41) with a 30-second polling timer (Observed 44) and no catch-up rule visible.
3. The registry copy of the main queue is a compatibility mirror of the `Scheduler` files, because both exist for queue 1 while other queues have only files (Observed 22, 24, 26).
4. The controls in the Downloads page are ordered in the dialog initialisation code (Observed 68, 69); from that order, [1738]/[1739] map to bQueueSelPnlOnGAL/bQueueSelPnlOnDlLt, [1623] to startImmediately-type values and [1615] to bIgnMTCh. The order evidence is in ev_ee6808baacde6685; the control-to-value pairing itself was not traced individually.
5. The `<…>` records parsed at 0x54f450 are the `.ef2` export format, because they have the referer/cookie/User-Agent lines of the export dialog's list (Observed 84), but the file header and other record types were not traced.
6. The category list "General" receives everything without a matching mask, because it is the only built-in category without an extension list (Observed 15).
7. The `nProxyMode` value holds the selected radio of the Proxy page, because it is written from a DWORD in the proxy object (Observed 73) and the page has exactly four modes; the numeric mapping is not confirmed.
8. The timer-4 pass also restarts queues whose resume flag is set, under a condition that compares stored and current time fields (ev_c786512b0bd2d555, 0x48878a–0x4888df); it looks like the resume after a limit window or connection change, not confirmed.

## Unknown

1. Where the "start download on IDM startup" byte is consumed — settle it by finding the reader of the s_ record's trailing byte in the start-up path.
2. The exact set of download status values and their column texts — settle it by the status formatting code and the lng status keys.
3. Category matching order (extension, forSiteOnly sites, General) and priority — settle it by the code that chooses a category for a new URL.
4. Which registry value stores the sites-exception list [1031], address exceptions [1656] and the browser check boxes — settle it by the File types and General page save code (values not seen in the option-page procedures read).
5. Whether [1842] TLS 1.3 stores anything and where — settle it by the Connection page save path.
6. Full `.ef2` file layout (header, version, other record kinds) and the text import rules — settle it by the writer and reader around 0x478b90 and 0x54ee60–0x54fd60.
7. What IDMGrHlp.exe does with its arguments (rendering engine, page access) — settle it by its imports, resources (ev_6892412d74d00ceb) and code.
8. Meaning of lFlags, the bstrData argument and the VARIANT array of the COM methods — settle it by the server-side method bodies (class at 0x682760).
9. Whether other programs can talk to IDM by window message (for example WM_COPYDATA); no name strings were found (ev_543426f94e2975e2), which does not exclude numeric messages — settle it by the message map of the hidden windows.
10. RTL layout handling and the fallback order when a language id is missing — settle it by 0x4f6220 and the loader at 0x4ea910 (only the registry values and file patterns were read).
11. Meaning of `Order639`, `AFD` and `QAUWA` — settle it by the list and tree code at 0x4caa60 and 0x4c8cf0.
12. What the 23-hour branch in the timer handler triggers (WM_COMMAND 0x14b0) — settle it by the 0x14b0 handler.
13. Exact default states of all check boxes when a value is missing (only the ones in Observed 63–70 were read from code).
14. Queue persistence of the "retries" counters across restarts — settle it by the load code of q_ files.
15. Dialog control bindings of options [1381] (advanced integration) and the browser list, which are browser-integration settings outside this area.

## Data the spec needs

Queue and schedule records

| Field | Values | Ref |
|---|---|---|
| Queue ids | 1 main download queue, 2 synchronization queue, others user-created | Observed 22 |
| Queue file | `<data>\Scheduler\q_<id>.dt`: space separated decimal download ids | Observed 23 |
| Schedule file | `<data>\Scheduler\s_<id>.dt`: header 0x30 bytes + strings + 2 bytes; minimum 0x38 bytes; interval (min), files at once, retries, start time, start day, stop time, days mask, flags (one-time, again, open file, hang up, exit, turn off, force, once, start, stop), file-to-open string, queue name, start-on-startup byte, power byte | Observed 24 |
| Power byte | 0 shut down, 0x10 sleep, 0x20 hibernate | Observed 24, 40 |
| Defaults | interval 120 min, one-time, 1 file (4 built-in queues), all days, 23:00–07:30, flags off | Observed 25 |
| Days mask | Mon 1, Tue 2, Wed 4, Thu 8, Fri 0x10, Sat 0x20, Sun 0x40 | Observed 39 |
| Guard | no restart within 59 s of the last start | Observed 41 |
| Poll | timer 4 every 30 s (10 s after a stop); commands 0x1452 start, 0x1453 stop, 0x1454 start after wake, 0x1444/0x1445 grabber start/stop | Observed 44, 47 |
| Limits | MB per hours (1–23), warn flag, trigger at 98 % | Observed 38 |
| Registry mirror (queue 1) | key Scheduler: isStartEnabled, isStopEnabled, isStartDilay, startDaysOfWeek, isForceTurnOff, isHangUpModem, isTurnOffComputer, isExitIDMWhenDone, startTime, startDay, stopTime; key Queue: Queue, FilesAtTheSameTime | Observed 26 |

Options (value names as stored; controls from the dialog resources)

| Page (dialog) | Control | Value(s) | Ref |
|---|---|---|---|
| General (231) | Launch on startup [1056] | LaunchOnStart, Run key entry "IDMan" = `path /onboot` | Observed 55, 62 |
| General | Clipboard monitoring [1061] | MonitorUrlClipboard | Observed 62 |
| General | IE monitoring [1650] | RunIEMonitor2 | Observed 62 |
| Keys (229) | prevent / force / mouse / skip html | key SpecialKeys: UseKeyToPrevent, UseKeyToForce, AltP, ShiftP, CtrlP, DelP, AltF, CtrlF, ShiftF, InsF, CheckMouse, SkipHtml (defaults: 1, 0, Del and Ins as keys, mouse 0, skip 1) | Observed 63, 64 |
| Panels (340, 348) | panel mode, sites, thresholds | PanelView, SitesEdited, PanelMode, DwnlSelPanel\<site> value m; DwnlPanel | Observed 65 |
| File types (294) | extension list [1071] | Extensions (default list in Observed 19) | Observed 66 |
| Save to (143) | default dir, remember last, temp dir, server date | LocalPathW / LocalPath, RememberLastSave, TempPath, bSetServerTimeToFile | Observed 18 |
| Categories (204) | name, mask, folder, sites | FoldersTree subkeys: ID, mask, pathW, rememberLastPath, forSiteOnly, sites; Visiblity | Observed 14–16 |
| Downloads (291) | start dialog [1059], complete dialog [1236], queue panels [1739]/[1738], mod-time [1615], duplicates [1443], user agent [1840], virus check [1841] | StartDlgShowing, ComplDlgShowing, bQueueSelPnlOnDlLt (+ …St, …QID), bQueueSelPnlOnGAL (+ …St, …QID), bIgnMTCh, RememberDuplLinksA, DuplLinksA (1 number, 2 overwrite, 3 complete/resume), szCustomUserAgent, VScannerProgram, VScannerParameters; plus startImmediately, StImmMsg, StImmOATQ | Observed 68–70 |
| Connection (141) | default connections [1206]: 1,2,4,8,16,24,32 | MaxConnectionsNumber; exceptions in `MCN\<server>` value number | Observed 71 |
| Connection | TLS 1.3 [1842] | not found | Unknown 5 |
| Download limits (309/141) | [1046], [1074], [1268] | isLimitEnabled, m_MBytes, m_hours, showLimitExceededWarning | Observed 38 |
| Proxy (140/369) | radios, addresses, ports, users, SOCKS | nProxyMode, kbUPFBoErfCD, Use{Http,Https,Ftp}Proxy, {Http,Https,Ftp}Proxy/Port/UserName/Pasword, FtpPasive, SocksHost/Port/User/Pass, bUseSocks, SocksType, Socks5ProxyDNS, ProxyServers\<server> | Observed 73 |
| Sites Logins (145) | list | Passwords\<site>: User, Password, EncPassword | Observed 74 |
| Dial up (185) | RAS, attempts, interval | isUseWinDialUp, mAttempts, mRedialTime, DialUpEntry | Observed 75 |
| Sounds (195) | events | evDownloadComplete, evDownloadFailed, evQueueFinished, evQueueStarted | Observed 76 |
| Speed limiter (337) | KB/s, always on | sls_maxSpeed, sls_bTOOst, sls_bShChb, sls_bRemIndEx | Observed 78 |
| Progress dialog (367) | tabs, start view | bHideSLTabOnDwnlDlg, bHideCTabOnDwnlDlg, bHideTabsBtn, PrgrDlgVisiblity | Observed 77 |
| Appearance | tray, dark, font, toolbar | TrayIcon, bDkMdAllowed, selectedFont, ToolbarStyle, LargeButtons | Observed 80 |
| Window | placement, sort, find, columns, language | windowPlacementV6, sortOrder, szSearchString, dwSearchFlags, ListSettings\*, LanguageID | Observed 3, 10, 99 |

Automation

| Surface | Detail | Ref |
|---|---|---|
| Command line | /d /p /f /s /q /n /h /a (public), internal set in Observed 52 | Observed 51–55 |
| Single instance | mutex, registry argument hand-off, WM_COMMAND 0x13be / 0x1398 / 0x2714 | Observed 53 |
| COM | ProgID IDMan.CIDMLinkTransmitter, class {ac746233-e9d3-49cd-862f-068f7b7ccca4}, interfaces {4bd46aae-c51f-4bf7-8bc0-2e86e33d1873} and {94d09862-1875-4fc9-b434-91cf25c840a1} (method signatures in Observed 58) | Observed 56–59 |
| Internal schemes | list in Observed 86 | Observed 86 |
| Protocol handlers / verbs | none found in IDMan.exe | Observed 87 |
| Registry keys | Scheduler, Queue, ListSettings, FoldersTree, Passwords, ProxyServers, MCN, GrabberSts (Projects, RecentProjects, IncludeFilters, ExcludeFilters), per-download numeric keys, SpecialKeys, DwnlPanel, DwnlSelPanel, maxID, ConfigTime | Observed 3, 11–14, 26, 65, 73, 74, 90, 92 |

Per-download fields (per-download numeric subkey): Host, Path, FileName, User, WDescription, Description, LastModified, UA, mdtm, Referer, Cookie, PD, PDCType, TPswitch, Port, categoryID, queueID, FileSize, Downloaded, Status, Duration, nAggrV, nExpectedSize, LocalPath, LocalFileName, LogFileName, flags (CISBU, bPHSBU, bFLSBU, bRPCHK, bMUIMPV, bUNRA, cFlags, cFromDll, cFPBrExe, bstrInfo, nAggr2, bPFAV, nAATDID, bChCnt), parts in subkey ChList — Observed 11, 12 (semantics of most flags not determined).

Category masks: see Observed 15. Grabber templates and settings: Observed 89–91. Default timers: Observed 44. Batch limit: 1000 files (Observed 82). Toolbar skin files: Observed 95. Manifest DPI: Observed 98.

## Weaknesses and gaps

1. The schedule test is an equality on the minute with a 30-second poll, so a start is missed if IDM is closed or suspended in that minute, and there is no catch-up — Observed 41, 44.
2. Scheduling depends on the program running (no Task Scheduler), and wake-up depends on the Windows power setting; a separate wake path exists only for sleep — Observed 47–49.
3. Stop conditions are also a minute equality, so the window can be missed the same way — Observed 43.
4. Queue definitions are split between a text file, a binary file and a registry mirror for the main queue, with no version or checksum — Observed 23, 24, 26.
5. The single-instance hand-off passes arguments through shared registry values plus a fixed WM_COMMAND, so two simultaneous calls can overwrite each other, and `/q` is not forwarded — Observed 53.
6. COM has one class with two IUnknown interfaces and no returned id or status, so a caller cannot track what was started; the second interface exists only as an added method pair — Observed 57, 58.
7. Duplicate, extension and site rules live in independent values with different formats (space-separated text, numeric codes), so a new product needs one model for them — Observed 14, 19, 66, 70.
8. The options sheet writes settings into many separate values and keys, including per-site and per-download credentials stored next to ordinary settings — Observed 11, 73, 74.
9. Toolbar skins and dark mode are separate image sets and a flag, and DPI support is system-aware only with a single 150 % image set — Observed 95, 98.
10. Grabber projects, filters and settings spread over a dozen registry keys plus temporary folders — Observed 89–92.
