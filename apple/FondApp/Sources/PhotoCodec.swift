import CoreGraphics
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// Decodes and downsamples vault photos entirely in memory (N-02): ImageIO
/// reads from `Data`, its own cache is off, and encoded thumbnails go back to
/// the vault, never to a file.
enum PhotoCodec {
    /// Longest edge of a stored list thumbnail, in pixels.
    static let thumbnailPixels = 256

    /// A downsampled image no larger than `maxPixels` on its longest edge,
    /// honoring the photo's orientation.
    static func image(from data: Data, maxPixels: Int) -> CGImage? {
        let sourceOptions = [kCGImageSourceShouldCache: false] as CFDictionary
        guard let source = CGImageSourceCreateWithData(data as CFData, sourceOptions) else { return nil }
        let options = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceShouldCache: false,
            kCGImageSourceThumbnailMaxPixelSize: maxPixels,
        ] as CFDictionary
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options)
    }

    /// JPEG bytes of `image`, encoded in memory.
    static func jpeg(_ image: CGImage, quality: Double = 0.8) -> Data? {
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(
            data as CFMutableData, UTType.jpeg.identifier as CFString, 1, nil)
        else { return nil }
        CGImageDestinationAddImage(
            destination, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return data as Data
    }
}
