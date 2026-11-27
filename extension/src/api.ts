// Firefox exposes the promise-based `browser` namespace; Chrome and Edge expose `chrome`, which
// also returns promises in Manifest V3. Only the APIs both provide are used.

declare const browser: typeof chrome | undefined;

export const api: typeof chrome = typeof browser !== "undefined" && browser !== undefined ? browser : chrome;
