import AppKit
import XCTest

/// Real on-screen Mac window captures for design review (development only).
///
/// Run the `FondDesignCapture` scheme with `TEST_RUNNER_FOND_DESIGN_OUT=1` (and
/// optionally `TEST_RUNNER_FOND_DESIGN_PHOTOS=<slug>:<base64 JPEG>;…`); it
/// launches the Debug app in `FOND_DESIGN_CAPTURE` mode, a throwaway vault that
/// never touches the owner's vault or the Keychain, and writes one PNG per
/// scene to the runner's temp folder, printed as `FOND DESIGN CAPTURES:`.
/// Skipped without `FOND_DESIGN_OUT`.
final class DesignCaptureUITests: XCTestCase {
    private struct Shot {
        let name: String
        let scene: String
        let dark: Bool
        let size: String
        let waitFor: String
    }

    private let shots = [
        Shot(name: "mac-split-light", scene: "split", dark: false, size: "1280x820", waitFor: "Ingredients"),
        Shot(name: "mac-split-dark", scene: "split", dark: true, size: "1280x820", waitFor: "Ingredients"),
        Shot(name: "mac-split-narrow", scene: "split", dark: false, size: "980x700", waitFor: "Ingredients"),
        Shot(name: "mac-recipe-scaled-light", scene: "scaled", dark: false, size: "1280x820", waitFor: "Ingredients"),
        Shot(name: "mac-recipe-rule-light", scene: "rule", dark: false, size: "1280x820", waitFor: "Adjusted by a rule"),
        Shot(name: "mac-empty", scene: "empty", dark: false, size: "1100x700", waitFor: "Add Sample Recipes"),
        Shot(name: "mac-import-preview-light", scene: "importPreview", dark: false, size: "1100x720", waitFor: "To import"),
        Shot(name: "mac-import-preview-dark", scene: "importPreview", dark: true, size: "1100x720", waitFor: "To import"),
        Shot(name: "mac-import-result-light", scene: "importResult", dark: false, size: "1100x720", waitFor: "Done"),
        Shot(name: "mac-editor-light", scene: "editor", dark: false, size: "1280x860", waitFor: "Edit Recipe"),
        Shot(name: "mac-editor-dark", scene: "editor", dark: true, size: "1280x860", waitFor: "Edit Recipe"),
        Shot(name: "mac-deleted-light", scene: "deleted", dark: false, size: "1100x720", waitFor: "Recently Deleted"),
        Shot(name: "mac-versions-light", scene: "versions", dark: false, size: "1280x860", waitFor: "Compare Versions"),
        Shot(name: "mac-pantry-light", scene: "pantry", dark: false, size: "1280x820", waitFor: "Par Level"),
        Shot(name: "mac-pantry-dark", scene: "pantry", dark: true, size: "1280x820", waitFor: "Par Level"),
        Shot(name: "mac-groceries-light", scene: "groceries", dark: false, size: "1280x820", waitFor: "In Cart"),
        Shot(name: "mac-groceries-dark", scene: "groceries", dark: true, size: "1280x820", waitFor: "In Cart"),
        Shot(name: "mac-plan-light", scene: "plan", dark: false, size: "1440x900", waitFor: "Drag onto a day"),
        Shot(name: "mac-plan-dark", scene: "plan", dark: true, size: "1440x900", waitFor: "Drag onto a day"),
        Shot(name: "mac-recipe-coverage-light", scene: "coverage", dark: false, size: "1280x820",
             waitFor: "Pantry has 5 of 7 ingredients in stock, 71 percent"),
        Shot(name: "mac-recipe-coverage-dark", scene: "coverage", dark: true, size: "1280x820",
             waitFor: "Pantry has 5 of 7 ingredients in stock, 71 percent"),
    ]

    @MainActor
    func testCaptureMacWindows() throws {
        let env = ProcessInfo.processInfo.environment
        guard env["FOND_DESIGN_OUT"] != nil else {
            throw XCTSkip("set FOND_DESIGN_OUT to capture Mac design screens")
        }
        // The runner is sandboxed: write to its temp folder and copy from there.
        let out = FileManager.default.temporaryDirectory.appendingPathComponent("fond-design", isDirectory: true)
        try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        print("FOND DESIGN CAPTURES: \(out.path)")
        // `slug:base64;…`, passed through to the app (neither can read the repo).
        let photos = env["FOND_DESIGN_PHOTOS"] ?? ""
        let only = env["FOND_DESIGN_ONLY"].map { Set($0.split(separator: ",").map(String.init)) }

        for shot in shots where only?.contains(shot.name) ?? true {
            let app = XCUIApplication()
            app.launchEnvironment["FOND_DESIGN_CAPTURE"] = shot.scene
            app.launchEnvironment["FOND_DESIGN_APPEARANCE"] = shot.dark ? "dark" : "light"
            app.launchEnvironment["FOND_DESIGN_SIZE"] = shot.size
            app.launchEnvironment["FOND_DESIGN_PHOTOS"] = photos
            app.launch()
            defer { app.terminate() }
            app.activate()
            let marker = app.descendants(matching: .any)
                .matching(NSPredicate(format: "label == %@ OR value == %@ OR title == %@",
                                      shot.waitFor, shot.waitFor, shot.waitFor))
                .firstMatch
            // Never grab the desktop: skip the shot unless the scene is up.
            guard marker.waitForExistence(timeout: 30) else {
                XCTFail("\(shot.name): no \(shot.waitFor)")
                continue
            }
            // Photos decode and the window settles at its size.
            Thread.sleep(forTimeInterval: 2)

            let window = app.windows.firstMatch
            let png = try crop(XCUIScreen.main.screenshot(), to: window.frame)
            try png.write(to: out.appendingPathComponent("\(shot.name).png"))
        }
    }

    /// The window's rect from a full-screen grab, so popovers (their own
    /// windows) are included where they overlap it.
    private func crop(_ shot: XCUIScreenshot, to frame: CGRect) throws -> Data {
        var rect = CGRect(origin: .zero, size: shot.image.size)
        let cg = try XCTUnwrap(shot.image.cgImage(forProposedRect: &rect, context: nil, hints: nil))
        let scale = CGFloat(cg.width) / shot.image.size.width
        let pixels = CGRect(x: frame.minX * scale, y: frame.minY * scale,
                            width: frame.width * scale, height: frame.height * scale).integral
        let cropped = try XCTUnwrap(cg.cropping(to: pixels))
        let rep = NSBitmapImageRep(cgImage: cropped)
        return try XCTUnwrap(rep.representation(using: .png, properties: [:]))
    }
}
