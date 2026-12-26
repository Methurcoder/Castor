import CastorCore
import PetRuntime
import SwiftUI

/// Settings › Updates: the version of Castor, and the optional parts.
struct UpdateSettingsPane: View {
    let language: SettingsDisplayLanguage
    @State private var center = SetupCenter.shared
    @State private var asksForUpdate = false
    @State private var showsHistory = false

    private var texts: SetupTexts { SetupTexts(language) }

    /// The speech helper usually travels inside Castor and then needs no row;
    /// 3D depth has not been published.
    private var parts: [DesktopHelperComponent] {
        var parts: [DesktopHelperComponent] = [.seeThrough, .feelings]
        if Bundle.main.url(forResource: "CastorNeuralTTS", withExtension: "app") == nil { parts.append(.neuralTTS) }
        if center.installedVersion(.depth) != nil { parts.append(.depth) }
        return parts
    }

    var body: some View {
        Form {
            Section("Castor") {
                appRow
                if let work = center.work, work.component == nil { SetupProgressRow(texts: texts, work: work) }
                if let outcome = center.outcome, outcome.component == nil { SetupOutcomeRow(texts: texts, outcome: outcome) }
                Button(texts.T("更新履歴を見る…", "Release history…")) { showsHistory = true }.buttonStyle(.link)
            }
            Section {
                ForEach(parts, id: \.rawValue) { SetupPartRow(texts: texts, component: $0) }
            } header: {
                Text(texts.T("追加できるもの", "Optional parts"))
            } footer: {
                Text(texts.T("入れなくてもCastorは使えます。ボタンを押すまで、何もダウンロードしません。",
                             "Castor works without them. Nothing is downloaded until you press a button."))
            }
        }
        .formStyle(.grouped)
        .frame(height: 470)
        .task { if center.check == .unknown { await center.checkForUpdate() } }
        .sheet(isPresented: $showsHistory) { ReleaseHistorySheet(texts: texts) }
        .confirmationDialog(texts.updateTitle(InAppSetup.displayName(center.newerVersion?.tag ?? "")), isPresented: $asksForUpdate) {
            Button(texts.T("アップデートして開き直す", "Update and Reopen")) { center.start(.install, nil) }
            Button(texts.T("キャンセル", "Cancel"), role: .cancel) {}
        } message: {
            Text(texts.updateDetail(center.newerVersion?.bytes))
        }
    }

    private var appRow: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(texts.T("バージョン \(InAppSetup.displayName(SetupCenter.appVersion))", "Version \(InAppSetup.displayName(SetupCenter.appVersion))"))
                Text(appStatus).font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            if center.newerVersion != nil {
                Button(texts.T("アップデート…", "Update…")) { asksForUpdate = true }
                    .buttonStyle(.borderedProminent)
                    .disabled(center.work != nil)
            } else {
                Button(texts.T("アップデートを確認", "Check for Updates")) { Task { await center.checkForUpdate() } }
                    .disabled(center.check == .checking || center.work != nil)
            }
        }
    }
    private var appStatus: String {
        if let newer = center.newerVersion.map({ InAppSetup.displayName($0.tag) }) { return texts.T("新しい版 \(newer) があります", "\(newer) is available") }
        switch center.check {
        case .unknown, .checking: return texts.T("確認しています…", "Checking…")
        case .failed: return texts.T("確認できませんでした。インターネット接続を確認してください。", "Could not check. Look at your internet connection.")
        case .latest: return texts.T("最新の版です", "This is the latest version")
        }
    }
}

/// One optional part: what it does, and a button that asks before downloading.
private struct SetupPartRow: View {
    let texts: SetupTexts
    let component: DesktopHelperComponent
    @State private var center = SetupCenter.shared
    @State private var asksToInstall = false
    @State private var asksToRemove = false

    var body: some View {
        let version = center.installedVersion(component)
        let usable = center.isUsable(component)
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .top, spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 7) {
                        Text(texts.name(component))
                        if component == .seeThrough || component == .depth {
                            Text("BETA")
                                .font(.caption2.monospaced().weight(.bold)).foregroundStyle(.orange)
                                .padding(.horizontal, 6).padding(.vertical, 2)
                                .background(.orange.opacity(0.12), in: Capsule())
                        }
                    }
                    Text(texts.about(component)).font(.caption).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    if usable {
                        Label(version.map { texts.T("入っています（\($0)）", "Installed (\($0))") }
                                ?? texts.T("入っています（手動で置いたもの）", "Installed (placed by hand)"),
                              systemImage: "checkmark.circle.fill")
                            .font(.caption).foregroundStyle(.green)
                    }
                }
                Spacer(minLength: 0)
                if !usable {
                    Button(texts.T("ダウンロード…", "Download…")) { asksToInstall = true }.disabled(center.work != nil)
                } else if version != nil {
                    Menu {
                        Button(texts.T("入れ直す…", "Reinstall…")) { asksToInstall = true }
                        Button(texts.T("削除…", "Remove…"), role: .destructive) { asksToRemove = true }
                    } label: { Image(systemName: "ellipsis.circle") }
                        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
                        .accessibilityLabel(texts.T("\(texts.name(component))の操作", "Actions for \(texts.name(component))"))
                        .disabled(center.work != nil)
                }
            }
            if let work = center.work, work.component == component { SetupProgressRow(texts: texts, work: work) }
            // An installed part already says so above.
            if let outcome = center.outcome, outcome.component == component, !usable || outcome.status.phase == .failed {
                SetupOutcomeRow(texts: texts, outcome: outcome)
            }
        }
        .confirmationDialog(texts.installTitle(component), isPresented: $asksToInstall) {
            Button(texts.T("ダウンロード", "Download")) { center.start(version == nil ? .install : .repair, component) }
            Button(texts.T("キャンセル", "Cancel"), role: .cancel) {}
        } message: { Text(texts.installDetail(component)) }
        .confirmationDialog(texts.removeTitle(component), isPresented: $asksToRemove) {
            Button(texts.T("削除", "Remove"), role: .destructive) { center.start(.remove, component) }
            Button(texts.T("キャンセル", "Cancel"), role: .cancel) {}
        } message: { Text(texts.removeDetail(component)) }
    }
}

/// Published versions, newest first, with their notes.
private struct ReleaseHistorySheet: View {
    let texts: SetupTexts
    @Environment(\.dismiss) private var dismiss
    @State private var releases: [DesktopReleaseNote]?
    @State private var failed = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(texts.T("更新履歴", "Release History")).font(.title2.bold())
            if let releases {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 14) {
                        ForEach(releases, id: \.tag_name) { release in
                            VStack(alignment: .leading, spacing: 6) {
                                HStack(alignment: .firstTextBaseline) {
                                    Text(release.title).font(.headline)
                                    Text(release.day).font(.caption).foregroundStyle(.secondary)
                                }
                                Text(Self.notes(release.body ?? "")).font(.callout).textSelection(.enabled)
                            }
                            .padding(12).frame(maxWidth: .infinity, alignment: .leading)
                            .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
                        }
                    }
                }
            } else if failed {
                Text(texts.T("読み込めませんでした。インターネット接続を確認してください。", "Could not load it. Check your internet connection."))
                    .foregroundStyle(.secondary).frame(maxHeight: .infinity, alignment: .top)
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            HStack { Spacer(); Button(texts.T("閉じる", "Close")) { dismiss() }.keyboardShortcut(.defaultAction) }
        }
        .padding(20).frame(width: 540, height: 480)
        .task { do { releases = try await DesktopInstaller.releaseNotes() } catch { failed = true } }
    }

    /// Markdown notes with inline styling; headings and bullets stay as lines.
    private static func notes(_ markdown: String) -> AttributedString {
        let lines = markdown.components(separatedBy: .newlines).map { line -> String in
            let text = String(line.drop { $0 == "#" })
            return (text.hasPrefix("- ") || text.hasPrefix("* ") ? "・" + text.dropFirst(2) : text).trimmingCharacters(in: .whitespaces)
        }
        let joined = lines.joined(separator: "\n")
        return (try? AttributedString(markdown: joined, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(joined)
    }
}
