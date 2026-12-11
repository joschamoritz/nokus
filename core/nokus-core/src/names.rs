//! Namen vergleichbar machen (C-Punkt, zweite Runde).
//!
//! - [`nfc`] setzt zerlegte Buchstaben zusammen („u“ + Trema → „ü“). Solche Namen kommen aus
//!   Dateien vom Mac oder aus manchen Exporten; ohne Zusammensetzen gab es beim erneuten
//!   Einlesen eine zweite Person.
//! - [`sort_key`] sortiert nach DIN 5007-1 (ä wie a, ß wie ss); Ö, Ü, Ç stehen dann nicht mehr
//!   hinter Z.
//!
//! Abgedeckt sind die lateinischen Buchstaben mit Akzent, die in Namen an deutschen Schulen
//! vorkommen (Deutsch, Türkisch, Polnisch, Tschechisch, Romanisch, Skandinavisch). Eine volle
//! Unicode-Normalisierung bräuchte eine eigene Abhängigkeit.

/// (Kombinationszeichen, Grundbuchstaben, zusammengesetzte Buchstaben in derselben Reihenfolge)
const TABLE: &[(char, &str, &str)] = &[
    ('\u{0300}', "aeiouAEIOU", "àèìòùÀÈÌÒÙ"),
    ('\u{0301}', "aeiouycnszAEIOUYCNSZ", "áéíóúýćńśźÁÉÍÓÚÝĆŃŚŹ"),
    ('\u{0302}', "aeiouAEIOU", "âêîôûÂÊÎÔÛ"),
    ('\u{0303}', "anoANO", "ãñõÃÑÕ"),
    ('\u{0308}', "aeiouyAEIOU", "äëïöüÿÄËÏÖÜ"),
    ('\u{030A}', "auAU", "åůÅŮ"),
    ('\u{0327}', "cstCST", "çşţÇŞŢ"),
    ('\u{030C}', "cdenrstzCDENRSTZ", "čďěňřšťžČĎĚŇŘŠŤŽ"),
    ('\u{0306}', "agAG", "ăğĂĞ"),
    ('\u{0307}', "zeZEI", "żėŻĖİ"),
    ('\u{0328}', "aeAE", "ąęĄĘ"),
    ('\u{0304}', "aeiouAEIOU", "āēīōūĀĒĪŌŪ"),
];

fn compose(base: char, mark: char) -> Option<char> {
    let (_, bases, composed) = TABLE.iter().find(|(m, _, _)| *m == mark)?;
    let i = bases.chars().position(|c| c == base)?;
    composed.chars().nth(i)
}

fn base_of(c: char) -> Option<char> {
    TABLE.iter().find_map(|(_, bases, composed)| {
        composed
            .chars()
            .position(|x| x == c)
            .and_then(|i| bases.chars().nth(i))
    })
}

fn is_mark(c: char) -> bool {
    ('\u{0300}'..='\u{036F}').contains(&c)
}

/// Zerlegte Buchstaben zusammensetzen (Teil von Unicode NFC, siehe Modulkommentar).
pub fn nfc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if is_mark(c) {
            if let Some(last) = out.pop() {
                match compose(last, c) {
                    Some(x) => out.push(x),
                    None => {
                        out.push(last);
                        out.push(c);
                    }
                }
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// Sortierschlüssel nach DIN 5007-1: Akzente fallen weg, ß = ss, Groß/klein egal. Bei
/// Gleichstand entscheidet der Name selbst (Muller vor Müller).
pub fn sort_key(s: &str) -> String {
    let mut k = String::with_capacity(s.len() + 8);
    for c in nfc(s.trim()).chars() {
        if is_mark(c) {
            continue;
        }
        match c {
            'ß' => k.push_str("ss"),
            'æ' | 'Æ' => k.push_str("ae"),
            'œ' | 'Œ' => k.push_str("oe"),
            'ø' | 'Ø' => k.push('o'),
            'ł' | 'Ł' => k.push('l'),
            'đ' | 'Đ' => k.push('d'),
            'ı' => k.push('i'),
            _ => k.extend(base_of(c).unwrap_or(c).to_lowercase()),
        }
    }
    k.push('\u{1}');
    k.push_str(&nfc(s.trim()).to_lowercase());
    k
}

/// Text aus einer Datei: UTF-8 (ohne Byte-Order-Mark), sonst Windows-1252 (ältere Exporte aus
/// Windows-Programmen; C-Punkt, zweite Runde).
pub fn decode_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    // 0x80–0x9F weichen von Latin-1 ab; der Rest ist gleich
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => HIGH[(b - 0x80) as usize],
            _ => b as char,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dateitext_lesen() {
        assert_eq!(decode_text(b"\xEF\xBB\xBFBEGIN"), "BEGIN");
        assert_eq!(decode_text("Müller".as_bytes()), "Müller");
        // Windows-1252: „Müller – 5 €“
        assert_eq!(
            decode_text(b"\x84M\xfcller \x96 5 \x80\x93"),
            "„Müller – 5 €“"
        );
    }

    #[test]
    fn zusammensetzen() {
        assert_eq!(nfc("Mu\u{0308}ller"), "Müller");
        assert_eq!(nfc("C\u{0327}elik"), "Çelik");
        assert_eq!(nfc("Mu\u{0308}ller"), nfc("Müller"));
        // Unbekannte Kombination bleibt stehen
        assert_eq!(nfc("q\u{0308}"), "q\u{0308}");
        assert_eq!(nfc("\u{0308}x"), "\u{0308}x");
    }

    #[test]
    fn sortieren_nach_din() {
        let mut v = vec![
            "Zander", "Özdemir", "Ulrich", "Çelik", "Celik", "Übel", "Strauß", "Straub",
        ];
        v.sort_by_key(|s| sort_key(s));
        assert_eq!(
            v,
            ["Celik", "Çelik", "Özdemir", "Straub", "Strauß", "Übel", "Ulrich", "Zander"]
        );
        assert_eq!(sort_key("Mu\u{0308}ller"), sort_key("Müller"));
    }
}
