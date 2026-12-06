// swift-tools-version:5.9
// gtscribe for iOS and macOS. Build GtscribeFFI.xcframework first with
// scripts/build-apple.sh (it is not kept in the repository).
import PackageDescription

let package = Package(
    name: "Gtscribe",
    platforms: [.iOS(.v13), .macOS(.v11)],
    products: [
        .library(name: "Gtscribe", targets: ["Gtscribe"]),
    ],
    targets: [
        .binaryTarget(name: "GtscribeFFI", path: "GtscribeFFI.xcframework"),
        .target(
            name: "Gtscribe",
            dependencies: ["GtscribeFFI"],
            linkerSettings: [.linkedFramework("Security"), .linkedFramework("CoreFoundation")]
        ),
        .testTarget(
            name: "GtscribeTests",
            dependencies: ["Gtscribe"],
            resources: [.copy("Resources/public-jfk.pcm")]
        ),
    ]
)
