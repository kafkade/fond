import FondKit
import Foundation

/// The CloudKit side of sync: the account, the library header `h` (#186),
/// and the opaque `E`/`D`/`A` records of the private database's `fond` zone
/// (#187, #188). Records cross as type, keyed-PRF name, and ciphertext only;
/// an `A` record's bytes go up as a `CKAsset` file holding that ciphertext.
///
/// Every call names the account it expects (the hash the engine pinned) and
/// fails with `accountChanged` instead of reading or writing under another
/// account. `CloudKitCloud` is the real adapter; the app uses it only in
/// builds with the iCloud entitlement (`FOND_CLOUDKIT`, #218), and
/// `UnavailableCloud` otherwise. Account changes reach the controller
/// through a `SyncAccountEvents` source.
protocol SyncCloud: Sendable {
    func account() async -> SyncAccountDto
    func fetchHeader(expectedAccount: String) async -> CloudFetch
    /// Create-only: never replaces an existing `h`.
    func createHeader(_ bytes: Data, expectedAccount: String) async -> CloudCreate
    /// Create-only saves of records that don't depend on each other, in one
    /// request. Reports each record in order: `.saved`, `.exists` with the
    /// bytes already there (never replaced), or `.failed` (including an
    /// unknown result; the engine retries with the same bytes).
    func save(_ records: [SyncRecordDto], expectedAccount: String) async -> CloudSave
    /// Replaces `record` (same type and name) only if iCloud holds exactly
    /// `current` (`nil`: no record); otherwise reports what it holds.
    func replace(_ record: SyncRecordDto, current: Data?, expectedAccount: String) async -> CloudReplace
    /// One page of the zone's change feed since `token` (`nil`: from the
    /// start). Asset records may be left out; a failure is never "no changes".
    func fetchChanges(since token: Data?, expectedAccount: String) async -> CloudChanges
    /// Asset records by name, in the order asked (`nil`: not in iCloud).
    func fetchAssets(_ names: [String], expectedAccount: String) async -> CloudAssets
}

enum CloudChanges {
    case changes(records: [SyncRecordDto], deleted: [String], token: Data, more: Bool)
    /// The token is no longer valid: enumerate from the start.
    case tokenExpired
    case failed
    case accountChanged
}

enum CloudAssets {
    case records([Data?])
    case failed
    case accountChanged
}

/// Tells the controller when the iCloud account changes (sign-out or a
/// switch). Fakeable; the CloudKit one observes `CKAccountChanged`.
protocol SyncAccountEvents: Sendable {
    func changes() -> AsyncStream<Void>
}

/// No account events (builds without iCloud).
struct NoAccountEvents: SyncAccountEvents {
    func changes() -> AsyncStream<Void> { AsyncStream { $0.finish() } }
}

enum CloudSave {
    case outcomes([SyncSaveOutcomeDto])
    case accountChanged
}

enum CloudReplace: Equatable {
    case replaced
    /// iCloud holds something else (`nil`: nothing).
    case conflict(Data?)
    /// Not replaced, or unknown.
    case failed
    case accountChanged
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
    func save(_ records: [SyncRecordDto], expectedAccount: String) async -> CloudSave {
        .outcomes(records.map { _ in .failed })
    }
    func replace(_ record: SyncRecordDto, current: Data?, expectedAccount: String) async -> CloudReplace { .failed }
    func fetchChanges(since token: Data?, expectedAccount: String) async -> CloudChanges { .failed }
    func fetchAssets(_ names: [String], expectedAccount: String) async -> CloudAssets { .failed }
}

/// The container fond's library lives in.
let syncContainerID = "iCloud.com.kafkade.fond"
