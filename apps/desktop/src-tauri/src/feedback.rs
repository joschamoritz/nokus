//! „Feedback und Wünsche senden“: öffnet eine vorausgefüllte E-Mail im Mailprogramm der Lehrkraft.
//!
//! NoKuS verschickt selbst nichts. Mitgegeben werden nur App-Version und Windows-Version (keine
//! Daten aus NoKuS), sichtbar im Text der Mail. Die Adresse steht fest im Programm; die Oberfläche
//! kann keine andere Adresse und keinen anderen Link öffnen. iPad: `FeedbackMail.swift`.

const ADDRESS: &str = "nokus@signifikation.de";

/// Prozentkodierung für `mailto:` (RFC 6068): alles außer den unbedenklichen Zeichen.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn mail_url(version: &str, system: &str) -> String {
    format!(
        "mailto:{ADDRESS}?subject={}&body={}",
        encode("NoKuS – Feedback"),
        encode(&format!(
            "\r\n\r\n\r\n--\r\nNoKuS {version} · PC · {system}"
        ))
    )
}

#[cfg(windows)]
fn system() -> String {
    let v = windows_version::OsVersion::current();
    // Windows 11 meldet weiter Hauptversion 10; erkennbar ab Build 22000
    let name = if v.build >= 22000 { 11 } else { v.major };
    format!("Windows {name} (Build {})", v.build)
}

#[cfg(windows)]
fn open(url: &str) -> bool {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // laut Windows-Dokumentation: Werte über 32 bedeuten Erfolg
    r.0 as isize > 32
}

#[cfg(not(windows))]
fn system() -> String {
    std::env::consts::OS.into()
}

#[cfg(not(windows))]
fn open(_url: &str) -> bool {
    false
}

#[tauri::command]
pub fn feedback_mail(app: tauri::AppHandle) -> Result<(), String> {
    let version = app.package_info().version.to_string();
    if open(&mail_url(&version, &system())) {
        Ok(())
    } else {
        Err(format!(
            "Kein Mailprogramm gefunden. Schreib gern an {ADDRESS}."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_ist_vorausgefuellt_und_kodiert() {
        assert_eq!(
            mail_url("0.9.1", "Windows 11 (Build 22631)"),
            "mailto:nokus@signifikation.de?subject=NoKuS%20%E2%80%93%20Feedback\
             &body=%0D%0A%0D%0A%0D%0A--%0D%0ANoKuS%200.9.1%20%C2%B7%20PC%20%C2%B7%20\
             Windows%2011%20%28Build%2022631%29"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_version_wird_erkannt() {
        assert!(system().starts_with("Windows 1"), "{}", system());
    }
}
