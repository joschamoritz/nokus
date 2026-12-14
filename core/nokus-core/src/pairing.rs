//! Kopplung zweier Geräte und Verschlüsselung der Abgleichpakete (Sync.md, Abschnitt 6).
//!
//! **Kopplung:** Das eine Gerät (meist der PC) zeigt einen QR-Code mit seiner Gerätekennung,
//! einem öffentlichen X25519-Schlüssel und einem einmaligen Kopplungsgeheimnis. Das andere Gerät
//! scannt ihn, erzeugt ein eigenes Schlüsselpaar und schickt über den gewählten Weg (Ordner oder
//! WLAN) eine **Hallo-Nachricht** mit seinem öffentlichen Schlüssel zurück. Die Nachricht ist mit
//! dem Kopplungsgeheimnis verschlüsselt; nur wer den QR-Code gesehen hat, kann sie erzeugen.
//! Beide berechnen daraus denselben Schlüssel, ohne dass er übertragen wird.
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

use crate::replica::{ApplyReport, Package};
use crate::store::{to_hex, Store};
use crate::CoreError;

const MAGIC: &[u8; 4] = b"NKS1";
const KIND_HELLO: u8 = 1;
const KIND_PACKAGE: u8 = 2;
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

    /// Hallo-Nachricht des anderen Geräts übernehmen und die Kopplung abschließen.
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
            return Err(invalid(
                "Hier läuft keine Kopplung. Bitte den QR-Code neu anzeigen.",
            ));
        };
        if now_secs() - created.parse::<i64>().unwrap_or(0) > PAIRING_VALID_SECS {
            self.cancel_pairing()?;
            return Err(invalid(
                "Der QR-Code ist abgelaufen. Bitte neu anzeigen und erneut scannen.",
            ));
        }
        let plain = open(&pair_key(&pair_secret), &env)
            .map_err(|_| invalid("Die Kopplungsnachricht passt nicht zum angezeigten QR-Code."))?;
        let h: Hello = serde_json::from_slice(&plain)
            .map_err(|_| invalid("Die Kopplungsnachricht ist unlesbar."))?;
        if h.device != env.from || h.device == me {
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

    fn save_pairing(
        &mut self,
        peer: &str,
        label: &str,
        key: &[u8; 32],
    ) -> Result<PairingInfo, CoreError> {
        let created = OffsetDateTime::now_utc().to_string();
        self.conn().execute(
            "INSERT INTO sync_pairing(peer, label, key, created) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(peer) DO UPDATE SET label = excluded.label, key = excluded.key,
                created = excluded.created",
            params![peer, label.trim(), key.to_vec(), created],
        )?;
        Ok(PairingInfo {
            peer: peer.to_string(),
            label: label.trim().to_string(),
            created,
            check_code: check_code(key),
            last_sync: None,
        })
    }

    /// Gekoppelte Geräte.
    pub fn pairings(&self) -> Result<Vec<PairingInfo>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT k.peer, k.label, k.key, k.created, p.last_sync FROM sync_pairing k
                 LEFT JOIN sync_peer p ON p.device = k.peer ORDER BY k.created",
        )?;
        let rows = st
            .query_map([], |r| {
                let key: Vec<u8> = r.get(2)?;
                Ok(PairingInfo {
                    peer: r.get(0)?,
                    label: r.get(1)?,
                    created: r.get(3)?,
                    check_code: check_code(&key),
                    last_sync: r.get::<_, Option<String>>(4)?.map(|t| rfc3339(&t)),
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

    fn pairing_key(&self, peer: &str) -> Result<[u8; 32], CoreError> {
        let key: Option<Vec<u8>> = self
            .conn()
            .query_row(
                "SELECT key FROM sync_pairing WHERE peer = ?1",
                [peer],
                |r| r.get(0),
            )
            .optional()?;
        key32(&key.ok_or_else(|| invalid("Mit diesem Gerät besteht keine Kopplung."))?)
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
        self.apply_changes(&pkg)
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
        t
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
        // neu koppeln: alte Pakete passen nicht mehr
        let qr = t.pc.start_pairing("iPad").unwrap();
        let (_, hello) = t.ipad.accept_pairing(&qr, "PC").unwrap();
        t.pc.complete_pairing(&hello).unwrap();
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
