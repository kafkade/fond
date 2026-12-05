import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Where a photo was taken, as saved in its metadata, and removing it, all in
/// memory (N-02).
///
/// Scope, used the same way for the prompt, the marker, and removal: the EXIF
/// GPS dictionary; IPTC City, Sub-location, Province/State, Country, and
/// Country code; and XMP `exif:GPS*`, `photoshop:City/State/Country`,
/// `Iptc4xmpCore:Location/CountryCode`, and `Iptc4xmpExt:LocationShown` /
/// `LocationCreated`. Removal fails closed: a copy that still has any of
/// these is never returned.
enum PhotoLocation {
    /// When `photoLocationPolicy` is unset, fond asks on the first photo with a
    /// location and saves the answer.
    enum Policy: String, CaseIterable, Identifiable {
        case ask, remove, keep
        var id: String { rawValue }
    }

    static let policyKey = "photoLocationPolicy"

    private static let iptcKeys: [CFString] = [
        kCGImagePropertyIPTCCity,
        kCGImagePropertyIPTCSubLocation,
        kCGImagePropertyIPTCProvinceState,
        kCGImagePropertyIPTCCountryPrimaryLocationName,
        kCGImagePropertyIPTCCountryPrimaryLocationCode,
    ]

    /// `(namespace URI, name)` of XMP tags in scope, matched by namespace so a
    /// different prefix can't hide them; a `nil` name means any tag in that
    /// namespace whose name starts with "GPS".
    private static let xmpTags: [(String, String?)] = [
        ("http://ns.adobe.com/exif/1.0/", nil),
        ("http://ns.adobe.com/photoshop/1.0/", "City"),
        ("http://ns.adobe.com/photoshop/1.0/", "State"),
        ("http://ns.adobe.com/photoshop/1.0/", "Country"),
        ("http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/", "Location"),
        ("http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/", "CountryCode"),
        ("http://iptc.org/std/Iptc4xmpExt/2008-02-29/", "LocationShown"),
        ("http://iptc.org/std/Iptc4xmpExt/2008-02-29/", "LocationCreated"),
    ]

    /// Images larger than this many pixels aren't decoded.
    static let maxPixels = 100_000_000

    private static let noCache = [kCGImageSourceShouldCache: false] as CFDictionary

    /// Whether the photo's metadata says where it was taken, in any image the
    /// file holds. `nil` when that can't be checked (not a readable image).
    static func hasLocation(_ data: Data) -> Bool? {
        guard let source = CGImageSourceCreateWithData(data as CFData, noCache),
              CGImageSourceGetType(source) != nil else { return nil }
        let count = CGImageSourceGetCount(source)
        guard count > 0 else { return nil }
        for index in 0..<count {
            guard let props = CGImageSourceCopyPropertiesAtIndex(source, index, noCache) as? [CFString: Any] else {
                return nil
            }
            if let gps = props[kCGImagePropertyGPSDictionary] as? [CFString: Any], !gps.isEmpty {
                return true
            }
            if let iptc = props[kCGImagePropertyIPTCDictionary] as? [CFString: Any],
               iptcKeys.contains(where: { iptc[$0] != nil }) {
                return true
            }
            if let metadata = CGImageSourceCopyMetadataAtIndex(source, index, nil),
               !locationPaths(in: metadata).isEmpty {
                return true
            }
        }
        return false
    }

    /// The photo without its location: a lossless copy when the format
    /// allows, else a JPEG of its pixels with no metadata. `nil` when neither
    /// can be verified clean; the original must then not be stored.
    static func removingLocation(_ data: Data) -> Data? {
        guard let source = CGImageSourceCreateWithData(data as CFData, noCache),
              let type = CGImageSourceGetType(source) else { return nil }
        let count = CGImageSourceGetCount(source)
        guard count > 0 else { return nil }
        // A lossless copy only for a single image; a container with several
        // keeps just its primary image, re-encoded.
        if count == 1, let copy = losslessCopy(source, type: type), hasLocation(copy) == false {
            return copy
        }
        if let pixels = reencoded(source), hasLocation(pixels) == false {
            return pixels
        }
        return nil
    }

    /// Paths of in-scope XMP tags, top level.
    private static func locationPaths(in metadata: CGImageMetadata) -> [String] {
        guard let tags = CGImageMetadataCopyTags(metadata) as? [CGImageMetadataTag] else { return [] }
        var paths: [String] = []
        for tag in tags {
            guard let namespace = CGImageMetadataTagCopyNamespace(tag) as String?,
                  let prefix = CGImageMetadataTagCopyPrefix(tag) as String?,
                  let name = CGImageMetadataTagCopyName(tag) as String? else { continue }
            let inScope = xmpTags.contains { uri, n in
                uri == namespace && (n.map { $0 == name } ?? name.hasPrefix("GPS"))
            }
            if inScope { paths.append("\(prefix):\(name)") }
        }
        return paths
    }

    private static func losslessCopy(_ source: CGImageSource, type: CFString) -> Data? {
        let out = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(out as CFMutableData, type, 1, nil) else {
            return nil
        }
        var options: [CFString: Any] = [kCGImageMetadataShouldExcludeGPS: true]
        if let metadata = CGImageSourceCopyMetadataAtIndex(source, 0, nil),
           let mutable = CGImageMetadataCreateMutableCopy(metadata) {
            for path in locationPaths(in: metadata) {
                CGImageMetadataRemoveTagWithPath(mutable, nil, path as CFString)
            }
            for key in iptcKeys {
                // IPTC fields are mirrored in XMP under these properties.
                if let path = iptcXMPPath(key) { CGImageMetadataRemoveTagWithPath(mutable, nil, path as CFString) }
            }
            options[kCGImageDestinationMetadata] = mutable
            options[kCGImageDestinationMergeMetadata] = false
        }
        var error: Unmanaged<CFError>?
        guard CGImageDestinationCopyImageSource(destination, source, options as CFDictionary, &error) else {
            return nil
        }
        return out as Data
    }

    private static func iptcXMPPath(_ key: CFString) -> String? {
        switch key {
        case kCGImagePropertyIPTCCity: "photoshop:City"
        case kCGImagePropertyIPTCSubLocation: "Iptc4xmpCore:Location"
        case kCGImagePropertyIPTCProvinceState: "photoshop:State"
        case kCGImagePropertyIPTCCountryPrimaryLocationName: "photoshop:Country"
        case kCGImagePropertyIPTCCountryPrimaryLocationCode: "Iptc4xmpCore:CountryCode"
        default: nil
        }
    }

    /// The full-size pixels, upright, as a JPEG with no metadata at all.
    private static func reencoded(_ source: CGImageSource) -> Data? {
        let props = CGImageSourceCopyPropertiesAtIndex(source, 0, noCache) as? [CFString: Any] ?? [:]
        let width = props[kCGImagePropertyPixelWidth] as? Int ?? 0
        let height = props[kCGImagePropertyPixelHeight] as? Int ?? 0
        // Never decode an image past the pixel limit.
        guard width > 0, height > 0,
              width.multipliedReportingOverflow(by: height).partialValue <= maxPixels else { return nil }
        let options = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCache: false,
            kCGImageSourceThumbnailMaxPixelSize: max(width, height),
        ] as CFDictionary
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options) else { return nil }
        return PhotoCodec.jpeg(image, quality: 0.9)
    }
}
