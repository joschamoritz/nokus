//! Text mit Lage aus einem PDF oder Bild des Stundenplans – mit der Texterkennung von Windows
//! (`Windows.Media.Ocr`), vollständig auf diesem PC. Gegenstück zu `TextRecognition.swift`;
//! ausgewertet wird im Kern (`nokus_core::screenshot`).

use std::path::Path;

use nokus_ffi::TextBoxInput;

/// Breiten, in denen das Bild nacheinander gelesen wird. Untis druckt die Uhrzeiten in den Kästen
/// sehr klein, deshalb die großen; die Texterkennung lässt dort aber Kürzel wie „Q2.“ oder „D“
/// aus, die sie kleiner findet. Jeder Durchgang ergänzt nur, was die vorigen nicht gelesen haben.
#[cfg(windows)]
const WIDTHS: [u32; 4] = [2600, 1700, 2160, 1100];

/// Größte Datei, die gelesen wird (ein Stundenplan ist weit kleiner).
const MAX_BYTES: u64 = 50 * 1024 * 1024;

pub fn boxes_from_file(path: &Path) -> Result<Vec<TextBoxInput>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("Die Datei ist nicht lesbar: {e}"))?;
    if meta.len() > MAX_BYTES {
        return Err("Die Datei ist zu groß für einen Stundenplan.".into());
    }
    let boxes = read(path)?;
    if boxes.is_empty() {
        return Err("In der Datei wurde kein Text erkannt.".into());
    }
    Ok(boxes)
}

#[cfg(not(windows))]
fn read(_path: &Path) -> Result<Vec<TextBoxInput>, String> {
    Err("PDF und Bilder liest NoKuS nur unter Windows.".into())
}

#[cfg(windows)]
fn read(path: &Path) -> Result<Vec<TextBoxInput>, String> {
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    let fail = |e: windows::core::Error| format!("Die Datei konnte nicht gelesen werden: {e}");
    let bytes = std::fs::read(path).map_err(|e| format!("Die Datei ist nicht lesbar: {e}"))?;
    let is_pdf = bytes.starts_with(b"%PDF");
    let stream = InMemoryRandomAccessStream::new().map_err(fail)?;
    let writer = DataWriter::CreateDataWriter(&stream).map_err(fail)?;
    writer.WriteBytes(&bytes).map_err(fail)?;
    writer.StoreAsync().and_then(|op| op.join()).map_err(fail)?;
    writer.DetachStream().map_err(fail)?;
    stream.Seek(0).map_err(fail)?;
    let image = if is_pdf {
        render_pdf(&stream).map_err(fail)?
    } else {
        stream
    };
    recognize(&image).map_err(fail)?
}

/// Erste Seite des PDF als Bild.
#[cfg(windows)]
fn render_pdf(
    pdf: &windows::Storage::Streams::InMemoryRandomAccessStream,
) -> windows::core::Result<windows::Storage::Streams::InMemoryRandomAccessStream> {
    use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use windows::Storage::Streams::InMemoryRandomAccessStream;

    let doc = PdfDocument::LoadFromStreamAsync(pdf)?.join()?;
    let page = doc.GetPage(0)?;
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(WIDTHS[0])?;
    let out = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&out, &options)?
        .join()?;
    out.Seek(0)?;
    Ok(out)
}

/// Liest das Bild in mehreren Größen und führt die Ergebnisse zusammen.
#[cfg(windows)]
fn recognize(
    image: &windows::Storage::Streams::InMemoryRandomAccessStream,
) -> windows::core::Result<Result<Vec<TextBoxInput>, String>> {
    let mut all: Vec<TextBoxInput> = Vec::new();
    for width in WIDTHS {
        match recognize_at(image, width)? {
            Ok(found) => add_missing(&mut all, found),
            Err(e) => return Ok(Err(e)),
        }
    }
    Ok(Ok(all))
}

/// Übernimmt nur Textstücke an Stellen, an denen noch nichts steht.
fn add_missing(all: &mut Vec<TextBoxInput>, found: Vec<TextBoxInput>) {
    let known = all.len();
    for b in found {
        let taken = all[..known].iter().any(|a| {
            let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
            let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
            w > 0.2 * a.w.min(b.w) && h > 0.2 * a.h.min(b.h)
        });
        if !taken {
            all.push(b);
        }
    }
}

/// Fügt zusammen, was die Texterkennung auseinanderreißt: „13“ „05“ → „13.05“, „A“ „104“ → „A104“.
/// Maße in Bildpunkten, Wörter einer Zeile von links nach rechts.
fn join_words(words: Vec<TextBoxInput>) -> Vec<TextBoxInput> {
    let digits = |s: &str, n: std::ops::RangeInclusive<usize>| {
        n.contains(&s.len()) && s.chars().all(|c| c.is_ascii_digit())
    };
    let mut out: Vec<TextBoxInput> = Vec::new();
    for w in words {
        if let Some(p) = out.last_mut() {
            let gap = w.x - (p.x + p.w);
            let h = p.h.max(w.h);
            let head = p.text.trim_end_matches(['.', ':', ',']);
            let time = digits(head, 1..=2) && digits(&w.text, 2..=2) && gap < h;
            let room = p.text.len() == 1
                && p.text.chars().all(|c| c.is_ascii_uppercase())
                && digits(&w.text, 2..=3)
                && gap < 0.4 * h;
            if time || room {
                p.text = if time {
                    format!("{head}.{}", w.text)
                } else {
                    format!("{}{}", p.text, w.text)
                };
                p.w = w.x + w.w - p.x;
                p.h = h;
                continue;
            }
        }
        out.push(w);
    }
    out
}

#[cfg(windows)]
fn recognize_at(
    image: &windows::Storage::Streams::InMemoryRandomAccessStream,
    width: u32,
) -> windows::core::Result<Result<Vec<TextBoxInput>, String>> {
    use windows::core::HSTRING;
    use windows::Globalization::Language;
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat,
        BitmapTransform, ColorManagementMode, ExifOrientationMode,
    };
    use windows::Media::Ocr::OcrEngine;

    image.Seek(0)?;
    let decoder = BitmapDecoder::CreateAsync(image)?.join()?;
    let (w, h) = (
        decoder.OrientedPixelWidth()?,
        decoder.OrientedPixelHeight()?,
    );
    if w == 0 || h == 0 {
        return Ok(Err("Das Bild ist leer.".into()));
    }
    // Fotos behalten im ersten Durchgang ihre Größe, höchstens das Maß der Texterkennung
    let max = f64::from(OcrEngine::MaxImageDimension()?.min(8000));
    let target = if width == WIDTHS[0] {
        width.max(w)
    } else {
        width
    };
    let scale = (f64::from(target) / f64::from(w))
        .min(5.0)
        .min(max / f64::from(w.max(h)));
    let size = |v: u32| ((f64::from(v) * scale) as u32).max(1);
    // Die Maße der Umrechnung gelten für das ungedrehte Bild
    let transform = BitmapTransform::new()?;
    transform.SetInterpolationMode(BitmapInterpolationMode::Cubic)?;
    transform.SetScaledWidth(size(decoder.PixelWidth()?))?;
    transform.SetScaledHeight(size(decoder.PixelHeight()?))?;
    let bitmap = decoder
        .GetSoftwareBitmapTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?;

    let engine =
        OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from("de-DE"))?)
            .or_else(|_| OcrEngine::TryCreateFromUserProfileLanguages());
    let Ok(engine) = engine else {
        return Ok(Err("Windows hat keine Texterkennung installiert. Du findest sie in den Windows-Einstellungen unter „Zeit und Sprache“ bei den Sprachoptionen.".into()));
    };
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let (w, h) = (
        f64::from(bitmap.PixelWidth()?),
        f64::from(bitmap.PixelHeight()?),
    );
    let mut out = Vec::new();
    for line in result.Lines()? {
        let mut words = Vec::new();
        for word in line.Words()? {
            let r = word.BoundingRect()?;
            words.push(TextBoxInput {
                text: word.Text()?.to_string(),
                x: f64::from(r.X),
                y: f64::from(r.Y),
                w: f64::from(r.Width),
                h: f64::from(r.Height),
            });
        }
        out.extend(join_words(words).into_iter().map(|b| TextBoxInput {
            x: b.x / w,
            y: b.y / h,
            w: b.w / w,
            h: b.h / h,
            ..b
        }));
    }
    Ok(Ok(out))
}

#[cfg(all(test, windows))]
mod tests {
    /// Lokal mit einem echten Plan: `NOKUS_PLAN=pfad cargo test -- --ignored plan_lesen --nocapture`
    #[test]
    #[ignore]
    fn plan_lesen() {
        let path = std::env::var("NOKUS_PLAN").expect("NOKUS_PLAN setzen");
        let boxes = super::boxes_from_file(std::path::Path::new(&path)).unwrap();
        if std::env::var("NOKUS_PLAN_BOXES").is_ok() {
            for b in &boxes {
                println!("{:.3} {:.3} {:.3} {:?}", b.x, b.y, b.w, b.text);
            }
        }
        let slots = nokus_ffi::preview_timetable_screenshot(
            boxes,
            vec![],
            "2026-11-02".into(),
            false,
            vec![],
        )
        .unwrap();
        for s in slots {
            println!(
                "{} {}-{} {:<5} {:<24} {:<6} {:?} {:?} | {}",
                s.weekday,
                s.start,
                s.end,
                s.pattern,
                s.course_label,
                s.room,
                s.skip_reason,
                s.notes,
                s.summary
            );
        }
    }

    fn b(text: &str, x: f64, w: f64) -> nokus_ffi::TextBoxInput {
        nokus_ffi::TextBoxInput {
            text: text.into(),
            x,
            y: 0.0,
            w,
            h: 10.0,
        }
    }

    #[test]
    fn auseinandergerissenes_wird_verbunden() {
        let t = |v: Vec<nokus_ffi::TextBoxInput>| -> Vec<String> {
            super::join_words(v).into_iter().map(|b| b.text).collect()
        };
        assert_eq!(t(vec![b("13", 0.0, 10.0), b("05", 14.0, 10.0)]), ["13.05"]);
        assert_eq!(t(vec![b("A", 0.0, 6.0), b("104", 7.0, 15.0)]), ["A104"]);
        assert_eq!(t(vec![b("D", 0.0, 6.0), b("G1", 12.0, 9.0)]), ["D", "G1"]);
        assert_eq!(t(vec![b("G", 0.0, 6.0), b("104", 30.0, 15.0)]).len(), 2);
    }

    #[test]
    fn zweiter_durchgang_ergaenzt_nur_luecken() {
        let mut all = vec![b("10A", 0.0, 20.0)];
        super::add_missing(&mut all, vec![b("IOA", 1.0, 20.0), b("GE", 40.0, 12.0)]);
        let texts: Vec<&str> = all.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(texts, ["10A", "GE"]);
    }

    #[test]
    fn keine_datei_klare_meldung() {
        assert!(super::boxes_from_file(std::path::Path::new("gibt-es-nicht.pdf")).is_err());
    }
}
