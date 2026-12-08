import CloudKit
import FondKit
import Foundation

/// How fond's records look in CloudKit (ADR-025 §4): the private database of
/// `iCloud.com.kafkade.fond`, one custom zone `fond`, record types `H`, `E`,
/// `D`, `A`, keyed-PRF names (plus the fixed `h`), and exactly one field,
/// `p`: the envelope bytes, or for `A` a `CKAsset` file holding them.
/// Pure helpers, testable without iCloud.
enum CloudKitRecords {
    static let zoneName = "fond"
    static let field = "p"
    static let databaseScope = CKDatabase.Scope.private
    /// Upload staging for `A` records (ciphertext only); swept on launch.
    static let assetFilePrefix = "fond-sync-asset-"

    static var zoneID: CKRecordZone.ID {
        CKRecordZone.ID(zoneName: zoneName, ownerName: CKCurrentUserDefaultName)
    }

    static func recordType(_ type: SyncRecordTypeDto) -> CKRecord.RecordType {
        switch type {
        case .header: return "H"
        case .batch: return "E"
        case .head: return "D"
        case .asset: return "A"
        }
    }

    static func syncType(_ type: CKRecord.RecordType) -> SyncRecordTypeDto? {
        switch type {
        case "H": return .header
        case "E": return .batch
        case "D": return .head
        case "A": return .asset
        default: return nil
        }
    }

    static func id(_ name: String) -> CKRecord.ID {
        CKRecord.ID(recordName: name, zoneID: zoneID)
    }

    /// `dto` as a CloudKit record, written into `existing` when given (to keep
    /// its change tag). An asset's ciphertext goes into a temporary file the
    /// caller deletes after the save.
    static func record(
        for dto: SyncRecordDto,
        into existing: CKRecord? = nil,
        temporaryDirectory: URL = FileManager.default.temporaryDirectory
    ) throws -> (record: CKRecord, file: URL?) {
        let record = existing ?? CKRecord(recordType: recordType(dto.recordType), recordID: id(dto.name))
        guard dto.recordType == .asset else {
            record[field] = dto.bytes as NSData
            return (record, nil)
        }
        let url = temporaryDirectory.appendingPathComponent(assetFilePrefix + UUID().uuidString)
        try dto.bytes.write(to: url, options: .atomic)
        record[field] = CKAsset(fileURL: url)
        return (record, url)
    }

    /// The envelope bytes a record holds.
    static func bytes(of record: CKRecord) -> Data? {
        if let data = record[field] as? Data { return data }
        if let asset = record[field] as? CKAsset, let url = asset.fileURL {
            return try? Data(contentsOf: url)
        }
        return nil
    }

    static func dto(from record: CKRecord) -> SyncRecordDto? {
        guard record.recordID.zoneID.zoneName == zoneName,
              let type = syncType(record.recordType),
              let bytes = bytes(of: record)
        else { return nil }
        return SyncRecordDto(recordType: type, name: record.recordID.recordName, bytes: bytes)
    }
}

/// The CloudKit adapter (#188), following the contract in `SyncCloud`:
/// every operation first checks it's still the expected account; `h` and
/// the `E`/`A` records are create-only; replaces are conditional on the
/// record's change tag; a failed read is never absence. Used only in builds
/// with the iCloud entitlement (`FOND_CLOUDKIT`, #218).
final class CloudKitCloud: SyncCloud, @unchecked Sendable {
    private let containerID: String
    private let container: CKContainer
    private let lock = NSLock()
    private var zoneReady = false

    init(containerID: String = syncContainerID) {
        self.containerID = containerID
        container = CKContainer(identifier: containerID)
    }

    private var database: CKDatabase { container.privateCloudDatabase }

    func account() async -> SyncAccountDto {
        do {
            switch try await container.accountStatus() {
            case .available:
                // Asked every time: an account switch can land before its
                // notification does.
                let name = try await container.userRecordID().recordName
                return .available(containerId: containerID, userRecordName: name)
            case .noAccount: return .noAccount
            case .restricted: return .restricted
            case .temporarilyUnavailable: return .temporarilyUnavailable
            case .couldNotDetermine: return .couldNotDetermine
            @unknown default: return .couldNotDetermine
            }
        } catch {
            return .couldNotDetermine
        }
    }

    /// Whether the signed-in account is still `expected` (checked at each
    /// operation; nothing is read or written under another account).
    private func isExpected(_ expected: String) async -> Bool {
        guard case .available(let container, let user) = await account() else { return false }
        return syncAccountHash(containerId: container, userRecordName: user) == expected
    }

    /// Create the zone once (writes only; reads never create it).
    private func ensureZone() async throws {
        if lock.withLock({ zoneReady }) { return }
        _ = try await database.modifyRecordZones(saving: [CKRecordZone(zoneID: CloudKitRecords.zoneID)], deleting: [])
        lock.withLock { zoneReady = true }
    }

    /// The zone went away (deleted by a new-library reset): create it again
    /// before the next write.
    private func noteZoneGone(_ error: Error) {
        guard let error = error as? CKError, [.zoneNotFound, .userDeletedZone].contains(error.code) else { return }
        lock.withLock { zoneReady = false }
    }

    func fetchHeader(expectedAccount: String) async -> CloudFetch {
        guard await isExpected(expectedAccount) else { return .accountChanged }
        do {
            let record = try await database.record(for: CloudKitRecords.id("h"))
            guard let bytes = CloudKitRecords.bytes(of: record) else { return .failed }
            return .present(bytes)
        } catch let error as CKError where Self.isAbsent(error) {
            return .absent
        } catch {
            return .failed
        }
    }

    func createHeader(_ bytes: Data, expectedAccount: String) async -> CloudCreate {
        guard await isExpected(expectedAccount) else { return .accountChanged }
        do {
            try await ensureZone()
        } catch {
            return .ambiguous
        }
        let dto = SyncRecordDto(recordType: .header, name: "h", bytes: bytes)
        guard let (record, _) = try? CloudKitRecords.record(for: dto) else { return .ambiguous }
        do {
            let (saves, _) = try await database.modifyRecords(
                saving: [record], deleting: [], savePolicy: .ifServerRecordUnchanged, atomically: false)
            switch saves[record.recordID] {
            case .success: return .created
            case .failure(let error as CKError) where error.code == .serverRecordChanged: return .alreadyExists
            default: return .ambiguous
            }
        } catch let error as CKError where error.code == .serverRecordChanged {
            return .alreadyExists
        } catch {
            return .ambiguous
        }
    }

    func save(_ records: [SyncRecordDto], expectedAccount: String) async -> CloudSave {
        guard await isExpected(expectedAccount) else { return .accountChanged }
        let failed = CloudSave.outcomes(records.map { _ in .failed })
        do {
            try await ensureZone()
        } catch {
            return failed
        }
        var files: [URL] = []
        defer { for url in files { try? FileManager.default.removeItem(at: url) } }
        var built: [CKRecord] = []
        for dto in records {
            guard let (record, file) = try? CloudKitRecords.record(for: dto) else { return failed }
            built.append(record)
            if let file { files.append(file) }
        }
        do {
            let (saves, _) = try await database.modifyRecords(
                saving: built, deleting: [], savePolicy: .ifServerRecordUnchanged, atomically: false)
            return .outcomes(records.map { dto in
                switch saves[CloudKitRecords.id(dto.name)] {
                case .success: return .saved
                case .failure(let error):
                    noteZoneGone(error)
                    return Self.outcome(error)
                case nil: return .failed
                }
            })
        } catch {
            noteZoneGone(error)
            return failed
        }
    }

    func replace(_ record: SyncRecordDto, current: Data?, expectedAccount: String) async -> CloudReplace {
        guard await isExpected(expectedAccount) else { return .accountChanged }
        let id = CloudKitRecords.id(record.name)
        var existing: CKRecord?
        do {
            existing = try await database.record(for: id)
        } catch let error as CKError where Self.isAbsent(error) {
            existing = nil
        } catch {
            return .failed
        }
        let held = existing.flatMap(CloudKitRecords.bytes(of:))
        // A record we can't read is never replaced.
        if existing != nil, held == nil { return .failed }
        guard held == current else { return .conflict(held) }
        do {
            try await ensureZone()
            let (built, file) = try CloudKitRecords.record(for: record, into: existing)
            defer { if let file { try? FileManager.default.removeItem(at: file) } }
            let (saves, _) = try await database.modifyRecords(
                saving: [built], deleting: [], savePolicy: .ifServerRecordUnchanged, atomically: false)
            switch saves[id] {
            case .success:
                return .replaced
            case .failure(let error as CKError) where error.code == .serverRecordChanged:
                return .conflict(error.serverRecord.flatMap(CloudKitRecords.bytes(of:)))
            case .failure(let error):
                noteZoneGone(error)
                return .failed
            case nil:
                return .failed
            }
        } catch {
            noteZoneGone(error)
            return .failed
        }
    }

    func fetchChanges(since token: Data?, expectedAccount: String) async -> CloudChanges {
        guard await isExpected(expectedAccount) else { return .accountChanged }
        var previous: CKServerChangeToken?
        if let token {
            guard let decoded = try? NSKeyedUnarchiver.unarchivedObject(ofClass: CKServerChangeToken.self, from: token)
            else { return .tokenExpired }
            previous = decoded
        }
        do {
            let page = try await database.recordZoneChanges(inZoneWith: CloudKitRecords.zoneID, since: previous)
            var records: [SyncRecordDto] = []
            for (_, result) in page.modificationResultsByID {
                // A record that didn't come through fails the page, so the
                // token never moves past it.
                guard case .success(let change) = result else { return .failed }
                // Asset records are fetched by reference after apply (§9).
                guard change.record.recordType != "A" else { continue }
                guard let dto = CloudKitRecords.dto(from: change.record) else { return .failed }
                records.append(dto)
            }
            records.sort { $0.name < $1.name }
            let next = try NSKeyedArchiver.archivedData(withRootObject: page.changeToken, requiringSecureCoding: true)
            return .changes(
                records: records, deleted: page.deletions.map(\.recordID.recordName), token: next, more: page.moreComing)
        } catch let error as CKError where error.code == .changeTokenExpired {
            return .tokenExpired
        } catch {
            return .failed
        }
    }

    func fetchAssets(_ names: [String], expectedAccount: String) async -> CloudAssets {
        guard await isExpected(expectedAccount) else { return .accountChanged }
        let ids = names.map(CloudKitRecords.id)
        do {
            let results = try await database.records(for: ids)
            var out: [Data?] = []
            for id in ids {
                switch results[id] {
                case .success(let record):
                    out.append(CloudKitRecords.bytes(of: record))
                case .failure(let error as CKError) where Self.isAbsent(error):
                    out.append(nil)
                case .failure, nil:
                    return .failed
                }
            }
            return .records(out)
        } catch {
            return .failed
        }
    }

    /// CloudKit says authoritatively there's no such record (or zone).
    static func isAbsent(_ error: CKError) -> Bool {
        [.unknownItem, .zoneNotFound, .userDeletedZone].contains(error.code)
    }

    /// A failed create-only save: our name already holds a record (report
    /// its bytes, never replace it), or the save didn't go through.
    static func outcome(_ error: Error) -> SyncSaveOutcomeDto {
        guard let error = error as? CKError, error.code == .serverRecordChanged,
              let server = error.serverRecord, let bytes = CloudKitRecords.bytes(of: server)
        else { return .failed }
        return .exists(bytes: bytes)
    }
}

/// `CKAccountChanged` as account events.
struct CloudKitAccountEvents: SyncAccountEvents {
    func changes() -> AsyncStream<Void> {
        AsyncStream { continuation in
            let observer = NotificationCenter.default.addObserver(
                forName: .CKAccountChanged, object: nil, queue: nil
            ) { _ in continuation.yield() }
            let box = ObserverBox(observer)
            continuation.onTermination = { _ in NotificationCenter.default.removeObserver(box.observer) }
        }
    }
}

private final class ObserverBox: @unchecked Sendable {
    let observer: NSObjectProtocol
    init(_ observer: NSObjectProtocol) { self.observer = observer }
}
