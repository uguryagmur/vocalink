// Transcribes one WAV file with Apple's on-device dictation (macOS 26 or later).
// usage: apple-dictation FILE.wav LOCALE [NAME...]   — prints the text.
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
        let args = CommandLine.arguments
        guard args.count >= 3 else { throw Problem(description: "usage: apple-dictation FILE LOCALE [NAME...]") }
        let wanted = Locale(identifier: args[2])
        guard let locale = await DictationTranscriber.supportedLocale(equivalentTo: wanted) else {
            throw Problem(description: "Apple dictation does not support \(args[2]) on this Mac")
        }
        let preset = DictationTranscriber.Preset.longDictation
        let transcriber = DictationTranscriber(
            locale: locale,
            contentHints: preset.contentHints,
            transcriptionOptions: preset.transcriptionOptions.union([.punctuation]),
            reportingOptions: preset.reportingOptions,
            attributeOptions: preset.attributeOptions
        )
        // Downloads Apple's language data the first time; free and kept by the system.
        if let request = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            try await request.downloadAndInstall()
        }
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        let names = Array(args.dropFirst(3))
        if !names.isEmpty {
            let context = AnalysisContext()
            context.contextualStrings[.general] = names
            try await analyzer.setContext(context)
        }

        async let text: String = transcriber.results.reduce(into: "") { text, result in
            if result.isFinal { text += String(result.text.characters) }
        }
        let file = try AVAudioFile(forReading: URL(fileURLWithPath: args[1]))
        if let last = try await analyzer.analyzeSequence(from: file) {
            try await analyzer.finalizeAndFinish(through: last)
        } else {
            await analyzer.cancelAndFinishNow()
        }
        print(try await text)
    }
}
