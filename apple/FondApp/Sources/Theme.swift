import SwiftUI
#if os(iOS)
import UIKit
#else
import AppKit
#endif

/// fond's brand colours (brand/brand-guidelines.md) for the browse and recipe
/// surface. `olive` mirrors the `AccentColor` asset (#204's accent), which
/// tints system chrome such as the Mac sidebar; change both together.
enum FondTheme {
    /// Deep olive in light, light olive in dark: tint, selection, highlights.
    static let olive = dynamic(light: (0x53, 0x69, 0x07), dark: (0x87, 0x9A, 0x39))
    /// The ember dot: kafkade's accent, used only to mark a rule-adjusted
    /// quantity. Never placed directly on olive.
    static let ember = dynamic(light: (0xAF, 0x30, 0x29), dark: (0xD1, 0x4D, 0x41))

    private static func dynamic(light: (Int, Int, Int), dark: (Int, Int, Int)) -> Color {
        func rgb(_ c: (Int, Int, Int)) -> (CGFloat, CGFloat, CGFloat) {
            (CGFloat(c.0) / 255, CGFloat(c.1) / 255, CGFloat(c.2) / 255)
        }
        let l = rgb(light), d = rgb(dark)
        #if os(iOS)
        return Color(UIColor { traits in
            let c = traits.userInterfaceStyle == .dark ? d : l
            return UIColor(red: c.0, green: c.1, blue: c.2, alpha: 1)
        })
        #else
        return Color(NSColor(name: nil) { appearance in
            let dark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            let c = dark ? d : l
            return NSColor(srgbRed: c.0, green: c.1, blue: c.2, alpha: 1)
        })
        #endif
    }
}
