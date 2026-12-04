# FondWatch — dormant

The watchOS companion app (active timers, wrist alerts, controls) is **out of scope for the
iPhone + Mac alpha** and kept in the repository dormant
([`docs/release-alpha.md`](../../docs/release-alpha.md), "Existing out-of-scope code";
[ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md) D-01).

- Not in the generated Xcode project (`FondApp/project.yml`), not embedded in the app, and not
  built or tested in CI.
- The app no longer binds the phone-side relay at startup; that code is dormant in
  [`../Shared/PhoneSide/`](../Shared/PhoneSide/).

Do not add features here. Reviving it needs an explicit scope decision in `docs/release-alpha.md`,
then restoring the `FondWatch` target and its embed in `project.yml` (see git history before #174)
and the relay described in [`../Shared/DORMANT.md`](../Shared/DORMANT.md). If it stays unused, it
may be removed later.
