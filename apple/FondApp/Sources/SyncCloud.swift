import FondKit
import Foundation

/// The CloudKit side of sync: the account, the library header `h` (#186),
/// and the opaque `E`/`D`/`A` records of the private database's `fond` zone
/// (#187). Records cross as type, keyed-PRF name, and ciphertext only; an
/// `A` record's bytes go up as a `CKAsset` file holding that ciphertext.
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
    /// Create-only saves of records that don't depend on each other, in one
    /// request. Reports each record in order: `.saved`, `.exists` with the
    /// bytes already there (never replaced), or `.failed` (including an
    /// unknown result; the engine retries with the same bytes).
    func save(_ records: [SyncRecordDto], expectedAccount: String) async -> CloudSave
    /// Replaces `record` (same type and name) only if iCloud holds exactly
    /// `current` (`nil`: no record); otherwise reports what it holds.
    func replace(_ record: SyncRecordDto, current: Data?, expectedAccount: String) async -> CloudReplace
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
}

/// The container fond's library lives in.
let syncContainerID = "iCloud.com.kafkade.fond"
