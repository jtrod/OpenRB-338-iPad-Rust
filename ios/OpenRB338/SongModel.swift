import Observation
import OrbIOS
import OrbLibrary
import SwiftUI
import os

/// The song's state for the screens and the one gate for replacing it: New, opening a song from the library, by Import… or sent from another app all
/// go through `replace`, which asks Save / Don't Save / Cancel when the song has unsaved
/// changes. Also Save, Save As… and the recovery copy. Main thread only.
@Observable
final class SongModel {
    /// Whether the song has unsaved changes, its name and whether it has a file, as the Rust
    /// side last said (`refresh`, on the audio host's tick and after every action here).
    private(set) var modified = false
    private(set) var name = "Untitled"
    private(set) var hasFile = false

    /// The prompt that is up, if any. One at a time, shown by one alert: SwiftUI drops a second
    /// alert presented while the first is going away.
    enum Prompt: Equatable {
        /// Save / Don't Save / Cancel.
        case question
        /// Save As…'s name.
        case name
        /// Replace the file that has the name typed?
        case replace(SaveTarget)
    }
    private(set) var prompt: Prompt?
    /// What is typed in the name prompt.
    var nameDraft = ""
    /// The last name typed was empty: the prompt says so.
    private(set) var nameRefused = false
    /// When the last prompt closed: the next waits until it has gone (`follow`).
    private var closedAt = Date.distantPast

    let library: Library
    /// Called after Save As wrote a new file, so the library's lists show it.
    var onSaved: (() -> Void)?

    /// What runs once the song may be replaced: set by `replace` while the question, the name
    /// prompt or the Replace question is up; dropped by Cancel at any of them.
    private var pending: (() -> Void)?
    private let app: OpaquePointer
    private let slot: RecoverySlot
    private let log = Logger(subsystem: "local.openrb338.ipad", category: "song")

    /// Restores the recovery copy if iPadOS ended the app with unsaved changes;
    /// call after the mods folder is set, so the song finds its mod.
    init(app: OpaquePointer, library: Library) {
        self.app = app
        self.library = library
        slot = RecoverySlot(library: library)
        restore()
        refresh()
    }

    /// Reads the song's state from the Rust side; changes only what changed.
    func refresh() {
        let m = orb_app_is_modified(app)
        if m != modified { modified = m }
        let n = songName()
        if n != name { name = n }
        let f = orb_app_has_file(app)
        if f != hasFile { hasFile = f }
    }

    // MARK: - Replacing the song

    /// Runs `action`, which replaces the song, at once when the song has no unsaved changes;
    /// otherwise asks first.
    func replace(_ action: @escaping () -> Void) {
        // one at a time: a second replace (a song sent while the question is up) does not take
        // the waiting one's place; a sent song is already in the library
        if prompt != nil || pending != nil {
            log.info("replace refused: a prompt is up")
            orb_app_report(app, "Finish the open question first; the song is in the library.")
            return
        }
        refresh()
        if !modified {
            run(action)
            return
        }
        pending = action
        follow(with: .question)
    }

    /// The question's Save: saves (with Save As… for a song with no file), then replaces.
    func answerSave() {
        close()
        save()
    }

    /// The question's Don't Save: the changes and their recovery copy are dropped.
    func answerDontSave() {
        close()
        slot.drop()
        if let p = pending { run(p) }
    }

    /// Cancel, at the question, the name prompt or the Replace question: nothing is replaced
    /// and the song keeps its changes.
    func cancel() {
        close()
        pending = nil
    }

    private func run(_ action: () -> Void) {
        pending = nil
        action()
        refresh()
        // a song that was replaced has nothing to recover; a failed open leaves it changed
        if !modified { slot.drop() }
    }

    /// New: the song the app starts with.
    func newSong() {
        replace {
            self.log.info("new song")
            orb_app_new_song(self.app)
        }
    }

    // MARK: - Save and Save As

    /// Save: to the song's file, or Save As… for a song with none. A failure says why in the
    /// panel's message box, and the song keeps its changes and nothing is replaced.
    func save() {
        refresh()
        guard hasFile else {
            saveAs()
            return
        }
        let ok = orb_app_save(app)
        log.info("save \(self.name, privacy: .public): \(ok)")
        saved(ok)
    }

    /// Save As…: asks for a name, prefilled with the song's name.
    func saveAs() {
        refresh()
        nameDraft = hasFile ? (name as NSString).deletingPathExtension : ""
        nameRefused = false
        follow(with: .name)
    }

    /// The name prompt's Save: an empty name asks again; a name in use asks whether to replace
    /// that file; any other is written.
    func confirmName() {
        close()
        guard let target = library.saveTarget(for: nameDraft) else {
            nameRefused = true
            follow(with: .name)
            return
        }
        if target.exists {
            follow(with: .replace(target))
        } else {
            write(to: target.url)
        }
    }

    /// Shows `next`, at once when no prompt is up, else once the one going away has gone: an
    /// alert presented while another is being dismissed shows stale or not at all.
    private func follow(with next: Prompt) {
        if prompt != nil { close() }
        let wait = 0.5 - Date().timeIntervalSince(closedAt)
        if wait <= 0 {
            prompt = next
        } else {
            DispatchQueue.main.asyncAfter(deadline: .now() + wait) { self.prompt = next }
        }
    }

    /// Takes the prompt down.
    private func close() {
        prompt = nil
        closedAt = Date()
    }

    /// The Replace question's Replace.
    func confirmReplace() {
        guard case .replace(let target) = prompt else { return }
        close()
        write(to: target.url)
    }

    private func write(to url: URL) {
        let ok = orb_app_save_to(app, url.path)
        log.info("save as \(url.lastPathComponent, privacy: .public): \(ok)")
        if ok { onSaved?() }
        saved(ok)
    }

    private func saved(_ ok: Bool) {
        refresh()
        if ok {
            slot.drop()
            if let p = pending { run(p) }
        } else {
            pending = nil
        }
    }

    // MARK: - The recovery copy

    /// The app went to the background: a song with unsaved changes is copied into the slot,
    /// with the file it belongs to; with none, the slot is emptied.
    func enterBackground() {
        refresh()
        guard modified else {
            log.info("background with no unsaved changes: no recovery copy")
            slot.drop()
            return
        }
        let start = Date()
        do {
            try slot.prepare()
            guard orb_app_write_copy(app, slot.copy.path) else {
                slot.drop()
                return
            }
            let original = songPath()
            do {
                try slot.record(original: original)
            } catch {
                // a song from outside the library: restored with no file
                try slot.record(original: nil)
            }
        } catch {
            log.error("recovery copy: \(error.localizedDescription, privacy: .public)")
            slot.drop()
            return
        }
        let ms = Date().timeIntervalSince(start) * 1000
        log.info("recovery copy of \(self.name, privacy: .public) written in \(ms, format: .fixed(precision: 1)) ms")
    }

    /// At launch: the song in the slot, if any, is opened as the changed song it was.
    private func restore() {
        if slot.isEmpty { return }
        guard let r = slot.read() else {
            slot.drop()
            return
        }
        let ok = orb_app_restore(app, r.copy.path, r.original?.path)
        log.info("restore \(r.original?.lastPathComponent ?? "Untitled", privacy: .public): \(ok)")
        if ok {
            orb_app_report(app, "Restored unsaved changes to \(r.original?.lastPathComponent ?? "Untitled").")
        } else {
            // the copy could not be read: the Rust side said so
            slot.drop()
        }
    }

    // MARK: - Strings from the Rust side

    private func songName() -> String {
        var buf = [CChar](repeating: 0, count: 512)
        _ = orb_app_song_name(app, &buf, buf.count)
        return String(cString: buf)
    }

    private func songPath() -> URL? {
        let n = orb_app_song_path(app, nil, 0)
        if n == 0 { return nil }
        var buf = [CChar](repeating: 0, count: n + 1)
        _ = orb_app_song_path(app, &buf, buf.count)
        return URL(fileURLWithPath: String(cString: buf))
    }
}

/// The Song menu in the left desk margin, under Library: New, Save, Save As…, with
/// the song's name as its header and a dot while it has unsaved changes.
struct SongMenu: View {
    var model: SongModel

    var body: some View {
        Menu {
            Section(model.name + (model.modified ? " (not saved)" : "")) {
                Button("New", systemImage: "doc.badge.plus") { model.newSong() }
                Button("Save", systemImage: "square.and.arrow.down") { model.save() }
                Button("Save As…", systemImage: "square.and.arrow.down.on.square") {
                    model.saveAs()
                }
            }
        } label: {
            VStack(spacing: 2) {
                Image(systemName: "doc.text")
                    .font(.system(size: 22))
                    .overlay(alignment: .topTrailing) {
                        if model.modified {
                            Circle()
                                .fill(.orange)
                                .frame(width: 9, height: 9)
                                .offset(x: 5, y: -3)
                                .accessibilityIdentifier("song-modified")
                        }
                    }
                Text("Song")
                    .font(.system(size: 10))
            }
            .foregroundStyle(.white)
            .frame(minWidth: 44, minHeight: 44)
        }
        .accessibilityIdentifier("song-menu")
        .accessibilityValue(model.modified ? "unsaved changes" : "saved")
    }
}

/// The song's prompts: Save / Don't Save / Cancel, Save As…'s name, Replace; one alert for
/// the three. Attached to the panel and to the library sheet, `active` on the one in front, so
/// a prompt while the sheet is up shows over it.
struct SongPrompts: ViewModifier {
    @Bindable var model: SongModel
    let active: Bool

    func body(content: Content) -> some View {
        content.alert(
            title,
            isPresented: Binding(
                get: { active && model.prompt != nil },
                // the buttons clear the prompt: Replace reads it after the alert closes
                set: { _ in }
            )
        ) {
            switch model.prompt {
            case .question:
                Button("Save") { model.answerSave() }
                Button("Don't Save", role: .destructive) { model.answerDontSave() }
                Button("Cancel", role: .cancel) { model.cancel() }
            case .name:
                TextField("Song name", text: $model.nameDraft)
                    .autocorrectionDisabled()
                Button("Cancel", role: .cancel) { model.cancel() }
                Button("Save") { model.confirmName() }
            case .replace:
                Button("Replace", role: .destructive) { model.confirmReplace() }
                Button("Cancel", role: .cancel) { model.cancel() }
            case nil:
                Button("OK") {}
            }
        } message: {
            switch model.prompt {
            case .question:
                Text("Your changes are lost if you don't save them.")
            case .name:
                Text(
                    model.nameRefused
                        ? "A song needs a name."
                        : "The song is saved in the library's Songs."
                )
            case .replace:
                Text("A song with that name is already in the library. Replacing it overwrites it.")
            case nil:
                Text("")
            }
        }
    }

    private var title: String {
        switch model.prompt {
        case .question: "Save changes to \(model.name)?"
        case .name: "Save As"
        case .replace(let t): "Replace \(t.url.lastPathComponent)?"
        case nil: ""
        }
    }
}
