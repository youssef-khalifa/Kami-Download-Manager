# Enhancements Log
**Project Name:** Sluice

> **Note:** This document records every improvement made to existing code over the project's life — what it was, what it became, why it changed, and what impact it had. It is the project's memory of *getting better*, distinct from the Change-Log (which records *what shipped*). Entries are appended automatically at the end of any flow that improved existing code (refactors, performance work, review-driven rework, optimizations) — never for brand-new features or plain bug fixes.
>
> Newest entries first. Keep `before`/`after` to the key change — a focused snippet or a precise description, never the whole diff.

---

## 04/12/2026 — Media capture: review rounds before release

**Area:** `crates/engine/src/media` (the download session, the work folder, the HLS and DASH parsers and the parsing gate), the toolbar popup (`extension/src/popup-page.ts`) and the window's download rows (`app/ui/src/components/download_list.rs`). "As built" notes for the engine changes are in the API and DB specs.
**Triggered by:** fullstack-feature `media-capture`, Cycle 4:

- code review: R8-1
- security audit: V9-1
- the every-scenario test sweep: T10-1, T10-2
- the accessibility review: A12-1 to A12-4
- the refactor in Step 13

**Before:**

```text
- A crash between removing a stream's work folder and marking it complete left the output
  in place, yet the next start downloaded the whole stream again as "name (1).mp4".
- A junction put at a track folder inside a work folder made the next start list and
  delete Sluice-named files at the junction's target.
- Inside the 16 MiB manifest limit, one hostile playlist or manifest could cost 1.7 to
  3.0 GB to parse. Probes parsed several at once, on the async threads.
- m3u8-rs dropped a BYTERANGE or MAP line it could not read, or a segment address that
  was not UTF-8, without a word. The stream then completed broken.
- In the popup, a pressed Download became `disabled`, and a redraw dropped the keyboard
  focus of a playlist summary. The window showed why a download failed only in a tooltip.
- `keyed` and `nothing_dropped` each converted the playlist body to text.
```

**After:**

```text
- A later start without the work folder checks the target. When it holds exactly
  total_bytes, the output is in place and is marked and completed. Otherwise the stream
  starts over (R8-1).
- open() checks the work folder and each track folder with symlink_metadata. One that is
  not a real folder fails as a disk error, and nothing at its target is touched (V9-1).
- The body is counted before it is parsed: at most 400,000 HLS lines or 150,000 DASH
  elements. Every parse runs on a blocking thread, one at a time in the whole engine, and
  a panicking parser frees the gate (T10-1).
- The playlist text is read the way the key check reads it. Every range or map line must
  survive into its segment, and the segment counts must agree (T10-2).
- Download is only aria-disabled, so it keeps the focus. Redraws give the focus back to
  buttons and summaries alike. A failed row shows its reason as text (A12-1 to A12-4).
- parse() converts the body once and hands the same text to both line checks.
```

**Why:**
- A second copy wastes the whole download.
- Deleting files at a junction's target breaks R3: Sluice never touches a file it may not own.
- Gigabytes per manifest let one web page crash Sluice when the popup opens.
- A stream reported complete must be whole.
- Losing the focus, or showing a reason only on hover, shuts keyboard, screen-reader and touch users out.

**Impact:**

- **Tests:** 519 passing in `cargo test --workspace -- --include-ignored` (exit 0), and 54/54 in the extension.
- **Regression tests:** each finding has a test that failed before its fix. The browser check has 3 new checks, and the window check 2 changed ones.
- **Mutation checks:**
  - 9 for the Step 7 rework;
  - 17, plus 3 gate re-runs, for Step 10;
  - 7 integration mutants and 2 panic mutants;
  - 1 popup mutant for A12-1's guard.
  All made the suite fail.
- **Measured:** a hostile manifest is refused before it is parsed. The worst case per document fell from 1.7-3.0 GB to a few hundred MB, and 400,001 lines are refused in under 500 ms.
- **Live checks:** on the release build, `run.ps1` passed 33/33 and the browser check 35/35 on 04/12/2026.
- **Known limits kept:**
  - V9-4 (low): a single 16 MiB attribute line peaks at about 360 MB.
  - R8-3: a path over about 258 characters reports `ffmpeg_missing`.
  - R8-4: a service worker's manifests are not listed.

**Docs affected:** none versioned, because there is no PRD or Technical-Spec yet. The API and DB specs carry "As built" notes, and the README describes the result.

**Follow-up idea:** the window shows the text for an error code, not Sluice's own message, so `unsupported_stream` hides the reason the popup shows (Step 12).

---

## 02/12/2026 — Transfer engine: four review rounds before release

**Area:** `crates/engine`: the transfer session, the finish step, the scheduler and the Windows calls in `platform.rs`. "As built" notes for these changes are in the API and DB specs.
**Triggered by:** backend-feature `transfer-engine`, Cycle 4:

- code review: R8-1 to R8-9, N1 to N10, P1 to P9
- security audit: V9-1 to V9-3
- the every-scenario test sweep

**Before:**

```text
- A resume trusted If-Range and the total alone. A server that ignored If-Range, or a file
  with only a weak ETag or no validator, could join bytes from two versions of a file.
- A 401, 403 or 410 for a later piece, at an address reached through a redirect (a signed
  link that expired), failed the download.
- A quit during the antivirus scan left the finished file under its final name. The next
  start found no part file and downloaded a second copy as "name (1).ext". Empty files and
  files of unknown size did the same.
- A paused download of unknown size whose part file was renamed to the final name could
  be completed as the whole file: its checkpoints looked the same as a finished body's.
- The fallback that writes the Mark of the Web gave up at once when another program held
  the file with delete access. The file then completed without a mark.
- The first fix for a file in place that failed its checksum (N8) moved it to the part
  path. There a reset or a remove could delete it, though it might not be Sluice's file.
```

**After:**

```text
- Every 206 is compared with the first answer. A strong ETag decides. Otherwise a weak
  ETag or a Last-Modified difference counts, and with neither, the media type does. A
  difference restarts from byte 0 (R8-1, R8-4, N1).
- That answer counts as a failed attempt. The transfer saves its progress and asks the
  added address again, so the redirect is fresh (P1).
- The next start finishes a file in place without downloading it again, when the part
  file is known to be gone and the file holds exactly the bytes received. That start runs
  only the checksum, the mark and the completion (R8-9, N4a, N4b, V9-1, P6, P7).
- The last checkpoint of a download of unknown size stores the size with its closed
  segment. A paused one keeps its open segment and never counts as finished (N7).
- The fallback tries again 10 times, 100 ms apart, while the file is held that way (V9-2).
- A file in place that fails its checksum is marked and stays where it is. The next start
  saves under the next free name, and removing the download keeps the file (N9).
```

**Why:** Each "before" could cost the user something they had:

- a corrupt file joined from two versions
- a long download that failed near the end
- a wasted second copy
- a partial file accepted as whole
- a file without its Mark of the Web
- someone else's file put where Sluice deletes

**Impact:**

- **Tests:** 215 at the end of Step 7 (28/11/2026), and 308 on 02/12/2026, all passing (`cargo test --workspace`, exit 0).
- **Regression tests:** each code fix has one that failed before the fix or against a mutant. The exception is P7, whose test would have to change file permissions.
- **Mutation checks:** all 24, M1 to M24, made the suite fail.
- **Live check:** the release build passed all 55 checks on 02/12/2026.
- **Known limits kept:**
  - P2: the seconds between the rename and the completion, which the next start closes.
  - V9-3, Low: a final address over 8,192 characters is not stored, so the mark can fall back to the added address.

**Docs affected:** none versioned, because there is no PRD or Technical-Spec yet. The API and DB specs carry an "As built" note for each finding, and the README describes the result.

---
