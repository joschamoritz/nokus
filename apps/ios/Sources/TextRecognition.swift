import os
import UIKit
import Vision

/// Texterkennung aus Screenshots (Namenslisten aus WebUntis, SchILD, Noten42 …).
/// Läuft vollständig auf dem Gerät (Vision), kein Bild verlässt das iPad.
enum TextRecognition {
    struct Failed: LocalizedError {
        var errorDescription: String? { "Im Bild wurde kein Text erkannt." }
    }

    /// Erkennt Text und setzt ihn zeilenweise zusammen. Spalten einer Tabelle
    /// (z. B. „Nachname | Vorname“) werden zu einer Zeile verbunden, getrennt durch Tabulatoren.
    static func lines(in image: UIImage) async throws -> [String] {
        group(try await items(in: image))
    }

    /// Erkannte Textstücke mit Lage für den Stundenplan-Import: relativ zum Bild (0…1),
    /// Ursprung oben links (Vision zählt von unten).
    static func boxes(in image: UIImage) async throws -> [TextBoxInput] {
        try await items(in: image).map { i in
            TextBoxInput(text: i.text, x: Double(i.box.minX), y: Double(1 - i.box.maxY),
                         w: Double(i.box.width), h: Double(i.box.height))
        }
    }

    private static func items(in image: UIImage) async throws -> [(box: CGRect, text: String)] {
        guard let cg = image.cgImage else { throw Failed() }
        let observations: [VNRecognizedTextObservation] = try await withCheckedThrowingContinuation { cont in
            // Vision kann denselben Fehler im Abschluss und über `perform` melden; ein zweites
            // `resume` brächte die App zum Absturz (Sicherheitsprüfung 14.12.2026, A2)
            let resumed = OSAllocatedUnfairLock(initialState: false)
            let request = VNRecognizeTextRequest { req, error in
                guard TextRecognition.claim(resumed) else { return }
                if let error { cont.resume(throwing: error); return }
                cont.resume(returning: (req.results as? [VNRecognizedTextObservation]) ?? [])
            }
            request.recognitionLevel = .accurate
            request.recognitionLanguages = ["de-DE", "en-US"]
            request.usesLanguageCorrection = false // Namen nicht „verbessern“
            let handler = VNImageRequestHandler(cgImage: cg, orientation: orientation(image), options: [:])
            DispatchQueue.global(qos: .userInitiated).async {
                do {
                    try handler.perform([request])
                } catch {
                    if TextRecognition.claim(resumed) { cont.resume(throwing: error) }
                }
            }
        }
        let items = observations.compactMap { o -> (box: CGRect, text: String)? in
            guard let t = o.topCandidates(1).first?.string.trimmingCharacters(in: .whitespaces), !t.isEmpty
            else { return nil }
            return (o.boundingBox, t)
        }
        guard !items.isEmpty else { throw Failed() }
        return items
    }

    /// Genau einmal wahr: Wer zuerst kommt, darf die Continuation fortsetzen.
    private static func claim(_ resumed: OSAllocatedUnfairLock<Bool>) -> Bool {
        resumed.withLock { done in
            if done { return false }
            done = true
            return true
        }
    }

    /// Gruppiert Textstücke nach Zeilen (Vision: Ursprung unten links, y wächst nach oben).
    static func group(_ items: [(box: CGRect, text: String)]) -> [String] {
        let sorted = items.sorted { $0.box.midY > $1.box.midY }
        var rows: [[(box: CGRect, text: String)]] = []
        for item in sorted {
            if let last = rows.last?.last,
               abs(last.box.midY - item.box.midY) < min(last.box.height, item.box.height) * 0.6 {
                rows[rows.count - 1].append(item)
            } else {
                rows.append([item])
            }
        }
        return rows.map { row in
            row.sorted { $0.box.minX < $1.box.minX }.map(\.text).joined(separator: "\t")
        }
    }

    private static func orientation(_ image: UIImage) -> CGImagePropertyOrientation {
        switch image.imageOrientation {
        case .up: .up
        case .down: .down
        case .left: .left
        case .right: .right
        case .upMirrored: .upMirrored
        case .downMirrored: .downMirrored
        case .leftMirrored: .leftMirrored
        case .rightMirrored: .rightMirrored
        @unknown default: .up
        }
    }
}
