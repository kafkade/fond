import FondKit
import Foundation

/// The CloudKit side of enrollment (#186): the account, and the library
/// header `h` in the private database's `fond` zone.
///
/// Every call names the account it expects (the hash the engine pinned) and
/// fails with `accountChanged` instead of reading or writing under another
/// account. The real CloudKit adapter arrives with the iCloud entitlement
/// (#187, #218); until then the app uses `UnavailableCloud`. The adapter
/// must also call `SyncController.accountChanged()` on `CKAccountChanged`
/// (sign-out or a switch), which pauses an enrolled device.
protocol SyncCloud: Sendable {
    func account() async -> SyncAccountDto
    func fetchHeader(expectedAccount: String) async -> CloudFetch
    /// Create-only: never replaces an existing `h`.
    func createHeader(_ bytes: Data, expectedAccount: String) async -> CloudCreate
}

enum CloudFetch: Equatable {
    case absent
    case present(Data)
    case failed
    case accountChanged
}

enum CloudCreate: Equatable {
    case created
    case alreadyExists
    /// Unknown result (timeout, network): it may have been created.
    case ambiguous
    case accountChanged
}

/// This build has no CloudKit entitlement: sync can't start.
struct UnavailableCloud: SyncCloud {
    func account() async -> SyncAccountDto { .notInThisVersion }
    func fetchHeader(expectedAccount: String) async -> CloudFetch { .failed }
    func createHeader(_ bytes: Data, expectedAccount: String) async -> CloudCreate { .ambiguous }
}

/// The container fond's library lives in.
let syncContainerID = "iCloud.com.kafkade.fond"
