// Transcribes one WAV file with Apple's on-device dictation (macOS 26 or later).
// usage: apple-dictation [--download] FILE.wav LOCALE   — prints the text.
// Names to listen for come on stdin, one a line: others can read a command line.
// Without --download it never fetches anything: it exits with 3 when Apple's
// language data is missing, and the app asks the user.
import AVFoundation
import Speech

struct Problem: Error, CustomStringConvertible {
    let description: String
}

@main
struct AppleDictation {
    static func main() async {
        do {
            try await run()
        } catch {
            FileHandle.standardError.write(Data("\(error)\n".utf8))
            exit(1)
        }
    }

    static func run() async throws {
        var args = Array(CommandLine.arguments.dropFirst())
        let download = args.first == "--download"
        if download { args.removeFirst() }
        guard args.count >= 2 else { throw Problem(description: "usage: apple-dictation [--download] FILE LOCALE") }
        let wanted = Locale(identifier: args[1])
        guard let locale = await DictationTranscriber.supportedLocale(equivalentTo: wanted) else {
            throw Problem(description: "Apple dictation does not support \(args[1]) on this Mac")
        }
        let preset = DictationTranscriber.Preset.longDictation
        let transcriber = DictationTranscriber(
            locale: locale,
            contentHints: preset.contentHints,
            transcriptionOptions: preset.transcriptionOptions.union([.punctuation]),
            reportingOptions: preset.reportingOptions,
            attributeOptions: preset.attributeOptions
        )
        // Apple's language data, needed once; free and kept by the system.
        if let request = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            guard download else { exit(3) }
            try await request.downloadAndInstall()
        }
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        var names: [String] = []
        while let name = readLine() { names.append(name) }
        if !names.isEmpty {
            let context = AnalysisContext()
            context.contextualStrings[.general] = names
            try await analyzer.setContext(context)
        }

        async let text: String = transcriber.results.reduce(into: "") { text, result in
            if result.isFinal { text += String(result.text.characters) }
        }
        let file = try AVAudioFile(forReading: URL(fileURLWithPath: args[0]))
        if let last = try await analyzer.analyzeSequence(from: file) {
            try await analyzer.finalizeAndFinish(through: last)
        } else {
            await analyzer.cancelAndFinishNow()
        }
        print(try await text)
    }
}
