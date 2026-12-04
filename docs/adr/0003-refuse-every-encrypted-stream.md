# ADR 0003: Refuse every encrypted stream, AES-128 included

**Date:** 04/12/2026
**Status:** accepted

Sluice downloads HLS and DASH streams that pages load. It refuses any stream with encryption: an HLS `#EXT-X-KEY` or `#EXT-X-SESSION-KEY` whose method is not `NONE`, anywhere in the playlist, and any DASH `ContentProtection`. This includes plain HLS AES-128, whose key is a public URL with no DRM system behind it. The refusal comes before any segment, key or work folder (`protected`, plan C7), so Sluice never fetches a key and never decrypts. Protected content stays out of scope, and one simple rule holds that line where telling the cases apart would not.

## Considered options

- **Decrypt AES-128 and refuse only DRM (Widevine, PlayReady, FairPlay).** It would download more streams, because some sites use AES-128 only against hotlinking. But a site that encrypts is saying it does not want its stream copied. A key URL can sit behind a licence check that looks no different from a plain one. Sluice would also have to fetch keys, keep them in memory and run decryption: code that exists only to get past protection. The line between "just AES" and "access control" would rest on guesses about each site.
- **Ask the user each time.** This moves the same judgement to someone with less information, and it still needs all the decryption code.

## Consequences

- **Some unprotected-in-spirit streams are refused.** The popup says why ("protected") and offers no Download. The README lists this under what Sluice does not download.
- **No key handling exists in the code base.** No key is ever requested, stored or logged, and there is no decryption dependency to audit or update.
- **Changing this later is a policy decision, not a code fix.** It would need the decryption path, key-fetch rules (cookies, referrers, licence servers) and a new security review. Any change must keep DRM refused.
- Details: [.claude/specs/api/media-capture.md](../../.claude/specs/api/media-capture.md), "Refusals", and the plan's C7 in [.claude/plans/media-capture.md](../../.claude/plans/media-capture.md).
