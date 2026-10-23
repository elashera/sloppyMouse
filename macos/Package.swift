// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "SloppyMouseMenuBar",
    platforms: [.macOS(.v13)],
    products: [.executable(name: "SloppyMouseMenuBar", targets: ["SloppyMouseMenuBar"])],
    targets: [
        .target(name: "MenuBarCore"),
        .executableTarget(name: "SloppyMouseMenuBar", dependencies: ["MenuBarCore"]),
        .testTarget(name: "MenuBarCoreTests", dependencies: ["MenuBarCore"])
    ]
)
