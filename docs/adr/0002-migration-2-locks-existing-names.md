# ADR 0002: Migration 2 locks the name of every existing download

**Date:** 27/11/2026
**Status:** accepted

The transfer engine lets the server's name replace the name a download got when it was added. That name comes from `Content-Disposition`, else the last segment of the final address. It is not used when a person or the browser chose the name, and the new column `downloads.name_locked` records which. Version 1 never recorded who chose a name, so migration 2 sets `name_locked = 1` on every row that already exists. A wrong lock costs only a less useful name, such as `download.php`. A wrong unlock silently replaces a name someone chose.

## Considered options

- **Leave the old rows unlocked (`0`).** Old downloads would get the server's name on their first transfer. But a name the owner had typed could be replaced without a word, and nothing in a version-1 row tells the two cases apart.

## Consequences

- **The lock cannot be undone row by row.** After migration 2, no row says whether its name was typed or made from the address. A later version cannot unlock "only the made-up ones".
- **Older rows keep their names** even when the server offers a better one. Few rows are affected: version-1 databases hold only rows added by the scaffold, and none of them had received a byte.
- **New rows record the truth** when they are added. A name typed in the window or sent by the browser is locked; a name made from the address is not.
- Details: [.claude/specs/db/transfer-engine.md](../../.claude/specs/db/transfer-engine.md), "Schema change: migration `0002_name_locked.sql`".
