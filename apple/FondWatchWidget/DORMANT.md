# FondWatchWidget — dormant

The watchOS "Next up" complication and Smart Stack widget are **out of scope for the iPhone + Mac
alpha** and kept in the repository dormant
([`docs/release-alpha.md`](../../docs/release-alpha.md), "Existing out-of-scope code";
[ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md) D-01).

- Not in the generated Xcode project (`FondApp/project.yml`), not embedded, and not built or
  tested in CI.

Do not add features here. It ships only inside the Watch app; reviving it follows
[`../FondWatch/DORMANT.md`](../FondWatch/DORMANT.md). If it stays unused, it may be removed later.
