// swift-tools-version: 5.9
// The app's library of songs and mods: plain Foundation,
// so it is tested on the Mac with `swift test` and can be taken by the Swift-only repo as is.
import PackageDescription

let package = Package(
    name: "OrbLibrary",
    platforms: [.iOS(.v17), .macOS(.v14)],
    products: [.library(name: "OrbLibrary", targets: ["OrbLibrary"])],
    targets: [
        .target(name: "OrbLibrary"),
        .testTarget(name: "OrbLibraryTests", dependencies: ["OrbLibrary"]),
    ]
)
