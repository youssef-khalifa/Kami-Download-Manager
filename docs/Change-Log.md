# Change & Decision Log
**Project Name:** Sluice  
**Start Date:** 27/11/2026

> Log every significant change or decision made during the project.  
> This protects you from scope creep and "we never agreed to that" conversations.  
> This is a living document — update it as decisions are made.

---

## How to Use

- Add a new row every time a requirement changes, a decision is made, or scope shifts
- Keep it short — one line per entry is fine
- Reference the doc that was updated: `README.md`, the specs under `.claude/specs`, the ADRs under `docs/adr`, or `docs/Enhancements.md`
- Get the owner's approval before logging major changes

Two columns have a meaning specific to this project:

- **Approved By:** "Owner (delegated)" means the choice was made under the owner's standing delegation ("do whatever is best") and recorded with its reason in the flow's plan. The owner can still overturn it.
- **Version:** the workspace version in `Cargo.toml`.

The log starts with the transfer engine. Earlier decisions are in [docs/adr](adr) and in the plans under [.claude/plans](../.claude/plans).

---

## Log

| # | Date | Type | Module(s) Affected | Description | Reason | Approved By | Doc Updated | Version |
|---|------|------|-------------------|-------------|--------|-------------|-------------|---------|
| 1 | 27/11/2026 | Decision | Engine | Transfers use HTTP/1.1 keep-alive, one connection per segment. HTTP/2 is not used for transfers | HTTP/2 carries every segment over one TCP connection, which cancels the speed-up from several connections (plan B3) | Owner (delegated) | API spec | 0.1.0 |
| 2 | 27/11/2026 | Decision | Engine | A file that changed on the server restarts from byte 0 by itself, with no prompt, and fails after 3 restarts | The partial data of a changed file is useless, and a prompt would stall unattended downloads (plan B6) | Owner (delegated) | API spec | 0.1.0 |
| 3 | 27/11/2026 | Decision | Engine | A clean quit puts running downloads back in the queue; after a crash they come back paused | Quitting or rebooting should not strand downloads, and nothing restarting by itself after a crash prevents a crash loop (plan D1) | Owner (delegated) | API spec | 0.1.0 |
| 4 | 27/11/2026 | Decision | Store | Migration 2 adds `name_locked` and locks every existing row, so a server's name never replaces those rows' names | Version 1 cannot tell a typed name from one made from the address, and replacing a chosen name is the worse mistake | Owner (delegated) | DB spec, ADR 0002 | 0.1.0 |
| 5 | 28/11/2026 | Decision | Engine | Attachment Services (antivirus scan and Mark of the Web) runs on one long-lived COM thread, so saves wait for each other's scan | A new COM apartment per save made SHELL32 end the process (0xC0000409) in 9 of 10 test runs; with one thread, 0 of 12 | Owner (delegated) | Plan, Step 7 | 0.1.0 |
| 6 | 01/12/2026 | Change | Engine | A file under its final name that fails its SHA-256 check is marked and left where it is, even when the download is removed. The next start saves under the next free name | Its bytes were checked before the rename, so a mismatch means it may be someone else's file. The earlier fix moved it to the part path, where a reset or a remove could delete it (review findings N8, N9) | Owner (delegated) | DB spec, README | 0.1.0 |
| 7 | 02/12/2026 | Bug Fix | Engine | Four review rounds changed the engine before release (findings R8-1 to R8-9, N1 to N10, P1 to P9, V9-1 to V9-3) | Code review, security audit and every-scenario testing of the transfer engine | Owner (delegated) | API spec, DB spec, [Enhancements.md](Enhancements.md) | 0.1.0 |
| 8 | 02/12/2026 | Scope Add | Engine, App | Downloads are transferred. This covers segmented, resumable HTTP/1.1 transfers into a sparse part file, and the Main queue running three at a time. It adds `start_download`, `pause_download` and the `downloads:progress` event. The finish step checks the SHA-256, renames without replacing, and runs the antivirus scan, which writes the Mark of the Web | Version 1 stored downloads but never transferred them. This is the smallest slice that downloads real files correctly (plan B1) | Owner (delegated) | README, API spec, DB spec | 0.1.0 |

---

## Type Reference

| Type | When to Use | Impact |
|------|-------------|--------|
| **Decision** | A technical or product decision was made | May affect implementation timeline |
| **Change** | An existing requirement was modified | Usually affects specs and code |
| **Scope Add** | New feature or work added to the project | Increases scope, may delay timeline |
| **Scope Remove** | Feature or work removed from the project | Decreases scope, may accelerate timeline |
| **Bug Fix** | A bug was discovered and fixed | May require code changes |

---

## Summary Stats

| Metric | Count |
|--------|-------|
| Total Changes | 8 |
| Scope Additions | 1 |
| Scope Removals | 0 |
| Major Decisions | 5 |
| Approved Changes | 8 |
