import Foundation

/// What a library file is, by its extension in any case (`.rbs`, `.RBS`, `.rbm`, `.RBM`).
public enum FileKind: String, CaseIterable, Sendable {
    case song
    case mod

    /// The kind of the file at `url`, or nil for any other file.
    public init?(url: URL) {
        switch url.pathExtension.lowercased() {
        case "rbs": self = .song
        case "rbm": self = .mod
        default: return nil
        }
    }

    /// The library's folder for this kind.
    public var folderName: String {
        switch self {
        case .song: "Songs"
        case .mod: "Mods"
        }
    }
}

/// A file of the library.
public struct LibraryEntry: Identifiable, Hashable, Sendable {
    public let url: URL
    /// The subfolder it is in (one level below the kind's folder), nil at the top.
    public let section: String?

    public var id: URL { url }
    /// The file name without its extension.
    public var name: String { url.deletingPathExtension().lastPathComponent }
}

public enum ImportError: Error, Equatable, CustomStringConvertible {
    /// Not a song or a mod by its extension.
    case unsupported(String)

    public var description: String {
        switch self {
        case .unsupported(let name):
            "\(name) is not a song (.rbs) or a mod (.rbm)."
        }
    }
}

/// The songs and mods the app knows: `Songs/` and `Mods/` under `root` (the app's Documents
/// folder, which the Files app and Finder show). The folders are read again each time: there
/// is no database.
public struct Library: Sendable {
    public let root: URL

    public init(root: URL) {
        self.root = root
    }

    public func folder(_ kind: FileKind) -> URL {
        root.appendingPathComponent(kind.folderName, isDirectory: true)
    }

    /// Makes the two folders if they are missing.
    public func prepare() throws {
        for kind in FileKind.allCases {
            try FileManager.default.createDirectory(
                at: folder(kind), withIntermediateDirectories: true)
        }
    }

    /// The files of `kind` in its folder and in its subfolders one level down, the top first,
    /// then by subfolder; by name within each, as the Files app sorts. Hidden files, files of
    /// another kind and the system's `Inbox` folder are left out.
    public func entries(_ kind: FileKind) -> [LibraryEntry] {
        let top = folder(kind)
        var found = files(of: kind, in: top).map { LibraryEntry(url: $0, section: nil) }
        let subfolders = children(of: top).filter { isDirectory($0) && $0.lastPathComponent != "Inbox" }
        for dir in subfolders.sorted(by: byName) {
            found += files(of: kind, in: dir).map {
                LibraryEntry(url: $0, section: dir.lastPathComponent)
            }
        }
        return found
    }

    /// Copies the song or mod at `source` into its folder and returns the copy.
    /// A file already in the library is returned as it is; a file of the same name and the same
    /// bytes is reused; another file of the same name gets the next free "Name 2", "Name 3"...
    /// A security-scoped `source` (the file picker's, a file opened in place) is accessed for
    /// the copy only. A file the system left in the `Inbox` folder (a file sent to the app) is
    /// moved rather than copied, so nothing stays behind there.
    public func importFile(at source: URL) throws -> URL {
        guard let kind = FileKind(url: source) else {
            throw ImportError.unsupported(source.lastPathComponent)
        }
        let scoped = source.startAccessingSecurityScopedResource()
        defer { if scoped { source.stopAccessingSecurityScopedResource() } }

        let dir = folder(kind)
        let inbox = root.appendingPathComponent("Inbox", isDirectory: true)
        let fromInbox = source.resolvingSymlinksInPath().path
            .hasPrefix(inbox.resolvingSymlinksInPath().path + "/")
        if source.resolvingSymlinksInPath().path
            .hasPrefix(dir.resolvingSymlinksInPath().path + "/")
        {
            return source
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        if fromInbox { return try place(source, in: dir, moving: true) }
        // a file of a file provider (iCloud Drive, another app's folder) is read through a
        // coordinated read, which makes the provider bring it down first if it is not local
        var coordinationError: NSError?
        var result: Result<URL, Error> = .failure(CocoaError(.fileReadUnknown))
        NSFileCoordinator().coordinate(
            readingItemAt: source, options: .withoutChanges, error: &coordinationError
        ) { readable in
            result = Result { try place(readable, in: dir, moving: false) }
        }
        if let coordinationError { throw coordinationError }
        return try result.get()
    }

    /// Puts `source` into `dir` under its name, or reuses a file there with the same bytes, or
    /// takes the next free numbered name; moves rather than copies when `moving`.
    private func place(_ source: URL, in dir: URL, moving: Bool) throws -> URL {
        let base = source.deletingPathExtension().lastPathComponent
        let ext = source.pathExtension
        var n = 1
        while true {
            let name = n == 1 ? base : "\(base) \(n)"
            let target = dir.appendingPathComponent(name).appendingPathExtension(ext)
            if !FileManager.default.fileExists(atPath: target.path) {
                if moving {
                    try FileManager.default.moveItem(at: source, to: target)
                } else {
                    try FileManager.default.copyItem(at: source, to: target)
                }
                return target
            }
            if FileManager.default.contentsEqual(atPath: target.path, andPath: source.path) {
                if moving { try? FileManager.default.removeItem(at: source) }
                return target
            }
            n += 1
        }
    }

    private func children(of dir: URL) -> [URL] {
        (try? FileManager.default.contentsOfDirectory(
            at: dir, includingPropertiesForKeys: [.isDirectoryKey],
            options: [.skipsHiddenFiles])) ?? []
    }

    private func files(of kind: FileKind, in dir: URL) -> [URL] {
        children(of: dir).filter { !isDirectory($0) && FileKind(url: $0) == kind }
            .sorted(by: byName)
    }

    private func isDirectory(_ url: URL) -> Bool {
        (try? url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true
    }

    /// By name without the extension ("Track" before "Track 2"), then by the whole name.
    private func byName(_ a: URL, _ b: URL) -> Bool {
        let (x, y) = (a.deletingPathExtension().lastPathComponent,
                      b.deletingPathExtension().lastPathComponent)
        switch x.localizedStandardCompare(y) {
        case .orderedAscending: return true
        case .orderedDescending: return false
        case .orderedSame:
            return a.lastPathComponent.localizedStandardCompare(b.lastPathComponent)
                == .orderedAscending
        }
    }
}

extension LibraryEntry {
    /// Whether this entry matches what was typed in the library's search field: every word of
    /// `query` appears in the name or the section, ignoring case and accents. An empty query
    /// matches everything.
    public func matches(_ query: String) -> Bool {
        let words = query.split(whereSeparator: \.isWhitespace)
        if words.isEmpty { return true }
        let text = name + " " + (section ?? "")
        return words.allSatisfy {
            text.range(of: $0, options: [.caseInsensitive, .diacriticInsensitive]) != nil
        }
    }
}

/// Where Save As writes a song.
public struct SaveTarget: Equatable, Sendable {
    /// `Songs/<name>.rbs` at the top of the songs folder.
    public let url: URL
    /// Whether a file is there already: the app asks before replacing it.
    public let exists: Bool
}

extension Library {
    /// The file Save As writes for the typed `name`: spaces around it are trimmed, `/` and `:`
    /// (which a file name cannot hold) become `-`, and `.rbs` is added unless the name ends in
    /// it in any case. Nil for a name that is empty once trimmed.
    public func saveTarget(for name: String) -> SaveTarget? {
        var base = name.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: "/", with: "-")
            .replacingOccurrences(of: ":", with: "-")
        if base.lowercased().hasSuffix(".rbs") { base = String(base.dropLast(4)) }
        base = base.trimmingCharacters(in: .whitespacesAndNewlines)
        // a name of dots only ("." or "..") is no file name
        if base.isEmpty || base.allSatisfy({ $0 == "." }) { return nil }
        let dir = folder(.song)
        let wanted = base + ".rbs"
        // a file there of the same name in another case is that file (the iPad's file system
        // ignores case): the target keeps its name
        if let there = files(of: .song, in: dir).first(where: {
            $0.lastPathComponent.compare(wanted, options: .caseInsensitive) == .orderedSame
        }) {
            return SaveTarget(url: dir.appendingPathComponent(there.lastPathComponent), exists: true)
        }
        let url = dir.appendingPathComponent(wanted)
        return SaveTarget(url: url, exists: FileManager.default.fileExists(atPath: url.path))
    }
}

public enum RecoveryError: Error, Equatable {
    /// The song's file is not in the library: the slot records paths relative to its root.
    case outsideLibrary(String)
}

/// What the recovery slot holds: the copy of the changed song and the file it belongs to.
public struct Recovery: Equatable, Sendable {
    /// The copy's bytes (`.Recovery/song.rbs`).
    public let copy: URL
    /// The song's own file, or nil when it had none or that file is gone.
    public let original: URL?
}

/// The recovery copy's one slot: `.Recovery/song.rbs`, the
/// changed song, and `.Recovery/song.json`, the file it belongs to relative to the library's
/// root. The folder is hidden, so neither the Files app nor the library lists it.
public struct RecoverySlot: Sendable {
    public let library: Library

    public init(library: Library) {
        self.library = library
    }

    public var folder: URL { library.root.appendingPathComponent(".Recovery", isDirectory: true) }
    /// Where the app writes the song's copy (`orb_app_write_copy`), after `prepare`.
    public var copy: URL { folder.appendingPathComponent("song.rbs") }
    private var info: URL { folder.appendingPathComponent("song.json") }

    private struct Info: Codable {
        let original: String?
    }

    /// Makes the folder for a copy.
    public func prepare() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    /// Records the file the copy belongs to (nil: none). An original outside the library is
    /// refused.
    public func record(original: URL?) throws {
        var relative: String?
        if let original {
            let root = library.root.resolvingSymlinksInPath().standardizedFileURL.path + "/"
            let path = original.resolvingSymlinksInPath().standardizedFileURL.path
            guard path.hasPrefix(root) else {
                throw RecoveryError.outsideLibrary(original.lastPathComponent)
            }
            relative = String(path.dropFirst(root.count))
        }
        try prepare()
        let data = try JSONEncoder().encode(Info(original: relative))
        try data.write(to: info, options: .atomic)
    }

    /// The slot's copy and its original, or nil when there is no complete slot (no copy, or no
    /// record of its original). An original that no longer exists reads as nil.
    public func read() -> Recovery? {
        guard FileManager.default.fileExists(atPath: copy.path),
            let data = try? Data(contentsOf: info),
            let decoded = try? JSONDecoder().decode(Info.self, from: data)
        else { return nil }
        let original = decoded.original
            .map { library.root.appendingPathComponent($0) }
            .flatMap { FileManager.default.fileExists(atPath: $0.path) ? $0 : nil }
        return Recovery(copy: copy, original: original)
    }

    /// Whether anything is in the slot (a complete slot or a part of one).
    public var isEmpty: Bool { !FileManager.default.fileExists(atPath: folder.path) }

    /// Empties the slot.
    public func drop() {
        try? FileManager.default.removeItem(at: folder)
    }
}
