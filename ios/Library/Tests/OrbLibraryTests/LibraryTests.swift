import Foundation
import Testing

@testable import OrbLibrary

/// A library in a fresh temporary folder, with a scratch folder for files from "elsewhere".
struct Fixture {
    let base: URL
    let library: Library
    let elsewhere: URL

    init() throws {
        base = FileManager.default.temporaryDirectory
            .appendingPathComponent("orb-library-\(UUID().uuidString)", isDirectory: true)
        library = Library(root: base.appendingPathComponent("Documents", isDirectory: true))
        elsewhere = base.appendingPathComponent("elsewhere", isDirectory: true)
        try FileManager.default.createDirectory(at: elsewhere, withIntermediateDirectories: true)
        try library.prepare()
    }

    @discardableResult
    func write(_ name: String, _ text: String, in dir: URL? = nil) throws -> URL {
        let url = (dir ?? elsewhere).appendingPathComponent(name)
        try FileManager.default.createDirectory(
            at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(text.utf8).write(to: url)
        return url
    }

    func names(_ kind: FileKind) -> [String] {
        library.entries(kind).map { e in e.section.map { "\($0)/\(e.name)" } ?? e.name }
    }
}

@Test func kindsByExtensionInAnyCase() {
    #expect(FileKind(url: URL(fileURLWithPath: "/a/AnkhMorph.RBS")) == .song)
    #expect(FileKind(url: URL(fileURLWithPath: "/a/x.rbs")) == .song)
    #expect(FileKind(url: URL(fileURLWithPath: "/a/TOOL.RBM")) == .mod)
    #expect(FileKind(url: URL(fileURLWithPath: "/a/x.Rbm")) == .mod)
    #expect(FileKind(url: URL(fileURLWithPath: "/a/x.wav")) == nil)
    #expect(FileKind(url: URL(fileURLWithPath: "/a/rbs")) == nil)
}

@Test func prepareMakesBothFolders() throws {
    let f = try Fixture()
    for kind in FileKind.allCases {
        var dir: ObjCBool = false
        #expect(FileManager.default.fileExists(atPath: f.library.folder(kind).path, isDirectory: &dir))
        #expect(dir.boolValue)
    }
    // again: no error when they exist
    try f.library.prepare()
}

@Test func entriesListTheTopThenOneLevelOfSubfolders() throws {
    let f = try Fixture()
    let songs = f.library.folder(.song)
    try f.write("b.rbs", "1", in: songs)
    try f.write("A10.RBS", "1", in: songs)
    try f.write("A9.rbs", "1", in: songs)
    try f.write("notes.txt", "1", in: songs)
    try f.write(".hidden.rbs", "1", in: songs)
    try f.write("wrong.rbm", "1", in: songs)
    try f.write("peff/x.rbs", "1", in: songs)
    try f.write("peff/deeper/y.rbs", "1", in: songs)
    try f.write("Inbox/z.rbs", "1", in: songs)
    #expect(f.names(.song) == ["A9", "A10", "b", "peff/x"])
    #expect(f.names(.mod).isEmpty)
}

@Test func anEmptyLibraryHasNoEntries() throws {
    let f = try Fixture()
    #expect(f.library.entries(.song).isEmpty)
    #expect(f.library.entries(.mod).isEmpty)
}

@Test func importCopiesByKind() throws {
    let f = try Fixture()
    let song = try f.library.importFile(at: f.write("Track.RBS", "song"))
    #expect(song == f.library.folder(.song).appendingPathComponent("Track.RBS"))
    let mod = try f.library.importFile(at: f.write("Kit.rbm", "mod"))
    #expect(mod.deletingLastPathComponent().lastPathComponent == "Mods")
    #expect(try String(contentsOf: song, encoding: .utf8) == "song")
    #expect(f.names(.song) == ["Track"])
    #expect(f.names(.mod) == ["Kit"])
}

@Test func theSameFileImportedTwiceIsListedOnce() throws {
    let f = try Fixture()
    let source = try f.write("Track.rbs", "same")
    let first = try f.library.importFile(at: source)
    let second = try f.library.importFile(at: source)
    #expect(first == second)
    #expect(f.names(.song) == ["Track"])
}

@Test func anotherFileOfTheSameNameGetsANumber() throws {
    let f = try Fixture()
    _ = try f.library.importFile(at: f.write("Track.rbs", "one"))
    let other = f.elsewhere.appendingPathComponent("other", isDirectory: true)
    let two = try f.library.importFile(at: f.write("Track.rbs", "two", in: other))
    #expect(two.lastPathComponent == "Track 2.rbs")
    let third = f.elsewhere.appendingPathComponent("third", isDirectory: true)
    let three = try f.library.importFile(at: f.write("Track.rbs", "three", in: third))
    #expect(three.lastPathComponent == "Track 3.rbs")
    // "two" again is found under its number
    #expect(try f.library.importFile(at: other.appendingPathComponent("Track.rbs")) == two)
    #expect(f.names(.song) == ["Track", "Track 2", "Track 3"])
}

@Test func aFileAlreadyInTheLibraryIsReturnedAsIs() throws {
    let f = try Fixture()
    let inside = try f.write("Track.rbs", "x", in: f.library.folder(.song))
    #expect(try f.library.importFile(at: inside) == inside)
    let sub = try f.write("peff/y.rbs", "y", in: f.library.folder(.song))
    #expect(try f.library.importFile(at: sub) == sub)
    #expect(f.names(.song) == ["Track", "peff/y"])
}

@Test func aFileSentToTheAppLeavesNothingInTheInbox() throws {
    let f = try Fixture()
    let inbox = f.library.root.appendingPathComponent("Inbox", isDirectory: true)
    let sent = try f.write("Sent.rbs", "sent", in: inbox)
    let copy = try f.library.importFile(at: sent)
    #expect(copy.lastPathComponent == "Sent.rbs")
    #expect(!FileManager.default.fileExists(atPath: sent.path))
    // sent again, the same bytes: the library's file is reused and the inbox emptied
    let again = try f.write("Sent.rbs", "sent", in: inbox)
    #expect(try f.library.importFile(at: again) == copy)
    #expect(!FileManager.default.fileExists(atPath: again.path))
    #expect(f.names(.song) == ["Sent"])
}

@Test func otherFilesAreRefused() throws {
    let f = try Fixture()
    #expect(throws: ImportError.unsupported("mix.wav")) {
        try f.library.importFile(at: f.write("mix.wav", "x"))
    }
}

@Test func searchMatchesEveryWordInTheNameOrSectionIgnoringCaseAndAccents() {
    let e = LibraryEntry(
        url: URL(fileURLWithPath: "/l/Songs/AcidPack/Alloy Cowboy Resurrection.rbs"),
        section: "CaveysRebirthStuff › AcidPack")
    #expect(e.matches(""))
    #expect(e.matches("   "))
    #expect(e.matches("cowboy"))
    #expect(e.matches("ALLOY res"))
    #expect(e.matches("acidpack cowboy"))
    #expect(!e.matches("cowboy trance"))
    #expect(!e.matches("rbs"))  // the extension is not part of the name
    let accented = LibraryEntry(url: URL(fileURLWithPath: "/l/Songs/Café Électrique.rbs"), section: nil)
    #expect(accented.matches("cafe electrique"))
}

// MARK: - Save As names

@Test func saveTargetNames() throws {
    let f = try Fixture()
    let songs = f.library.folder(.song)
    func name(_ typed: String) -> String? { f.library.saveTarget(for: typed)?.url.lastPathComponent }
    #expect(name("Night Ride") == "Night Ride.rbs")
    #expect(name("  Night Ride \n") == "Night Ride.rbs")
    #expect(name("") == nil)
    #expect(name("   ") == nil)
    #expect(name(" .rbs ") == nil)
    #expect(name("..") == nil)
    #expect(name("a/b:c") == "a-b-c.rbs")
    #expect(name("Track.rbs") == "Track.rbs")
    #expect(name("Track.RBS") == "Track.rbs")
    #expect(name("Track.rbm") == "Track.rbm.rbs")
    let t = try #require(f.library.saveTarget(for: "Night Ride"))
    #expect(t.url.deletingLastPathComponent().standardizedFileURL == songs.standardizedFileURL)
    #expect(!t.exists)
    try f.write("Night Ride.rbs", "x", in: songs)
    #expect(f.library.saveTarget(for: "Night Ride")?.exists == true)
    // the same name in another case is that file, under its own name
    let other = try #require(f.library.saveTarget(for: "night ride.RBS"))
    #expect(other.exists && other.url.lastPathComponent == "Night Ride.rbs")
    // a song of that name in a subfolder is not the target
    try f.write("Deep.rbs", "x", in: songs.appendingPathComponent("Pack"))
    #expect(f.library.saveTarget(for: "Deep")?.exists == false)
}

// MARK: - The recovery slot

@Test func recoveryOfASongWithAFile() throws {
    let f = try Fixture()
    let slot = RecoverySlot(library: f.library)
    #expect(slot.read() == nil && slot.isEmpty)
    let song = try f.write("x.rbs", "song", in: f.library.folder(.song).appendingPathComponent("Pack"))
    try slot.record(original: song)
    try Data("copy".utf8).write(to: slot.copy)
    let r = try #require(slot.read())
    #expect(r.copy == slot.copy)
    #expect(r.original?.resolvingSymlinksInPath() == song.resolvingSymlinksInPath())
    let json = try String(contentsOf: slot.folder.appendingPathComponent("song.json"), encoding: .utf8)
    #expect(json.contains("Songs\\/Pack\\/x.rbs") || json.contains("Songs/Pack/x.rbs"))
    // the original gone: restored with no file
    try FileManager.default.removeItem(at: song)
    #expect(try #require(slot.read()).original == nil)
    slot.drop()
    #expect(slot.read() == nil && slot.isEmpty)
}

@Test func recoveryOfASongWithNoFile() throws {
    let f = try Fixture()
    let slot = RecoverySlot(library: f.library)
    try slot.record(original: nil)
    // no copy yet: nothing to restore
    #expect(slot.read() == nil)
    #expect(!slot.isEmpty)
    try Data("copy".utf8).write(to: slot.copy)
    #expect(slot.read() == Recovery(copy: slot.copy, original: nil))
}

@Test func recoveryRefusesAnOriginalOutsideTheLibrary() throws {
    let f = try Fixture()
    let slot = RecoverySlot(library: f.library)
    let outside = try f.write("y.rbs", "song")
    #expect(throws: RecoveryError.outsideLibrary("y.rbs")) { try slot.record(original: outside) }
    #expect(slot.isEmpty)
}

@Test func theLibraryNeverListsTheRecoveryFolder() throws {
    let f = try Fixture()
    let slot = RecoverySlot(library: f.library)
    try f.write("a.rbs", "1", in: f.library.folder(.song))
    try slot.record(original: nil)
    try Data("copy".utf8).write(to: slot.copy)
    // even a slot put under Songs by mistake stays hidden
    try f.write("song.rbs", "x", in: f.library.folder(.song).appendingPathComponent(".Recovery"))
    #expect(f.names(.song) == ["a"])
    #expect(f.names(.mod) == [])
}
