# T14 popup renders (Step 7 smoke check)

The built popup (`extension/dist/popup.html` and `popup.js`) was drawn by headless Edge 158 with a throwaway profile, outside the extension system. A stub `browser` object answered `i18n` (the real `_locales/en/messages.json`), `tabs.query`, `permissions`, `storage.session` and `runtime.sendMessage`. All addresses are example domains. This checks the page wiring (`popup-page.ts`, `popup.html`, `popup.css`), which has no unit tests. The real browser run is T17.

| File | State | What it shows |
| --- | --- | --- |
| `t14-popup-no-access.png` | No host access, nothing listed | The explanation and the "Allow on all sites" button |
| `t14-popup-empty.png` | Access granted, nothing listed | The empty-list text |
| `t14-popup-app-down.png` | The probe answered `app_unavailable` | D3: the flat list without details, each with Download, and the notice |
| `t14-popup-full-dark.png` | Probe answers, two Downloads pressed | Quality, length and size; two variants folded under their master with folder labels; protected and live streams without Download, each with one line; a failed lookup with Sluice's own words and Download kept; "Added to Sluice." with the button disabled; a declined download with its reason and the button usable |
| `t14-popup-full-light.png` | The same, light theme | The light colours |
