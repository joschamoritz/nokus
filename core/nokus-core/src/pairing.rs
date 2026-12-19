//! Kopplung zweier Geräte und Verschlüsselung der Abgleichpakete (Sync.md, Abschnitt 6).
//!
//! **Kopplung:** Das eine Gerät (meist der PC) zeigt einen QR-Code mit seiner Gerätekennung,
//! einem öffentlichen X25519-Schlüssel und einem einmaligen Kopplungsgeheimnis. Das andere Gerät
//! scannt ihn, erzeugt ein eigenes Schlüsselpaar und schickt über den gewählten Weg (Ordner oder
//! WLAN) eine **Hallo-Nachricht** mit seinem öffentlichen Schlüssel zurück. Die Nachricht ist mit
//! dem Kopplungsgeheimnis verschlüsselt; nur wer den QR-Code gesehen hat, kann sie erzeugen.
//! Beide berechnen daraus denselben Schlüssel, ohne dass er übertragen wird.
//!
//! **Prüfcode bestätigen (seit 14.12.2026):** Eine neue Kopplung ist auf beiden Geräten zuerst
//! unbestätigt. Erst wenn die Lehrkraft auf jedem Gerät bestätigt, dass dort derselbe
//! sechsstellige Prüfcode steht (`confirm_pairing`), gehen Pakete hin und her. Wer den QR-Code
//! nur abfotografiert und schneller antwortet, hat einen anderen Prüfcode und bekommt nichts.
//!
//! **Pakete:** XChaCha20-Poly1305 mit dem gemeinsamen Schlüssel. Kopf (Art, Absender, Empfänger)
//! steht im Klartext und ist mitgeschützt (AAD); Absender und Empfänger sind zufällige
//! Gerätekennungen ohne Personenbezug.
//!
//! Bausteine: `x25519-dalek`, `chacha20poly1305`, `hkdf`/`sha2` (RustCrypto bzw. dalek).

use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use time::OffsetDateTime;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::replica::{ApplyReport, Package};
use crate::store::{to_hex, Store};
use crate::CoreError;

const MAGIC: &[u8; 4] = b"NKS1";
const KIND_HELLO: u8 = 1;
const KIND_PACKAGE: u8 = 2;
/// WLAN-Anmeldung, Antwort darauf und Meldung des PCs (`wlan.rs`, seit 14.12.2026)
const KIND_AUTH: u8 = 3;
const KIND_ACCEPT: u8 = 4;
const KIND_STATUS: u8 = 5;
const QR_PREFIX: &str = "NOKUS-PAIR";
/// So lange gilt ein angezeigter QR-Code.
pub const PAIRING_VALID_SECS: i64 = 15 * 60;

/// Gekoppeltes Gerät.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingInfo {
    pub peer: String,
    pub label: String,
    pub created: String,
    /// Sechsstelliger Prüfcode; steht auf beiden Geräten gleich, wenn die Kopplung stimmt.
    pub check_code: String,
    /// Letzter Abgleich mit diesem Gerät (UTC), falls schon einer war
    pub last_sync: Option<String>,
    /// Die Lehrkraft hat bestätigt, dass auf beiden Geräten derselbe Prüfcode steht. Erst dann
    /// gehen Pakete an dieses Gerät und werden seine Pakete übernommen.
    pub confirmed: bool,
}

#[derive(Serialize, Deserialize)]
struct Hello {
    device: String,
    public: String,
    /// Name des Geräts (z. B. „iPhone“), unter dem es beim anderen erscheint; leer = unbekannt
    #[serde(default, skip_serializing_if = "String::is_empty")]
    name: String,
}

/// Längster Gerätename im QR-Code (Zeichen).
const NAME_MAX: usize = 40;

/// Meldung, solange der Prüfcode einer Kopplung nicht bestätigt ist.
pub const NOT_CONFIRMED: &str = "Die Kopplung ist noch nicht bestätigt. Vergleiche den Prüfcode auf beiden Geräten und bestätige ihn auf beiden unter Einstellungen → Abgleich.";
/// Beim Bestätigen steht ein anderer Schlüssel hinter der Kopplung als beim Anzeigen.
pub const CHECK_CODE_CHANGED: &str = "Prüfcode hat sich geändert – bitte neu vergleichen.";
/// Hallo-Nachricht, aber hier läuft keine Kopplung (mehr).
pub(crate) const NO_PAIRING_RUNNING: &str =
    "Hier läuft keine Kopplung. Bitte den QR-Code neu anzeigen.";
/// Hallo-Nachricht nach Ablauf des QR-Codes.
pub(crate) const QR_EXPIRED: &str =
    "Der QR-Code ist abgelaufen. Bitte neu anzeigen und erneut scannen.";
/// Hallo-Nachricht passt nicht zum angezeigten QR-Code (anderer Code, anderer Schlüssel).
pub(crate) const HELLO_MISMATCH: &str =
    "Die Kopplungsnachricht passt nicht zum angezeigten QR-Code.";

fn invalid(msg: &str) -> CoreError {
    CoreError::Data(msg.to_string())
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() & 1 == 1 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn key32(bytes: &[u8]) -> Result<[u8; 32], CoreError> {
    bytes
        .try_into()
        .map_err(|_| invalid("Schlüssel hat die falsche Länge."))
}

fn hkdf(ikm: &[u8], salt: Option<&[u8]>, info: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(salt, ikm)
        .expand(info.as_bytes(), &mut out)
        .expect("32 Byte sind für HKDF-SHA256 zulässig");
    out
}

fn pair_key(pair_secret: &[u8]) -> [u8; 32] {
    hkdf(pair_secret, None, "nokus-pair-v1")
}

/// Hat `s` die Form einer Gerätekennung (UUID, Kleinbuchstaben, mit Bindestrichen, wie
/// [`Store::device_id`] sie vergibt)? Kennungen anderer Geräte landen in Dateinamen des
/// Abgleichordners; Schrägstriche, `..` oder Laufwerksangaben führten aus dem Ordner hinaus
/// (Sicherheitsprüfung 14.12.2026, F-498058ca45).
pub fn is_device_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || b == b'-')
        && uuid::Uuid::try_parse(s).is_ok()
}

/// Gemeinsamer Schlüssel; `shower` hat den QR-Code gezeigt, `scanner` ihn gescannt.
fn session_key(shared: &[u8; 32], pair_secret: &[u8], shower: &str, scanner: &str) -> [u8; 32] {
    hkdf(
        shared,
        Some(pair_secret),
        &format!("nokus-sync-v1|{shower}|{scanner}"),
    )
}

fn check_code(key: &[u8]) -> String {
    let b = hkdf(key, None, "nokus-check-v1");
    let n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

fn now_secs() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

fn header(kind: u8, from: &str, to: &str) -> Result<Vec<u8>, CoreError> {
    let (f, t) = (from.as_bytes(), to.as_bytes());
    if f.len() > 255 || t.len() > 255 {
        return Err(invalid("Gerätekennung zu lang."));
    }
    let mut h = Vec::with_capacity(7 + f.len() + t.len());
    h.extend_from_slice(MAGIC);
    h.push(kind);
    h.push(f.len() as u8);
    h.extend_from_slice(f);
    h.push(t.len() as u8);
    h.extend_from_slice(t);
    Ok(h)
}

fn seal(
    key: &[u8; 32],
    kind: u8,
    from: &str,
    to: &str,
    plain: &[u8],
) -> Result<Vec<u8>, CoreError> {
    let head = header(kind, from, to)?;
    let cipher = XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(key));
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ct = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plain,
                aad: &head,
            },
        )
        .map_err(|_| invalid("Verschlüsseln fehlgeschlagen."))?;
    let mut out = head;
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Kopf eines verschlüsselten Umschlags: Art, Absender, Empfänger, Länge des Kopfs.
struct Envelope<'a> {
    kind: u8,
    from: String,
    to: String,
    head: &'a [u8],
    rest: &'a [u8],
}

fn parse(bytes: &[u8]) -> Result<Envelope<'_>, CoreError> {
    let bad = || invalid("Die Datei ist kein NoKuS-Abgleichpaket.");
    if bytes.len() < 7 || &bytes[..4] != MAGIC {
        return Err(bad());
    }
    let kind = bytes[4];
    let fl = bytes[5] as usize;
    let from = bytes.get(6..6 + fl).ok_or_else(bad)?;
    let tl = *bytes.get(6 + fl).ok_or_else(bad)? as usize;
    let to = bytes.get(7 + fl..7 + fl + tl).ok_or_else(bad)?;
    let end = 7 + fl + tl;
    Ok(Envelope {
        kind,
        from: String::from_utf8(from.to_vec()).map_err(|_| bad())?,
        to: String::from_utf8(to.to_vec()).map_err(|_| bad())?,
        head: &bytes[..end],
        rest: &bytes[end..],
    })
}

fn open(key: &[u8; 32], env: &Envelope) -> Result<Vec<u8>, CoreError> {
    if env.rest.len() < 24 + 16 {
        return Err(invalid("Das Abgleichpaket ist unvollständig."));
    }
    let (nonce, ct) = env.rest.split_at(24);
    XChaCha20Poly1305::new(chacha20poly1305::Key::from_slice(key))
        .decrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: ct,
                aad: env.head,
            },
        )
        .map_err(|_| {
            invalid("Das Abgleichpaket lässt sich nicht entschlüsseln (verändert oder von einer alten Kopplung).")
        })
}

/// Steuernachrichten des WLAN-Wegs. Sie sind wie Pakete mit dem Schlüssel der Kopplung
/// verschlüsselt; nur wer ihn kennt, kann sie erzeugen (Sicherheitsprüfung 14.12.2026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Control {
    /// iPad → PC: Anmeldung (Zufallswert des PCs und eigener Zufallswert)
    Auth,
    /// PC → iPad: Anmeldung angenommen (Zufallswert des iPads)
    Accept,
    /// PC → iPad: Meldung („getrennt eingerichtet“ oder Fehler)
    Status,
}

impl Control {
    fn kind(self) -> u8 {
        match self {
            Control::Auth => KIND_AUTH,
            Control::Accept => KIND_ACCEPT,
            Control::Status => KIND_STATUS,
        }
    }
}

/// Steuernachricht mit dem Schlüssel einer Kopplung verschlüsseln.
pub(crate) fn seal_control(
    key: &[u8; 32],
    ctl: Control,
    from: &str,
    to: &str,
    plain: &[u8],
) -> Result<Vec<u8>, CoreError> {
    seal(key, ctl.kind(), from, to, plain)
}

/// Absender und Empfänger einer Steuernachricht der Art `ctl` (ungeprüft, nur der Kopf);
/// `None`, wenn es keine solche ist.
pub(crate) fn control_header(bytes: &[u8], ctl: Control) -> Option<(String, String)> {
    parse(bytes)
        .ok()
        .filter(|e| e.kind == ctl.kind())
        .map(|e| (e.from, e.to))
}

/// Steuernachricht der Art `ctl` öffnen: Absender, Empfänger, Inhalt. Schlägt fehl, wenn sie
/// nicht mit `key` verschlüsselt wurde.
pub(crate) fn open_control(
    key: &[u8; 32],
    ctl: Control,
    bytes: &[u8],
) -> Result<(String, String, Vec<u8>), CoreError> {
    let env = parse(bytes)?;
    if env.kind != ctl.kind() {
        return Err(invalid("Unerwartete Nachricht."));
    }
    let plain = open(key, &env)?;
    Ok((env.from, env.to, plain))
}

/// 32 Zufallsbytes (Betriebssystem).
pub(crate) fn random32() -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&XChaCha20Poly1305::generate_key(&mut OsRng));
    out
}

/// Zeitpunkt aus `sync_peer.last_sync` (Textform von `OffsetDateTime`) als RFC 3339, damit
/// die Oberflächen ihn lesen können; Unlesbares bleibt, wie es ist.
fn rfc3339(stored: &str) -> String {
    use time::format_description::well_known::Rfc3339;
    // Die Textform schreibt die Stunde ohne führende Null („8:24:31.1“), vor 10 Uhr UTC also einstellig.
    let fmt = time::macros::format_description!(
        "[year]-[month]-[day] [hour padding:none]:[minute]:[second].[subsecond] [offset_hour sign:mandatory]:[offset_minute]:[offset_second]"
    );
    OffsetDateTime::parse(stored, fmt)
        .or_else(|_| OffsetDateTime::parse(stored, &Rfc3339))
        .ok()
        // auf Sekunden: Swifts ISO8601DateFormatter liest keine Nanosekunden
        .and_then(|t| t.replace_nanosecond(0).ok())
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_else(|| stored.to_string())
}

/// Gerätename bereinigen: ohne Steuerzeichen, gekürzt; leer = keiner.
fn clean_name(name: &str) -> Option<String> {
    let n: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MAX)
        .collect();
    let n = n.trim();
    (!n.is_empty()).then(|| n.to_string())
}

impl Store {
    /// Name dieses Geräts für andere Geräte (z. B. „iPhone“, „PC“); nur lokal gespeichert.
    pub fn device_name(&self) -> Result<Option<String>, CoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM meta WHERE key = 'device_name'",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Namen dieses Geräts setzen; er geht beim Koppeln an das andere Gerät.
    pub fn set_device_name(&mut self, name: &str) -> Result<(), CoreError> {
        match clean_name(name) {
            Some(n) => self.conn().execute(
                "INSERT INTO meta(key, value) VALUES ('device_name', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [n],
            )?,
            None => self
                .conn()
                .execute("DELETE FROM meta WHERE key = 'device_name'", [])?,
        };
        Ok(())
    }

    /// Kopplung beginnen: Inhalt für den QR-Code. Ein früher angezeigter Code wird ungültig.
    /// `label` ist der Name, unter dem das andere Gerät hier erscheinen soll (z. B. „iPad“),
    /// falls es seinen Namen nicht selbst mitschickt. Ist hier ein Gerätename gesetzt
    /// (`set_device_name`), steht er im QR-Code (als Hex, damit der Code QR-tauglich bleibt).
    pub fn start_pairing(&mut self, label: &str) -> Result<String, CoreError> {
        self.refuse_in_demo("das Koppeln")?;
        let me = self.device_id()?;
        let secret = StaticSecret::random_from_rng(OsRng);
        let public = PublicKey::from(&secret);
        let mut pair_secret = [0u8; 32];
        pair_secret.copy_from_slice(&XChaCha20Poly1305::generate_key(&mut OsRng));
        self.conn().execute(
            "INSERT INTO sync_pairing_pending(id, secret, pair_secret, label, created)
             VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET secret = excluded.secret, pair_secret = excluded.pair_secret,
                label = excluded.label, created = excluded.created",
            params![
                secret.to_bytes().to_vec(),
                pair_secret.to_vec(),
                label.trim(),
                now_secs().to_string()
            ],
        )?;
        let mut qr = format!(
            "{QR_PREFIX}:1:{}:{}:{}",
            me.to_uppercase(),
            to_hex(public.as_bytes()).to_uppercase(),
            to_hex(&pair_secret).to_uppercase()
        );
        if let Some(name) = self.device_name()? {
            qr.push(':');
            qr.push_str(&to_hex(name.as_bytes()).to_uppercase());
        }
        Ok(qr)
    }

    /// Angefangene Kopplung abbrechen.
    pub fn cancel_pairing(&mut self) -> Result<(), CoreError> {
        self.conn()
            .execute("DELETE FROM sync_pairing_pending", [])?;
        Ok(())
    }

    /// QR-Code des anderen Geräts übernehmen. Ergebnis: die neue Kopplung und die
    /// Hallo-Nachricht, die über den gewählten Weg zum anderen Gerät muss. `label` gilt nur,
    /// wenn der QR-Code keinen Gerätenamen enthält.
    pub fn accept_pairing(
        &mut self,
        qr: &str,
        label: &str,
    ) -> Result<(PairingInfo, Vec<u8>), CoreError> {
        self.refuse_in_demo("das Koppeln")?;
        let me = self.device_id()?;
        let bad = || invalid("Das ist kein NoKuS-Kopplungscode.");
        let parts: Vec<&str> = qr.trim().split(':').collect();
        let (prefix, version, shower, public, pair_secret, name) = match parts[..] {
            [a, b, c, d, e] => (a, b, c, d, e, None),
            [a, b, c, d, e, f] => (a, b, c, d, e, Some(f)),
            _ => return Err(bad()),
        };
        let label = match name {
            Some(hex) => {
                clean_name(&String::from_utf8(from_hex(hex).ok_or_else(bad)?).map_err(|_| bad())?)
                    .unwrap_or_else(|| label.to_string())
            }
            None => label.to_string(),
        };
        if !prefix.eq_ignore_ascii_case(QR_PREFIX) {
            return Err(bad());
        }
        if version != "1" {
            return Err(invalid(
                "Der Kopplungscode stammt aus einer anderen NoKuS-Version. Bitte beide Geräte aktualisieren.",
            ));
        }
        let shower = shower.to_lowercase();
        if !is_device_id(&shower) {
            return Err(bad());
        }
        if shower == me {
            return Err(invalid("Das ist der Kopplungscode dieses Geräts."));
        }
        let their_public = PublicKey::from(key32(&from_hex(public).ok_or_else(bad)?)?);
        let pair_secret = from_hex(pair_secret).ok_or_else(bad)?;
        if pair_secret.len() != 32 {
            return Err(bad());
        }

        let secret = StaticSecret::random_from_rng(OsRng);
        let my_public = PublicKey::from(&secret);
        let shared = secret.diffie_hellman(&their_public);
        let key = session_key(shared.as_bytes(), &pair_secret, &shower, &me);

        let hello = serde_json::to_vec(&Hello {
            device: me.clone(),
            public: to_hex(my_public.as_bytes()),
            name: self.device_name()?.unwrap_or_default(),
        })
        .map_err(|e| CoreError::Data(e.to_string()))?;
        let envelope = seal(&pair_key(&pair_secret), KIND_HELLO, &me, &shower, &hello)?;
        let info = self.save_pairing(&shower, &label, &key)?;
        Ok((info, envelope))
    }

    /// Hallo-Nachricht des anderen Geräts übernehmen. Die Kopplung ist danach angelegt, aber
    /// noch unbestätigt (`confirm_pairing`).
    pub fn complete_pairing(&mut self, hello: &[u8]) -> Result<PairingInfo, CoreError> {
        self.refuse_in_demo("das Koppeln")?;
        let me = self.device_id()?;
        let env = parse(hello)?;
        if env.kind != KIND_HELLO {
            return Err(invalid("Das ist keine Kopplungsnachricht."));
        }
        if env.to != me {
            return Err(invalid(
                "Die Kopplungsnachricht ist für ein anderes Gerät bestimmt.",
            ));
        }
        let pending: Option<(Vec<u8>, Vec<u8>, String, String)> = self
            .conn()
            .query_row(
                "SELECT secret, pair_secret, label, created FROM sync_pairing_pending WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((secret, pair_secret, label, created)) = pending else {
            return Err(invalid(NO_PAIRING_RUNNING));
        };
        if now_secs() - created.parse::<i64>().unwrap_or(0) > PAIRING_VALID_SECS {
            self.cancel_pairing()?;
            return Err(invalid(QR_EXPIRED));
        }
        let plain = open(&pair_key(&pair_secret), &env).map_err(|_| invalid(HELLO_MISMATCH))?;
        let h: Hello = serde_json::from_slice(&plain)
            .map_err(|_| invalid("Die Kopplungsnachricht ist unlesbar."))?;
        if h.device != env.from || h.device == me || !is_device_id(&h.device) {
            return Err(invalid("Die Kopplungsnachricht ist widersprüchlich."));
        }
        let their_public = PublicKey::from(key32(
            &from_hex(&h.public).ok_or_else(|| invalid("Schlüssel unlesbar."))?,
        )?);
        let secret = StaticSecret::from(key32(&secret)?);
        let shared = secret.diffie_hellman(&their_public);
        let key = session_key(shared.as_bytes(), &pair_secret, &me, &h.device);
        let label = clean_name(&h.name).unwrap_or(label);
        let info = self.save_pairing(&h.device, &label, &key)?;
        self.cancel_pairing()?;
        Ok(info)
    }

    /// Neue Kopplung speichern, noch **unbestätigt**. Eine bestätigte Kopplung mit demselben
    /// Gerät wird nie still ersetzt: Wer den QR-Code gesehen hat, könnte sich sonst mit der
    /// Kennung eines gekoppelten Geräts dessen Platz nehmen (Sicherheitsprüfung 14.12.2026,
    /// F-390d4b7093, X-1a498815e6). Neu koppeln heißt: auf beiden Geräten aufheben, dann koppeln.
    /// Eine unbestätigte darf ersetzt werden (über sie ging noch nichts).
    fn save_pairing(
        &mut self,
        peer: &str,
        label: &str,
        key: &[u8; 32],
    ) -> Result<PairingInfo, CoreError> {
        let existing: Option<bool> = self
            .conn()
            .query_row(
                "SELECT confirmed FROM sync_pairing WHERE peer = ?1",
                [peer],
                |r| r.get(0),
            )
            .optional()?;
        if existing == Some(true) {
            return Err(invalid(
                "Mit diesem Gerät besteht schon eine Kopplung. Zum neuen Koppeln die Kopplung zuerst auf beiden Geräten aufheben.",
            ));
        }
        let created = OffsetDateTime::now_utc().to_string();
        self.conn().execute(
            "INSERT INTO sync_pairing(peer, label, key, created, confirmed) VALUES (?1, ?2, ?3, ?4, 0)
             ON CONFLICT(peer) DO UPDATE SET label = excluded.label, key = excluded.key,
                created = excluded.created, confirmed = 0
             WHERE sync_pairing.confirmed = 0",
            params![peer, label.trim(), key.to_vec(), created],
        )?;
        Ok(PairingInfo {
            peer: peer.to_string(),
            label: label.trim().to_string(),
            created,
            check_code: check_code(key),
            last_sync: None,
            confirmed: false,
        })
    }

    /// Die Lehrkraft bestätigt, dass auf beiden Geräten derselbe Prüfcode steht. Erst danach
    /// gehen Pakete an dieses Gerät, und seine Pakete werden übernommen. Bestätigen muss man
    /// auf jedem der beiden Geräte.
    ///
    /// `shown_code` ist der Prüfcode, den die Oberfläche beim Bestätigen angezeigt hat. Bestätigt
    /// wird nur, wenn der gespeicherte Schlüssel noch genau diesen Code ergibt: Eine unbestätigte
    /// Kopplung kann inzwischen durch ein neues Hallo einen anderen Schlüssel bekommen haben, und
    /// die Lehrkraft hätte sonst einen Code bestätigt, den sie nie gesehen hat (Gegenprüfung
    /// 14.12.2026, F3).
    pub fn confirm_pairing(
        &mut self,
        peer: &str,
        shown_code: &str,
    ) -> Result<PairingInfo, CoreError> {
        self.refuse_in_demo("das Koppeln")?;
        let key: Option<Vec<u8>> = self
            .conn()
            .query_row(
                "SELECT key FROM sync_pairing WHERE peer = ?1",
                [peer],
                |r| r.get(0),
            )
            .optional()?;
        let key =
            Zeroizing::new(key.ok_or_else(|| invalid("Mit diesem Gerät besteht keine Kopplung."))?);
        if check_code(&key) != shown_code.trim() {
            return Err(invalid(CHECK_CODE_CHANGED));
        }
        // Nur genau diesen Schlüssel bestätigen (falls er sich zwischendurch ändert)
        let n = self.conn().execute(
            "UPDATE sync_pairing SET confirmed = 1 WHERE peer = ?1 AND key = ?2",
            params![peer, key.as_slice()],
        )?;
        if n == 0 {
            return Err(invalid(CHECK_CODE_CHANGED));
        }
        self.pairings()?
            .into_iter()
            .find(|p| p.peer == peer)
            .ok_or_else(|| invalid("Mit diesem Gerät besteht keine Kopplung."))
    }

    /// Tests: mit dem Prüfcode bestätigen, den das Gerät gerade anzeigt.
    #[cfg(test)]
    pub(crate) fn confirm_shown(&mut self, peer: &str) -> Result<PairingInfo, CoreError> {
        let code = self
            .pairings()?
            .into_iter()
            .find(|p| p.peer == peer)
            .map(|p| p.check_code)
            .unwrap_or_default();
        self.confirm_pairing(peer, &code)
    }

    /// Gekoppelte Geräte (auch unbestätigte, siehe `PairingInfo::confirmed`).
    pub fn pairings(&self) -> Result<Vec<PairingInfo>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT k.peer, k.label, k.key, k.created, p.last_sync, k.confirmed FROM sync_pairing k
                 LEFT JOIN sync_peer p ON p.device = k.peer ORDER BY k.created",
        )?;
        let rows = st
            .query_map([], |r| {
                // Nur für den Prüfcode gelesen; danach überschrieben (Prüfung zeroize, ZA-0004)
                let key: Zeroizing<Vec<u8>> = Zeroizing::new(r.get(2)?);
                Ok(PairingInfo {
                    peer: r.get(0)?,
                    label: r.get(1)?,
                    created: r.get(3)?,
                    check_code: check_code(&key),
                    last_sync: r.get::<_, Option<String>>(4)?.map(|t| rfc3339(&t)),
                    confirmed: r.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Kopplung aufheben (z. B. Gerät verloren). Pakete dieses Geräts werden danach abgelehnt.
    /// Der Abgleichstand mit ihm bleibt: Wird dasselbe Gerät wieder gekoppelt, geht es dort
    /// weiter. Begänne es bei 0, schickte der Partner alles erneut, auch längst hier Gelöschtes
    /// (z. B. nach Löschfrist), und jede abweichende Note käme als Konflikt.
    pub fn unpair(&mut self, peer: &str) -> Result<(), CoreError> {
        self.conn()
            .execute("DELETE FROM sync_pairing WHERE peer = ?1", [peer])?;
        Ok(())
    }

    /// Schlüssel einer **bestätigten** Kopplung. Vor der Bestätigung des Prüfcodes geht nichts
    /// an das Gerät und nichts von ihm wird übernommen: Sonst bekäme, wer den QR-Code zuerst
    /// abfotografiert und antwortet, sofort alle Daten (Sicherheitsprüfung 14.12.2026,
    /// F-5bac5b3e06, F-257eb343df).
    ///
    /// Gelesene Kopie und Ergebnis werden beim Freigeben überschrieben: Der Schlüssel wird bei
    /// jedem Paket und jeder WLAN-Anmeldung neu gelesen (Prüfung zeroize 19.12.2026, ZA-0004).
    fn pairing_key(&self, peer: &str) -> Result<Zeroizing<[u8; 32]>, CoreError> {
        let row: Option<(Vec<u8>, bool)> = self
            .conn()
            .query_row(
                "SELECT key, confirmed FROM sync_pairing WHERE peer = ?1",
                [peer],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (key, confirmed) =
            row.ok_or_else(|| invalid("Mit diesem Gerät besteht keine Kopplung."))?;
        let key = Zeroizing::new(key);
        if !confirmed {
            return Err(invalid(NOT_CONFIRMED));
        }
        Ok(Zeroizing::new(key32(&key)?))
    }

    /// Verschlüsseltes Paket mit allen unbestätigten Änderungen für `peer`.
    pub fn export_sealed(&self, peer: &str) -> Result<Vec<u8>, CoreError> {
        self.refuse_in_demo("der Abgleich")?;
        self.seal_package(&self.export_changes(peer)?)
    }

    /// Paket für seinen Empfänger verschlüsseln.
    pub fn seal_package(&self, pkg: &Package) -> Result<Vec<u8>, CoreError> {
        let key = self.pairing_key(&pkg.to)?;
        seal(&key, KIND_PACKAGE, &pkg.from, &pkg.to, &pkg.to_json()?)
    }

    /// Absender eines verschlüsselten Pakets (ohne es zu öffnen), z. B. um Pakete im Ordner
    /// zuzuordnen.
    pub fn sealed_sender(bytes: &[u8]) -> Result<(String, String), CoreError> {
        let env = parse(bytes)?;
        Ok((env.from, env.to))
    }

    /// Ist das eine Hallo-Nachricht der Kopplung?
    pub fn is_hello(bytes: &[u8]) -> bool {
        parse(bytes).is_ok_and(|e| e.kind == KIND_HELLO)
    }

    /// Verschlüsseltes Paket eines gekoppelten Geräts öffnen und übernehmen.
    pub fn apply_sealed(&mut self, bytes: &[u8]) -> Result<ApplyReport, CoreError> {
        let pkg = self.open_sealed(bytes)?;
        self.apply_changes(&pkg)
    }

    /// Schlüssel einer bestätigten Kopplung. Der WLAN-Weg braucht ihn für die Anmeldung, während
    /// er die Datenbank nicht sperrt.
    pub(crate) fn confirmed_key(&self, peer: &str) -> Result<Zeroizing<[u8; 32]>, CoreError> {
        self.pairing_key(peer)
    }

    /// Verschlüsseltes Paket eines gekoppelten Geräts öffnen und prüfen, ohne etwas zu
    /// übernehmen. So lässt sich die Sicherung erst anlegen, wenn das Paket echt ist
    /// (Sicherheitsprüfung 14.12.2026, F-b2602e584a).
    pub fn open_sealed(&self, bytes: &[u8]) -> Result<Package, CoreError> {
        self.refuse_in_demo("der Abgleich")?;
        let me = self.device_id()?;
        let env = parse(bytes)?;
        if env.kind != KIND_PACKAGE {
            return Err(invalid("Das ist kein Abgleichpaket."));
        }
        if env.to != me {
            return Err(invalid(
                "Das Abgleichpaket ist für ein anderes Gerät bestimmt.",
            ));
        }
        let key = self.pairing_key(&env.from)?;
        let pkg = Package::from_json(&open(&key, &env)?)?;
        if pkg.from != env.from || pkg.to != env.to {
            return Err(invalid("Das Abgleichpaket ist widersprüchlich."));
        }
        Ok(pkg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    struct Two {
        _dir: tempfile::TempDir,
        pc: Store,
        ipad: Store,
    }

    fn two() -> Two {
        let dir = tempfile::tempdir().unwrap();
        let pc = Store::open(&dir.path().join("pc.db"), &[4u8; 32]).unwrap();
        let ipad = Store::open(&dir.path().join("ipad.db"), &[5u8; 32]).unwrap();
        Two {
            _dir: dir,
            pc,
            ipad,
        }
    }

    fn paired() -> Two {
        let mut t = two();
        let qr = t.pc.start_pairing("iPad").unwrap();
        let (_, hello) = t.ipad.accept_pairing(&qr, "Schul-PC").unwrap();
        t.pc.complete_pairing(&hello).unwrap();
        confirm_both(&mut t);
        t
    }

    /// Prüfcode auf beiden Geräten bestätigen.
    fn confirm_both(t: &mut Two) {
        let (pc_id, ipad_id) = (t.pc.device_id().unwrap(), t.ipad.device_id().unwrap());
        t.pc.confirm_shown(&ipad_id).unwrap();
        t.ipad.confirm_shown(&pc_id).unwrap();
    }

    #[test]
    fn ohne_bestaetigten_pruefcode_geht_nichts_hin_und_her() {
        // Sicherheitsprüfung 14.12.2026 (F-5bac5b3e06, F-257eb343df): Wer den QR-Code sieht und
        // zuerst antwortet, bekommt vor der Bestätigung nichts.
        let mut t = two();
        crate::demo::build_unmarked(&mut t.pc, date!(2026 - 11 - 30)).unwrap();
        let qr = t.pc.start_pairing("iPad").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut attacker = Store::open(&dir.path().join("x.db"), &[6u8; 32]).unwrap();
        let (on_attacker, hello) = attacker.accept_pairing(&qr, "PC").unwrap();
        let on_pc = t.pc.complete_pairing(&hello).unwrap();
        assert!(!on_pc.confirmed && !on_attacker.confirmed);
        let att_id = attacker.device_id().unwrap();
        let pc_id = t.pc.device_id().unwrap();
        // kein Paket an das unbestätigte Gerät, keins von ihm
        let err = t.pc.export_sealed(&att_id).unwrap_err().to_string();
        assert!(err.contains("nicht bestätigt"), "{err}");
        assert!(t
            .pc
            .seal_package(&t.pc.export_changes(&att_id).unwrap())
            .is_err());
        assert!(attacker.export_sealed(&pc_id).is_err());
        // Der echte Prüfcode des iPads wäre ein anderer: Die Lehrkraft bestätigt nicht.
        // Bestätigt nur eine Seite, bleibt die andere gesperrt.
        attacker.confirm_shown(&pc_id).unwrap();
        let from_attacker = attacker.export_sealed(&pc_id).unwrap();
        assert!(t.pc.apply_sealed(&from_attacker).is_err());
        assert!(t.pc.export_sealed(&att_id).is_err());
        assert!(!t.pc.pairings().unwrap()[0].confirmed);
        // erst mit der Bestätigung am PC
        assert!(t.pc.confirm_shown(&att_id).unwrap().confirmed);
        assert!(t.pc.apply_sealed(&from_attacker).is_ok());
        assert!(t.pc.export_sealed(&att_id).is_ok());
        assert!(t.pc.confirm_shown("unbekannt").is_err());
    }

    #[test]
    fn bestaetigt_wird_nur_der_angezeigte_pruefcode() {
        // Gegenprüfung 14.12.2026 (F3): Ein neues Hallo kann den Schlüssel einer unbestätigten
        // Kopplung ersetzen, während die Oberfläche noch den alten Prüfcode zeigt.
        let mut t = two();
        let qr = t.pc.start_pairing("iPad").unwrap();
        let (_, hello) = t.ipad.accept_pairing(&qr, "PC").unwrap();
        let shown = t.pc.complete_pairing(&hello).unwrap();
        let ipad_id = t.ipad.device_id().unwrap();
        // neuer Schlüssel für dieselbe Kennung (z. B. zweites Hallo)
        t.pc.conn()
            .execute(
                "UPDATE sync_pairing SET key = ?2 WHERE peer = ?1",
                params![ipad_id, vec![7u8; 32]],
            )
            .unwrap();
        let err =
            t.pc.confirm_pairing(&ipad_id, &shown.check_code)
                .unwrap_err()
                .to_string();
        assert!(err.contains("Prüfcode hat sich geändert"), "{err}");
        assert!(!t.pc.pairings().unwrap()[0].confirmed);
        // mit dem jetzt angezeigten Code geht es
        let now = t.pc.pairings().unwrap()[0].check_code.clone();
        assert_ne!(now, shown.check_code);
        assert!(t.pc.confirm_pairing(&ipad_id, &now).unwrap().confirmed);
    }

    #[test]
    fn bestehende_kopplung_wird_nicht_still_ersetzt() {
        // Sicherheitsprüfung 14.12.2026 (F-390d4b7093, X-1a498815e6)
        let mut t = paired();
        let pc_id = t.pc.device_id().unwrap();
        let ipad_id = t.ipad.device_id().unwrap();
        let key_pc = t.pc.pairing_key(&ipad_id).unwrap();
        let key_ipad = t.ipad.pairing_key(&pc_id).unwrap();
        // Hallo mit der Kennung des gekoppelten iPads (gleiches Gerät, neuer Schlüssel)
        let qr = t.pc.start_pairing("iPad").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut copy = Store::open(&dir.path().join("x.db"), &[5u8; 32]).unwrap();
        copy.conn()
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'device_id'",
                [&ipad_id],
            )
            .unwrap();
        let (_, hello) = copy.accept_pairing(&qr, "PC").unwrap();
        let err = t.pc.complete_pairing(&hello).unwrap_err().to_string();
        assert!(err.contains("schon eine Kopplung"), "{err}");
        assert_eq!(t.pc.pairing_key(&ipad_id).unwrap(), key_pc);
        // QR-Code eines „PCs“ mit der Kennung des gekoppelten PCs am iPad
        let mut fake = Store::open(&dir.path().join("y.db"), &[7u8; 32]).unwrap();
        fake.conn()
            .execute(
                "UPDATE meta SET value = ?1 WHERE key = 'device_id'",
                [&pc_id],
            )
            .unwrap();
        let fake_qr = fake.start_pairing("iPad").unwrap();
        assert!(t.ipad.accept_pairing(&fake_qr, "PC").is_err());
        assert_eq!(t.ipad.pairing_key(&pc_id).unwrap(), key_ipad);
        assert_eq!(t.ipad.pairings().unwrap().len(), 1);
        // Neu koppeln geht über Aufheben auf beiden Seiten
        t.pc.unpair(&ipad_id).unwrap();
        t.ipad.unpair(&pc_id).unwrap();
        let qr = t.pc.start_pairing("iPad").unwrap();
        let (_, hello) = t.ipad.accept_pairing(&qr, "PC").unwrap();
        t.pc.complete_pairing(&hello).unwrap();
        confirm_both(&mut t);
        assert_ne!(t.pc.pairing_key(&ipad_id).unwrap(), key_pc);
    }

    #[test]
    fn letzter_abgleich_als_rfc3339() {
        let now = OffsetDateTime::now_utc();
        let out = rfc3339(&now.to_string());
        assert!(
            out.contains('T') && out.ends_with('Z') && !out.contains('.'),
            "{out}"
        );
        assert_eq!(rfc3339("2026-12-08T10:00:00Z"), "2026-12-08T10:00:00Z");
        // einstellige Stunde (vor 10 Uhr UTC) und zweistellige
        assert_eq!(
            rfc3339("2026-12-14 8:24:31.1039419 +00:00:00"),
            "2026-12-14T08:24:31Z"
        );
        assert_eq!(
            rfc3339("2026-12-14 13:05:00.5 +00:00:00"),
            "2026-12-14T13:05:00Z"
        );
        assert_eq!(rfc3339("kaputt"), "kaputt");
    }

    #[test]
    fn geraetenamen_kommen_beim_koppeln_mit() {
        let mut t = two();
        t.pc.set_device_name("PC").unwrap();
        t.ipad
            .set_device_name(
                " iPhone
",
            )
            .unwrap();
        assert_eq!(t.ipad.device_name().unwrap().as_deref(), Some("iPhone"));
        let qr = t.pc.start_pairing("anderes Gerät").unwrap();
        assert!(qr
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == ':' || c == '-'));
        let (on_phone, hello) = t.ipad.accept_pairing(&qr, "egal").unwrap();
        let on_pc = t.pc.complete_pairing(&hello).unwrap();
        assert_eq!(on_phone.label, "PC");
        assert_eq!(on_pc.label, "iPhone");
        assert_eq!(on_phone.check_code, on_pc.check_code);
        // ohne Namen bleibt es beim angegebenen
        t.pc.set_device_name("").unwrap();
        assert_eq!(t.pc.device_name().unwrap(), None);
    }

    #[test]
    fn kopplung_ergibt_denselben_schluessel() {
        let mut t = two();
        let qr = t.pc.start_pairing("iPad").unwrap();
        assert!(qr.starts_with("NOKUS-PAIR:1:"));
        // QR-tauglich: nur Großbuchstaben, Ziffern und Trennzeichen
        assert!(qr
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == ':' || c == '-'));
        let (on_ipad, hello) = t.ipad.accept_pairing(&qr, "Schul-PC").unwrap();
        let on_pc = t.pc.complete_pairing(&hello).unwrap();
        assert_eq!(on_ipad.check_code, on_pc.check_code);
        assert_eq!(on_ipad.peer, t.pc.device_id().unwrap());
        assert_eq!(on_pc.peer, t.ipad.device_id().unwrap());
        assert_eq!(on_pc.label, "iPad");
        confirm_both(&mut t);
        assert_eq!(
            t.pc.pairing_key(&on_pc.peer).unwrap(),
            t.ipad.pairing_key(&on_ipad.peer).unwrap()
        );
        assert_eq!(t.pc.pairings().unwrap().len(), 1);
        // QR-Code ist verbraucht
        assert!(t.pc.complete_pairing(&hello).is_err());
    }

    #[test]
    fn abgleich_ueber_verschluesselte_pakete() {
        let mut t = paired();
        crate::demo::build_unmarked(&mut t.ipad, date!(2026 - 11 - 30)).unwrap();
        let pc_id = t.pc.device_id().unwrap();
        let ipad_id = t.ipad.device_id().unwrap();
        let sealed = t.ipad.export_sealed(&pc_id).unwrap();
        // Inhalt ist nicht lesbar: kein Name, kein Lerngruppenname im Klartext
        let text = String::from_utf8_lossy(&sealed);
        assert!(
            !text.contains("school_year") && !text.contains("Q2 GE") && !text.contains("Notenbuch")
        );
        assert_eq!(
            Store::sealed_sender(&sealed).unwrap(),
            (ipad_id.clone(), pc_id.clone())
        );
        let rep = t.pc.apply_sealed(&sealed).unwrap();
        assert!(rep.rows > 1000);
        let back = t.pc.export_sealed(&ipad_id).unwrap();
        t.ipad.apply_sealed(&back).unwrap();
        assert!(t.ipad.export_changes(&pc_id).unwrap().is_empty());
    }

    #[test]
    fn veraenderte_pakete_werden_abgelehnt() {
        let mut t = paired();
        let pc_id = t.pc.device_id().unwrap();
        crate::demo::build_unmarked(&mut t.ipad, date!(2026 - 11 - 30)).unwrap();
        let sealed = t.ipad.export_sealed(&pc_id).unwrap();
        // ein Bit im verschlüsselten Teil
        let mut bad = sealed.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(t.pc.apply_sealed(&bad).is_err());
        // Kopf verändert (Art, Absender)
        let mut bad = sealed.clone();
        bad[4] = KIND_HELLO;
        assert!(t.pc.apply_sealed(&bad).is_err());
        let mut bad = sealed.clone();
        bad[10] = if bad[10] == b'a' { b'b' } else { b'a' };
        assert!(t.pc.apply_sealed(&bad).is_err());
        // abgeschnitten, Unsinn
        assert!(t.pc.apply_sealed(&sealed[..30]).is_err());
        assert!(t.pc.apply_sealed(b"hallo").is_err());
        // unverändert klappt es
        assert!(t.pc.apply_sealed(&sealed).is_ok());
    }

    #[test]
    fn fremdes_geraet_kommt_nicht_hinein() {
        let mut t = paired();
        let pc_id = t.pc.device_id().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut stranger = Store::open(&dir.path().join("x.db"), &[6u8; 32]).unwrap();

        // Ohne Kopplung kein Paket
        assert!(stranger.export_sealed(&pc_id).is_err());
        // Eigene Kopplung mit erfundenem Code: Hallo passt nicht zum angezeigten QR-Code
        let qr = t.pc.start_pairing("iPad 2").unwrap();
        let mut parts: Vec<String> = qr.split(':').map(String::from).collect();
        parts[4] = "00".repeat(32);
        let (_, hello) = stranger.accept_pairing(&parts.join(":"), "PC").unwrap();
        assert!(t.pc.complete_pairing(&hello).is_err());
        assert_eq!(t.pc.pairings().unwrap().len(), 1);
        // Paket an das falsche Gerät
        let ipad_id = t.ipad.device_id().unwrap();
        let sealed = t.pc.export_sealed(&ipad_id).unwrap();
        assert!(stranger.apply_sealed(&sealed).is_err());
    }

    #[test]
    fn abgelaufener_code_und_aufgehobene_kopplung() {
        let mut t = two();
        let qr = t.pc.start_pairing("iPad").unwrap();
        let (_, hello) = t.ipad.accept_pairing(&qr, "PC").unwrap();
        t.pc.conn()
            .execute("UPDATE sync_pairing_pending SET created = '0'", [])
            .unwrap();
        assert!(t.pc.complete_pairing(&hello).is_err());

        let mut t = paired();
        let pc_id = t.pc.device_id().unwrap();
        let ipad_id = t.ipad.device_id().unwrap();
        let sealed = t.ipad.export_sealed(&pc_id).unwrap();
        t.pc.unpair(&ipad_id).unwrap();
        assert!(t.pc.pairings().unwrap().is_empty());
        assert!(t.pc.apply_sealed(&sealed).is_err());
        // neu koppeln (vorher auch am iPad aufheben): alte Pakete passen nicht mehr
        t.ipad.unpair(&pc_id).unwrap();
        let qr = t.pc.start_pairing("iPad").unwrap();
        let (_, hello) = t.ipad.accept_pairing(&qr, "PC").unwrap();
        t.pc.complete_pairing(&hello).unwrap();
        confirm_both(&mut t);
        assert!(t.pc.apply_sealed(&sealed).is_err());
        assert!(t
            .pc
            .apply_sealed(&t.ipad.export_sealed(&pc_id).unwrap())
            .is_ok());
    }

    #[test]
    fn falsche_codes() {
        let mut t = two();
        assert!(t.ipad.accept_pairing("hallo", "PC").is_err());
        assert!(t.ipad.accept_pairing("NOKUS-PAIR:2:a:b:c", "PC").is_err());
        let own = t.ipad.start_pairing("x").unwrap();
        assert!(t.ipad.accept_pairing(&own, "PC").is_err());
        assert!(t.pc.complete_pairing(b"NKS1").is_err());
    }
}
