# Shared (phone ⇄ watch relay) — dormant

`CookSessionPayload.swift` is the plain Codable snapshot the phone relayed to the watchOS
companion and widget; `PhoneSide/` holds the phone half of that relay. All of it is **out of scope
for the iPhone + Mac alpha** and dormant ([`docs/release-alpha.md`](../../docs/release-alpha.md),
"Existing out-of-scope code"; [ADR-024](../../docs/adr/024-iphone-mac-first-product-direction.md)
D-01).

- Not compiled into the app: `FondApp/project.yml` no longer lists `../Shared` as a source, and
  nothing in CI builds it.
- `PhoneSide/PhoneSessionRelay.swift` was the app's WatchConnectivity relay;
  `PhoneSide/CookSessionRelay.swift` keeps the payload building, wrist-control handling, and
  broadcaster protocol that were removed from `CookSessionModel` (#174).

Reviving the Watch means adding `../Shared` back to the app's sources, moving these two files back
into `FondApp/Sources/`, restoring the removed `CookSessionModel` members listed at the top of
`CookSessionRelay.swift`, and binding the relay in `FondApp.swift` again (see git history before
issue #174), alongside the steps in [`../FondWatch/DORMANT.md`](../FondWatch/DORMANT.md).
