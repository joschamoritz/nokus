//! Selbstdokumentation für die Genehmigung nach § 2 Abs. 2 VO-DV I: eine Anlage mit den Angaben
//! eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO), ausgefüllt mit dem
//! tatsächlichen Stand der App (Datenarten, Geräte, Abgleichweg, Schutzmaßnahmen, Fristen).
//!
//! Name der Lehrkraft, Schule, Ort sowie Eigentum und Bezeichnung der Geräte trägt die Lehrkraft
//! einmal ein (abgeglichene Einstellungen, Schlüssel unten); was fehlt, bleibt als Zeile zum
//! Ausfüllen. Maßgeblich ist das Formular der Schule; dies ist die Anlage dazu.

use rusqlite::OptionalExtension;
use serde::Serialize;
use time::Date;

use crate::store::Store;
use crate::CoreError;

const NO_SYNC: &str = "Kein Abgleich. Die Daten liegen nur auf diesem Gerät; Sicherungen erstellt die Lehrkraft als passwortverschlüsselte Datei.";

const ICLOUD_SYNC: &str = "Abgleich zwischen iPad und iPhone über die private iCloud-Datenbank (CloudKit) der Lehrkraft bei Apple. Dort liegen nur Ende-zu-Ende verschlüsselte Pakete (X25519, XChaCha20-Poly1305); der Schlüssel entsteht beim Koppeln auf den Geräten und verlässt sie nicht, Apple kann die Pakete nicht lesen. Apple erhält Verbindungs- und Kontodaten (Apple-ID, Zeitpunkt und Größe der Pakete); Speicherorte können außerhalb der EU liegen. Beim Ausschalten von iCloud und bei „Alles löschen“ entfernt NoKuS die Pakete aus iCloud.";

/// Was nur das Gerät weiß, auf dem die Dokumentation entsteht.
#[derive(Debug, Clone)]
pub struct SelfDocInput {
    /// „iPad“ oder „PC (Windows)“
    pub device: String,
    /// "off", "wlan" oder "folder"
    pub sync_mode: String,
    /// Bei "folder": vermuteter Dienst (z. B. „iCloud Drive“), sonst leer
    pub cloud_service: String,
    /// Abgleich zwischen iPad und iPhone über iCloud (CloudKit) eingeschaltet – zusätzlich zu
    /// `sync_mode`, der den Weg zum PC beschreibt. Am PC immer `false`.
    pub cloudkit: bool,
    /// App-Sperre nach Minuten (iPad); None am PC (Windows-Anmeldung)
    pub lock_minutes: Option<u32>,
    /// Nur PC: App-Sperre mit Windows Hello nach Minuten ohne Eingabe; None = aus oder Windows
    /// Hello nicht eingerichtet (Datenschutzprüfung 20.12.2026, S5)
    pub hello_minutes: Option<u32>,
    pub today: Date,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DocSection {
    pub heading: String,
    pub paragraphs: Vec<String>,
    /// zweispaltige Tabelle (links, rechts)
    pub rows: Vec<(String, String)>,
    /// Text nach der Tabelle
    pub after: Vec<String>,
    /// Punkte zum Abhaken (vom Gerät nicht prüfbar, bestätigt die Lehrkraft)
    pub checklist: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SelfDoc {
    pub title: String,
    pub subtitle: String,
    pub sections: Vec<DocSection>,
    pub footer: String,
    /// Geräte, deren Eigentum und Bezeichnung sich eintragen lassen (dieses zuerst)
    pub devices: Vec<DocDevice>,
}

/// Ein Gerät in Abschnitt 6 mit den Schlüsseln seiner Angaben.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DocDevice {
    pub label: String,
    /// Einstellung „Eigentum“: `privat` / `dienstlich` / leer
    pub owner_key: String,
    pub owner: String,
    /// Einstellung „Bezeichnung“ (z. B. „iPad Air, Seriennr. …“)
    pub name_key: String,
    pub name: String,
}

/// Einstellungen der Selbstdokumentation (abgeglichen).
pub const KEY_TEACHER: &str = "selfdoc_teacher";
pub const KEY_SCHOOL: &str = "selfdoc_school";
pub const KEY_PLACE: &str = "selfdoc_place";
/// Datenschutzbeauftragte/r der Schule (Art. 30 Abs. 1 Buchst. a DSGVO, Datenschutzprüfung
/// 20.12.2026, S1)
pub const KEY_DPO: &str = "selfdoc_dpo";

fn owner_key(device: &str) -> String {
    format!("device_owner:{device}")
}

fn name_key(device: &str) -> String {
    format!("device_name:{device}")
}

const BLANK: &str = "______________________________";

fn owner_line(owner: &str, name: &str) -> String {
    let (p, d) = match owner {
        "privat" => ("☒", "☐"),
        "dienstlich" => ("☐", "☒"),
        _ => ("☐", "☐"),
    };
    let name = if name.is_empty() {
        "____________"
    } else {
        name
    };
    format!("Eigentum: {p} privat  {d} dienstlich    Bezeichnung: {name}")
}

fn section(heading: &str) -> DocSection {
    DocSection {
        heading: heading.into(),
        paragraphs: vec![],
        rows: vec![],
        after: vec![],
        checklist: vec![],
    }
}

fn de(d: Date) -> String {
    format!("{:02}.{:02}.{}", d.day(), u8::from(d.month()), d.year())
}

impl Store {
    fn count(&self, sql: &str) -> Result<i64, CoreError> {
        Ok(self.conn().query_row(sql, [], |r| r.get(0))?)
    }

    /// Selbstdokumentation mit dem aktuellen Stand.
    pub fn self_documentation(&self, input: &SelfDocInput) -> Result<SelfDoc, CoreError> {
        let year = self.current_school_year(input.today, None)?;
        let courses = match &year {
            Some(y) => self.courses(y.id)?,
            None => vec![],
        };
        let persons = match &year {
            Some(y) => self.conn().query_row(
                "SELECT count(DISTINCT m.person) FROM membership m JOIN course c ON c.id = m.course
                 WHERE c.school_year = ?1",
                [y.id.to_string()],
                |r| r.get::<_, i64>(0),
            )?,
            None => 0,
        };
        let with_gender = self.count("SELECT count(*) FROM person WHERE gender <> ''")?;
        let with_n42 =
            self.count("SELECT count(*) FROM person WHERE source_ref LIKE 'noten42:%'")?;
        let comments = self.count("SELECT count(*) FROM impression WHERE comment <> ''")?;
        let webuntis = self.setting(crate::settings::WEBUNTIS_LINK)?.is_some();
        let pairings = self.pairings()?;
        let obsidian: Option<String> = self
            .conn()
            .query_row(
                "SELECT obsidian_name FROM course WHERE obsidian_name <> '' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let notes = self.count("SELECT count(*) FROM person_note")?;
        let codes = self.count("SELECT count(*) FROM membership WHERE permanent_code <> ''")?;
        let get =
            |k: &str| -> Result<String, CoreError> { Ok(self.setting(k)?.unwrap_or_default()) };
        let or_blank = |v: String| if v.is_empty() { BLANK.to_string() } else { v };
        let teacher = get(KEY_TEACHER)?;
        let school = get(KEY_SCHOOL)?;
        let place = get(KEY_PLACE)?;
        let dpo = get(KEY_DPO)?;
        let this = self.device_id()?;
        let mut devices = vec![DocDevice {
            label: format!("{} (dieses Gerät)", input.device),
            owner_key: owner_key(&this),
            owner: get(&owner_key(&this))?,
            name_key: name_key(&this),
            name: get(&name_key(&this))?,
        }];
        for p in &pairings {
            devices.push(DocDevice {
                label: format!("{} (gekoppelt, Prüfcode {})", p.label, p.check_code),
                owner_key: owner_key(&p.peer),
                owner: get(&owner_key(&p.peer))?,
                name_key: name_key(&p.peer),
                name: get(&name_key(&p.peer))?,
            });
        }

        // Niedersachsen: Erlass zu privaten IT-Systemen (PDVLKRdErl) statt VO-DV I
        let ni = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "NI");
        // Bayern: Anzeige nach VollzBek DS – Schulen Nr. 3.2.4 statt Genehmigung
        let by = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "BY");
        // Baden-Württemberg: Genehmigung nach VwV Datenschutz an öffentlichen Schulen Nr. 1.13.1
        // und Anlage 1, mit Pflichtvorlage des Kultusministeriums
        let bw = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "BW");
        // Hessen: Antrag auf schriftliche Genehmigung nach § 20 Abs. 2 SchDSV (Zweck + Zusicherung
        // der technisch-organisatorischen Maßnahmen), Datensatz nach Anlage 1 Teil A Nr. 6
        let he = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "HE");
        // Rheinland-Pfalz: Genehmigung im Einzelfall nach § 89 Abs. 4 ÜSchO, mit Einverständnis
        // zur Kontrolle des Geräts wie bei dienstlichen Geräten
        let rp = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "RP");
        // Saarland: SchulwDSG und SchulwDSV regeln private Geräte der Lehrkräfte nicht eigens;
        // die Anlage dient der Abstimmung mit der Schulleitung als Verantwortlicher (§ 10 SchulwDSG)
        let sl = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "SL");
        // Sachsen: Erlaubnis durch die unterschriebene Erklärung nach Anlage 4 (VwV
        // Schuldatenschutz V.5 a); Speichern auf privaten Geräten nur mit Ausnahme des LaSuB (V.4 b)
        let sn = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "SN");
        // Schleswig-Holstein: schriftliche Genehmigung der Schulleitung auf Antrag mit Zusicherungen
        // (§ 14 Abs. 1, 2 SchulDSVO), wirksam vier Jahre; keine Cloud-Dienste (§ 14 Abs. 6)
        let sh = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "SH");
        // Thüringen: schriftliche Genehmigung der Schulleitung nach Verwaltungsvorschrift vom
        // 05.05.2000 (nur über TLfDI-FAQ belegt, Wortlaut nicht öffentlich); Lehrkräfte gewährleisten
        // die Maßnahmen nach Art. 24, 32 DSGVO und weisen sie auf Verlangen nach (§ 136 Abs. 6 ThürSchulO)
        let th = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "TH");
        // Brandenburg: private Geräte nur mit dokumentierter Gestattung der Schulleitung
        // (§ 4 Abs. 1 Satz 2, § 5 Abs. 1 DSV), widerruflich (§ 5 Abs. 2)
        let bb = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "BB");
        // Berlin: private Geräte nur mit Gestattung der Schulleitung nach schriftlicher
        // Verpflichtung (§ 64 Abs. 2 Satz 5 SchulG), nur ohne dienstliches Gerät und im
        // Einvernehmen mit der Schulaufsicht (§ 17 Abs. 5 SchuldatenV)
        let be = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "BE");
        // Hamburg: keine Genehmigung im Gesetz; private Geräte zulässig bei sachlichem Grund und
        // erforderlichen Sicherheitsmaßnahmen (§ 98 Abs. 5 HmbSG); Einzelheiten regelt eine
        // Verwaltungsvorschrift (§ 3 Abs. 4 Schul-Datenschutzverordnung), nicht eingesehen
        let hh = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "HH");
        // Bremen: keine Genehmigung; private Geräte zulässig nach schriftlicher Verpflichtung
        // und Einverständnis mit der Überwachung durch die Datenschutzbeauftragten, Löschung
        // spätestens nach dem Ende des nächsten Schuljahres (§ 4 Abs. 2 BremSchulDSG)
        let hb = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "HB");
        // Mecklenburg-Vorpommern: private Geräte grundsätzlich unzulässig; Erlaubnis der
        // Schulleitung nur im Ausnahmefall, begründet und dokumentiert (§ 7 Abs. 1 SchulDSVO M-V),
        // Daten nach Anlage 2 Nr. I, Anzeige an die untere Schulbehörde (§ 7 Abs. 3)
        let mv = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "MV");
        // Sachsen-Anhalt: automatisierte Verarbeitung nur auf dienstlichen digitalen Endgeräten
        // (§ 84a Abs. 5 Satz 2 SchulG LSA); private Geräte kann die Schule nur Schülerinnen und
        // Schülern gestatten (Satz 3). Digitale Notenbücher mit Zwei-Faktor-Authentisierung und
        // ohne Speicherung auf dem Gerät (Abs. 6). Die Anlage dient der Abstimmung.
        let st = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == "ST");
        // Ohne Bundesland: keine Landesnorm; neutrale Fassung, alles mit der Schulleitung klären
        let xx = year
            .as_ref()
            .is_some_and(|y| crate::laender::code(&y.land) == crate::laender::OHNE_LAND);
        let ipad = input.lock_minutes.is_some();

        let mut sections = Vec::new();

        let mut s = section(if by {
            "1. Angaben zur Anzeige"
        } else if sl || st {
            "1. Angaben zur Abstimmung mit der Schulleitung"
        } else if sn || mv {
            "1. Angaben zur Erlaubnis"
        } else if bb {
            "1. Angaben zur Gestattung"
        } else if hh || hb {
            "1. Angaben zur Verpflichtungserklärung und Nutzung"
        } else if xx {
            "1. Angaben zur Abstimmung mit der Schulleitung"
        } else {
            "1. Angaben zur Genehmigung"
        });
        if by {
            s.paragraphs.push("Anlage zur Anzeige eines dienstlich genutzten privaten Endgeräts an die Schule (VollzBek DS – Schulen Nr. 3.2.4). Private Endgeräte sind nur ausnahmsweise zulässig, „soweit kein geeignetes schulisches Endgerät zur Verfügung steht“. Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
        } else if bw {
            s.paragraphs.push("Anlage zur Genehmigung der Verarbeitung personenbezogener Daten auf einem privaten Datenverarbeitungsgerät durch die Schulleitung (VwV Datenschutz an öffentlichen Schulen Nr. 1.13.1, Anlage 1): Übersicht der verwendeten Hard- und Software und Bestätigung der technischen und organisatorischen Maßnahmen. Sie enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("Wichtig: Für die Genehmigung stellt das Kultusministerium eine Vorlage bereit (it.kultus-bw.de), „die von den Schulen zu verwenden ist“ (Anlage 1). Diese Selbstdokumentation ersetzt sie nicht, sondern ergänzt sie. Vorher verpflichtest du dich schriftlich zur Beachtung der Hinweise der Anlage 1.".into());
        } else if he {
            s.paragraphs.push("Anlage zum Antrag auf schriftliche Genehmigung der Verarbeitung personenbezogener Daten auf privaten Endgeräten durch die Schulleiterin oder den Schulleiter (§ 20 Abs. 2 SchDSV). Der Antrag muss den Zweck der Datenverarbeitung beschreiben (Abschnitt 2) und geeignete technisch-organisatorische Maßnahmen nach Art. 25 und 32 DSGVO zusichern (Abschnitt 8). Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
        } else if rp {
            s.paragraphs.push("Anlage zur Genehmigung der Verwendung personenbezogener Daten auf einem privateigenen Datenverarbeitungsgerät zu dienstlichen Zwecken durch die Schulleiterin oder den Schulleiter im Einzelfall (§ 89 Abs. 4 ÜSchO). Voraussetzungen sind außerdem das Einverständnis, dass das Gerät unter den gleichen Bedingungen wie dienstliche Geräte kontrolliert werden kann (Abschnitt 6), und dass den Belangen des Datenschutzes Rechnung getragen ist (Abschnitt 8). Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
        } else if sl {
            s.paragraphs.push("Anlage zur Abstimmung mit der Schulleitung über die Verarbeitung personenbezogener Daten auf einem privaten Gerät. Das Schulwesen-Datenschutzgesetz und die Schulwesen-Datenschutzverordnung enthalten keine eigene Genehmigungsregel für private Geräte von Lehrkräften. Verantwortlich bleibt die Schule; sie stellt sicher, dass die Lehrkräfte die eingeführten Schutzmaßnahmen kennen (§ 10 SchulwDSG). Gibt es an der Schule eine Dienstanweisung oder ein Formular für private Geräte, gilt dieses. Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
        } else if sn {
            s.paragraphs.push("Anlage zur Erlaubnis der Verwendung privater Datenverarbeitungsgeräte (VwV Schuldatenschutz V.5 a). Erlaubt ist die Verarbeitung personenbezogener Daten von Schülerinnen und Schülern auf privaten Geräten, wenn die Lehrkraft die Erklärung zum Datenschutz in der Schule nach Anlage 4 unterzeichnet; diese Anlage ersetzt die Erklärung nicht. Sie enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("Achtung: „Die Speicherung personenbezogener Daten auf privaten Datenverarbeitungsgeräten ist gestattet, wenn sie während eines Verarbeitungsvorgangs als temporäre Zwischenspeicherung aus technischen Gründen zwingend erforderlich ist; im Übrigen ist sie unzulässig.“ Ausnahmen lässt nur das Landesamt für Schule und Bildung im Einzelfall zu (V.4 b). NoKuS speichert seine Datenbank auf dem Gerät selbst. Auf einem privaten iPad oder PC brauchst du daher eine Ausnahme des Landesamtes; diese Anlage kann dem Antrag beiliegen. Auf einem dienstlichen Gerät gelten die Regeln der Schule.".into());
        } else if sh {
            s.paragraphs.push("Anlage zum Antrag auf schriftliche Genehmigung des Einsatzes eines privaten informationstechnischen Geräts durch die Schulleiterin oder den Schulleiter (§ 14 Abs. 1 SchulDSVO). Ein privates Gerät ist nur zulässig, wenn kein dienstlich bereitgestelltes Gerät zur Verfügung steht. Die Genehmigung ist auf Antrag zu erteilen, wenn die Lehrkraft die Zusicherungen nach § 14 Abs. 2 Nr. 1 SchulDSVO schriftlich abgibt (Abschnitt 6), Geräte und Programme genau bezeichnet (Abschnitt 6) und diese die Maßnahmen nach Art. 32 DSGVO gewährleisten (Abschnitt 8). Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("NoKuS ist ein lokal installiertes digitales Notizbuch im Sinne von § 13 Abs. 3 SchulDSVO: Die Daten liegen verschlüsselt auf dem Gerät, ohne Auftragsverarbeitung und ohne Server. Die Genehmigung endet vier Jahre nach Ablauf des Schuljahres, in dem sie erteilt wurde (§ 14 Abs. 3 SchulDSVO), und erlischt, sobald ein dienstliches Gerät bereitgestellt wird (§ 14 Abs. 7).".into());
        } else if hh {
            s.paragraphs.push("Anlage zur Dokumentation der Nutzung eines privaten digitalen Endgeräts für die Verarbeitung personenbezogener Daten (§ 98 Abs. 5 HmbSG). Vorrangig „sollen“ die dienstlichen Endgeräte und Verfahren der Behörde genutzt werden. Private Endgeräte dürfen genutzt werden, „wenn sachliche Gründe vorliegen, den datenschutzrechtlichen Bestimmungen entsprochen wird und insbesondere die erforderlichen Datensicherheitsmaßnahmen zum Schutz der Daten vor unbefugtem Zugriff ergriffen werden“ (Abschnitte 2, 6 und 8). Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("Einzelheiten regelt die Richtlinie zur Verwendung privater Datenverarbeitungsgeräte (z. B. Personalcomputer) für dienstliche Verarbeitung personenbezogener Daten durch Lehrkräfte außerhalb von Diensträumen vom 1. Juli 1997 (MBlSchul 1997 S. 65; Verwaltungsvorschrift nach § 3 Abs. 4 Schul-Datenschutzverordnung). Danach „gilt“ die Verwendung außerhalb von Diensträumen „als genehmigt“, wenn der Datenrahmen (Nr. 2) und die Auflagen zur Datensicherheit (Nr. 3) eingehalten sind und du die Verpflichtungserklärung abgegeben hast: Das Formular gibt es im Schulbüro; es ist ausgefüllt und unterschrieben „gegen Empfangsbestätigung dort abzugeben. Erst mit der Aushändigung der Empfangsbestätigung gilt die Verwendung eines privaten Datenverarbeitungsgerätes als genehmigt“ (Nr. 5). Diese Anlage ersetzt die Verpflichtungserklärung nicht.".into());
            s.paragraphs.push("Achtung: „Die Verwendung privater Datenverarbeitungsgeräte von Bediensteten für die Verarbeitung personenbezogener Daten in Diensträumen ist grundsätzlich unzulässig“; im Einzelfall kann sie genehmigt werden, wenn Besonderheiten der Aufgabenstellung sie rechtfertigen (Nr. 6 der Richtlinie). Willst du NoKuS auf dem privaten Gerät auch in der Schule nutzen, etwa für Fehlzeiten im Unterricht, brauchst du dafür eine Einzelgenehmigung; frag die Schulleitung nach dem Weg. Die Richtlinie stammt von 1997 (vor der DSGVO) und steht laut Landesrecht Hamburg weiter in Kraft.".into());
        } else if hb {
            s.paragraphs.push("Anlage zur Dokumentation der Nutzung eines privaten Datenverarbeitungsgeräts für die Verarbeitung personenbezogener Daten von Schülerinnen und Schülern (§ 4 Abs. 2 BremSchulDSG). Eine Genehmigung der Schulleitung sieht das Gesetz nicht vor. Lehrkräfte, „die sich schriftlich zur Beachtung der datenschutzrechtlichen Vorschriften verpflichtet und sich mit der Überwachung durch den behördlichen Datenschutzbeauftragten und den Landesbeauftragten für den Datenschutz einverstanden erklärt haben, dürfen zur Erfüllung ihrer Aufgaben private Datenverarbeitungsgeräte zur Verarbeitung personenbezogener Daten von Schülerinnen und Schülern verwenden“. Du stellst sicher, dass die Daten vor dem Zugriff Dritter geschützt sind (Abschnitt 8) und spätestens nach dem Ende des jeweils nächsten Schuljahres gelöscht werden (Abschnitt 9). Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("Diese Anlage ersetzt die schriftliche Verpflichtung nicht. Gibt es an der Schule ein Formular dafür, gilt dieses; sonst gibst du die Verpflichtung mit der Unterschrift unten ab.".into());
        } else if mv {
            s.paragraphs.push("Anlage zum Antrag auf Erlaubnis der Verarbeitung personenbezogener Daten von Schülerinnen und Schülern auf einer privaten Datenverarbeitungsanlage durch die Schulleitung (§ 7 Abs. 1 SchulDSVO M-V). „Die Nutzung von privaten Datenverarbeitungsanlagen ist grundsätzlich nicht zulässig.“ Die Schulleitung als verantwortliche Stelle „kann im Ausnahmefall die Erlaubnis erteilen“; die Erlaubnis „ist zu begründen und zu dokumentieren“. Die Schule zeigt die Verwendung privater Anlagen der unteren Schulbehörde an (§ 7 Abs. 3). Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS; das Verzeichnis der Schule muss vor Beginn der Verarbeitung eingerichtet sein (§ 7 Abs. 2).".into());
            s.paragraphs.push("Achtung: Lehrkräfte „sollen“ personenbezogene Daten „unter Nutzung der durch den Schulträger zur Verfügung gestellten Systeme verarbeiten“ (§ 70 Abs. 6 SchulG M-V). Ist die Verarbeitung mit Anlagen des Schulträgers in der Schule möglich, „steht dies der Nutzung von privaten Datenverarbeitungsanlagen entgegen“ (§ 7 Abs. 2 SchulDSVO M-V). Ohne Erlaubnis darfst du NoKuS auf einem privaten Gerät nicht nutzen.".into());
        } else if st {
            s.paragraphs.push("Anlage zur Abstimmung mit der Schulleitung über den Einsatz von NoKuS (§ 84a Abs. 5 und 6 SchulG LSA). Soweit personenbezogene Daten automatisiert verarbeitet werden, „sind innerhalb und außerhalb der Schule die für diese Zwecke zur Verfügung gestellten dienstlichen digitalen Endgeräte zu nutzen“ (§ 84a Abs. 5 Satz 2 SchulG LSA). Eine Gestattung privater Endgeräte sieht das Gesetz nur für Schülerinnen und Schüler vor (Satz 3). Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("Achtung: Auf einem privaten Gerät darfst du NoKuS in Sachsen-Anhalt nicht nutzen. Digitale Notenbücher dürfen außerdem nur geführt werden, wenn unter anderem der Identitätsnachweis mit Zwei-Faktor-Authentisierung erfolgt und die Daten „nicht auf den informationstechnischen Geräten im Sinne des Absatzes 5 oder außerhalb des digitalen Unterrichtsdokumentationssystems gespeichert werden“ (§ 84a Abs. 6 Satz 1 Nr. 3 und 4 SchulG LSA). NoKuS speichert die Daten verschlüsselt auf dem Gerät selbst. Ob Absatz 6 auch für deine eigenen Aufzeichnungen gilt, klärt die Schulleitung, bevor du NoKuS auf einem dienstlichen Gerät nutzt.".into());
        } else if be {
            s.paragraphs.push("Anlage zum Antrag auf Genehmigung der Verarbeitung personenbezogener Daten auf einem Datenverarbeitungsgerät außerhalb der Schule durch die Schulleiterin oder den Schulleiter (§ 64 Abs. 2 Satz 5 SchulG). Grundsätzlich dürfen Bedienstete personenbezogene Daten „weder auf privateigene Datenverarbeitungsgeräte speichern noch diese Daten auf Datenverarbeitungsgeräten außerhalb der Schule verarbeiten“ (§ 64 Abs. 2 Satz 4 SchulG). Die Genehmigung setzt voraus, dass du dich schriftlich zur Beachtung der datenschutzrechtlichen Vorschriften verpflichtet hast; du unterliegst insoweit der Kontrolle der oder des Berliner Beauftragten für Datenschutz und Informationsfreiheit. Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("Achtung: Für ein privates Gerät „darf nur erteilt werden, solange und soweit“ dir „für einen nicht unerheblichen Zeitraum kein dienstliches digitales Endgerät … zur Verfügung steht“; für die Erteilung „ist das Einvernehmen mit der Schulaufsichtsbehörde herzustellen“ (§ 17 Abs. 5 SchuldatenV). Hast du ein dienstliches Gerät, darf die Verarbeitung nur darauf erfolgen (§ 17 Abs. 1 SchuldatenV).".into());
        } else if bb {
            s.paragraphs.push("Anlage zur Gestattung der Verarbeitung personenbezogener Daten auf einem privaten Datenverarbeitungsgerät durch die Schulleitung (§ 5 Abs. 1 DSV; für die Nutzung innerhalb der Schule gilt § 5 entsprechend, § 4 Abs. 1 Satz 2 DSV). Grundsätzlich sind „nur von der Schule zur Verfügung gestellte Datenverarbeitungsgeräte einzusetzen“ (§ 4 Abs. 1 Satz 1 DSV). Die Gestattung setzt voraus, dass die Verarbeitung „zur Erfüllung ihrer dienstlichen Aufgaben erforderlich ist“, und „ist zu dokumentieren“; die §§ 11 und 12 DSV (Datenschutzmaßnahmen, Löschung) bleiben unberührt (Abschnitte 8 und 9). Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("Wird ein Zugriff unberechtigter Dritter oder ein Verstoß gegen datenschutzrechtliche Bestimmungen festgestellt, ist die Genehmigung „unverzüglich zu widerrufen“ (§ 5 Abs. 2 DSV). Regelt die Dienstanweisung der Schule (§ 11 Abs. 4 DSV) private Geräte, gilt sie; diese Anlage ersetzt sie nicht.".into());
        } else if th {
            s.paragraphs.push("Anlage zum Antrag auf schriftliche Genehmigung eines privaten Datenverarbeitungsgeräts durch die Schulleitung und zum Nachweis der Sicherungsmaßnahmen (§ 136 Abs. 6 ThürSchulO). Die Lehrkraft hat durch geeignete technische und organisatorische Maßnahmen nach Art. 24 in Verbindung mit Art. 32 DSGVO zu gewährleisten, „dass dem Schutzbedarf der personenbezogenen Daten Rechnung getragen wird“ (Abschnitt 8); „auf Verlangen des Schulleiters, eines Bediensteten der unteren Schulaufsichtsbehörde oder des Landesbeauftragten für den Datenschutz sind diese Sicherungsmaßnahmen nachzuweisen“. Die Anlage enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            s.paragraphs.push("Die Genehmigung verlangt nach Darstellung des Landesbeauftragten für den Datenschutz eine Verwaltungsvorschrift des Kultusministeriums vom 5. Mai 2000 (GZ.: Z/Z5/02 803): Ein privates Gerät, das eine Lehrkraft dienstlich zur Verarbeitung personenbezogener Daten einsetzen will, muss „zuvor von der Schulleitung schriftlich genehmigt werden“ (FAQ-Liste Schule, Stand Dezember 2021). Den Wortlaut der Vorschrift hat NoKuS nicht einsehen können. Gibt es an der Schule ein Formular dafür, gilt dieses; die Anlage ersetzt es nicht.".into());
        } else if ni {
            s.paragraphs.push("Anlage zum Antrag auf Genehmigung der Verarbeitung personenbezogener Daten auf einem privaten IT-System (PDVLKRdErl Nr. 2.1): Beschreibung von IT-System, Software und Datenschutz- und Datensicherungsmaßnahmen in Stichworten. Sie enthält außerdem die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
            if ipad {
                s.paragraphs.push("Achtung: Nach PDVLKRdErl Nr. 1.1 ist „die Speicherung personenbezogener Daten auf dem Festspeicher privater mobiler Endgeräte (Smartphones und Tablets) … nicht zulässig“. NoKuS speichert am iPad lokal. Auf einem privaten iPad ist die Nutzung in Niedersachsen daher nicht genehmigungsfähig; diese Anlage passt nur für ein dienstliches iPad nach den Regeln der Schule oder für den PC.".into());
            }
        } else if xx {
            s.paragraphs.push("Anlage zur Abstimmung mit der Schulleitung über die Verarbeitung personenbezogener Daten von Schülerinnen und Schülern mit der App NoKuS. Für dieses Schuljahr ist kein Bundesland gewählt; NoKuS nennt deshalb keine Landesvorschriften. Welche Vorschriften für private oder dienstliche Geräte gelten und ob es ein Formular der Schule gibt, klärst du mit der Schulleitung. Die Anlage enthält die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
        } else {
            s.paragraphs.push("Anlage zum Antrag auf Genehmigung der Verarbeitung personenbezogener Daten von Schülerinnen und Schülern auf privaten digitalen Geräten (§ 2 Abs. 2 VO-DV I). Sie enthält die Angaben eines Verzeichnisses der Verarbeitungstätigkeiten (Art. 30 DSGVO) für die App NoKuS.".into());
        }
        s.rows = vec![
            ("Lehrkraft".into(), or_blank(teacher.clone())),
            (
                "Schule".into(),
                or_blank(match (school.as_str(), place.as_str()) {
                    ("", _) => String::new(),
                    (s, "") => s.to_string(),
                    (s, p) if s.contains(p) => s.to_string(),
                    (s, p) => format!("{s}, {p}"),
                }),
            ),
            (
                "Verantwortlich".into(),
                if he {
                    "die Schule, vertreten durch die Schulleitung (§ 20 Abs. 5 SchDSV)".into()
                } else if sh {
                    "die Schule, vertreten durch die Schulleitung (§ 14 Abs. 1 Satz 2 SchulDSVO)"
                        .into()
                } else if bb {
                    "die Schule, vertreten durch die Schulleiterin oder den Schulleiter (§ 11 Abs. 1 DSV)"
                        .into()
                } else if hh {
                    "die Schule, vertreten durch die Schulleitung (§ 3 Abs. 2 Satz 2 Schul-Datenschutzverordnung)".into()
                } else if mv {
                    "die Schule, vertreten durch die Schulleitung (§ 7 Abs. 1 Satz 2 SchulDSVO M-V)"
                        .into()
                } else if ni || by || bw || rp || sl || sn || th || be || hb || st || xx {
                    "die Schule, vertreten durch die Schulleitung".into()
                } else {
                    "die Schule, vertreten durch die Schulleitung (§ 2 Abs. 2 Satz 8 VO-DV I)"
                        .into()
                },
            ),
            ("Datenschutzbeauftragte/r der Schule".into(), or_blank(dpo)),
            (
                "Schuljahr".into(),
                year.as_ref()
                    .map(|y| format!("{} ({} – {})", y.label, de(y.start), de(y.end)))
                    .unwrap_or_else(|| "noch nicht eingerichtet".into()),
            ),
        ];
        sections.push(s);

        let mut s = section("2. Zweck der Verarbeitung");
        if by {
            s.paragraphs.push("Vorbereitung, Durchführung und Korrektur von Leistungsnachweisen (BaySchO Anlage 1 Abschnitt 2 Nr. 1 Satz 2 Buchst. c), Dokumentation von Absenzen und Vermerke über Hinweise bei Gefährdung des Vorrückens (§ 40 Abs. 3 GSO, Art. 75 Abs. 1 BayEUG) in den eigenen Lerngruppen; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if bw {
            s.paragraphs.push("Leistungsbewertung und Zeugnisvorbereitung (Daten, wie sie herkömmlich in einem Notenbuch geführt werden, VwV Datenschutz Anlage 1), Dokumentation von Fehlzeiten und Vermerke über Hinweise in der Halbjahresinformation (§ 4 Abs. 2 NVO) in den eigenen Lerngruppen; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if he {
            s.paragraphs.push("Leistungsbewertung und Zeugnisvorbereitung im eigenen Unterricht (§ 20 Abs. 1 SchDSV), Dokumentation von Fehlzeiten und Vermerke über Benachrichtigungen bei Gefährdung der Versetzung (§ 23 Abs. 2 VOGSV) in den eigenen Lerngruppen; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan). Zeugnisnoten und Benachrichtigungen werden anschließend zu den Akten der Schule genommen (§ 20 Abs. 1 Satz 3 SchDSV).".into());
        } else if rp {
            s.paragraphs.push("Leistungsbewertung und Zeugnisvorbereitung im eigenen Unterricht (§ 89 Abs. 2 ÜSchO: „insbesondere für die Erstellung von Zeugnissen“), Dokumentation von Fehlzeiten und Vermerke über Mitteilungen bei Gefährdung der Versetzung (§ 77 ÜSchO) in den eigenen Lerngruppen; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if sl {
            s.paragraphs.push("Den erreichten Lernstand zurückmelden und bescheinigen sowie Zeugnisse vorbereiten (Lernstandsdaten, § 5 Abs. 2 Satz 1 Nr. 1 Buchst. d SchulwDSG), die Teilnahme am Unterricht bestätigen (Teilnahmedaten, Buchst. a) und Vermerke über Mitteilungen bei Gefährdung der Versetzung festhalten (§ 16 GymZeugnO), jeweils in den eigenen Lerngruppen; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if sh {
            s.paragraphs.push("Eigene Aufzeichnungen der Lehrkraft zur Leistungsbewertung und Zeugnisvorbereitung in den eigenen Lerngruppen (digitales Notizbuch, § 13 Abs. 1 Satz 2 und Abs. 3 SchulDSVO), Dokumentation von Fehlzeiten und Vermerke über Hinweise auf die Gefährdung der Versetzung im Halbjahreszeugnis (§ 7 Abs. 1 Nr. 3 ZVO); Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if sn {
            s.paragraphs.push("Leistungsbewertung und Zeugnisvorbereitung in den eigenen Lerngruppen („Erfassungen von Lernständen, Bewertungen von Leistungen, Notizen von Lehrern“, VwV Schuldatenschutz II.3 a), Dokumentation von Fehlzeiten; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if bb {
            s.paragraphs.push("Leistungsbewertung und Zeugnisvorbereitung in den eigenen Lerngruppen als Notizen der Lehrkraft (§ 11 Abs. 3 DSV; die Noten werden ins Notenbuch der Schule nach Anlage 1 Nr. 3 übertragen), Dokumentation von Unterrichtsversäumnissen (Anlage 1 Nr. 2.3) und Vermerke über die Gefährdung der Versetzung im Halbjahreszeugnis und die schriftliche Benachrichtigung der Eltern (VV-Leistungsbewertung Nr. 4 Abs. 3); Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if hh {
            s.paragraphs.push("Beurteilung von Lernentwicklung und Lernstand und Zeugnisvorbereitung in den eigenen Lerngruppen (§ 44 Abs. 1 HmbSG), Dokumentation von Fehlzeiten und Vermerke über Lern- und Fördervereinbarungen bei nicht ausreichenden Leistungen (§ 45 Abs. 2 HmbSG, § 4, § 6 VO-BF); Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan). Sachlicher Grund für das private Gerät: ____________________________ (§ 98 Abs. 5 Satz 2 HmbSG).".into());
        } else if hb {
            s.paragraphs.push("Leistungsbeurteilung und Zeugnisvorbereitung in den eigenen Lerngruppen (§ 38 BremSchulG, § 3 Abs. 3 Zeugnisverordnung), Dokumentation von Fehlzeiten und Vermerke über die schriftliche Information bei gefährdeter Versetzung (§ 11 Abs. 2 GymVO, § 17 Abs. 2 GyO-VO); Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan). Die Verarbeitung dient der Erfüllung des Bildungs- und Erziehungsauftrages (§ 2 Abs. 1 BremSchulDSG); die Aufzeichnungen sind persönliche Notizen der Lehrkraft (§ 4 Abs. 3 BremSchulDSG).".into());
        } else if mv {
            s.paragraphs.push("Leistungsbewertung und Zeugnisvorbereitung in den eigenen Lerngruppen (Lernstands- und Leistungsdaten, § 70b SchulG M-V; § 14 LeistBewVO M-V), Dokumentation von Fehlzeiten und Vermerke über die Unterrichtung der Erziehungsberechtigten bei gefährdeter Versetzung (§ 3 VersVO); Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan). Die Verarbeitung ist für den Bildungs- und Erziehungsauftrag erforderlich (§ 70 Abs. 1 SchulG M-V). Begründung des Ausnahmefalls: ____________________________ (§ 7 Abs. 1 Satz 3 SchulDSVO M-V).".into());
        } else if st {
            s.paragraphs.push("Leistungsbewertung und Zeugnisvorbereitung in den eigenen Lerngruppen (Nr. 8.1 RdErl. Leistungsbewertung), Dokumentation von Fehlzeiten und Vermerke über den Hinweis im Halbjahreszeugnis und die schriftliche Benachrichtigung bei gefährdeter Versetzung (§ 13 VersetzVO, in der Einführungsphase Nr. 4.1.2 RdErl. Zeugnisse und Nr. 2.3 RdErl. Leistungsbewertung); Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan). Die Verarbeitung dient der Erfüllung des Erziehungs- und Bildungsauftrages der Schule (§ 84a Abs. 1 Satz 1 SchulG LSA).".into());
        } else if be {
            s.paragraphs.push("Leistungsbeurteilung und Zeugnisvorbereitung in den eigenen Lerngruppen (§ 58 Abs. 5 SchulG, § 20 Sek I-VO, § 15 VO-GO), Dokumentation von Fehlzeiten und Vermerke über die rechtzeitige Information bei Versetzungsgefährdung (§ 3 Nr. 8 Sek I-VO, § 18 Abs. 1 VO-GO); Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan). Die Aufzeichnungen sind persönliche Aufzeichnungen der Lehrkraft (§ 64 Abs. 9 Satz 2 SchulG).".into());
        } else if th {
            s.paragraphs.push("Leistungsbewertung und Zeugnisvorbereitung in den eigenen Lerngruppen (§ 57 Abs. 1 ThürSchulG: soweit für die Aufgabe erforderlich), Dokumentation von Fehlzeiten und Vermerke über die Gefährdung der Versetzung im Halbjahreszeugnis (§ 60 Abs. 5 ThürSchulO) und über die schriftliche Unterrichtung der Eltern (§ 18 Abs. 1 ThürSchulO); Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if ni {
            s.paragraphs.push("Leistungsbewertung, Dokumentation von Fehlzeiten und Vermerke über Benachrichtigungen bei gefährdeter Versetzung (EB-WeSchVO Nr. 2.7, 2.8) in den eigenen Lerngruppen; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan).".into());
        } else if xx {
            s.paragraphs.push("Leistungsbewertung, Dokumentation von Fehlzeiten und Vermerke über Benachrichtigungen in den eigenen Lerngruppen; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan). Die Rechtsgrundlage nach dem Schulrecht deines Landes ergänzt du mit der Schulleitung.".into());
        } else {
            s.paragraphs.push("Leistungsbewertung, Dokumentation von Fehlzeiten und Vermerke über Benachrichtigungen nach § 50 Abs. 4 SchulG in den eigenen Lerngruppen; Unterrichtsorganisation (Stundenplan, Kursbuch, Sitzplan). Die Verarbeitung ist zur Aufgabenerfüllung der Lehrkraft erforderlich (§ 2 Abs. 2 Satz 2 VO-DV I).".into());
        }
        sections.push(s);

        let mut s = section("3. Betroffene Personen");
        s.paragraphs.push(format!(
            "Schülerinnen und Schüler der eigenen Lerngruppen: {} Lerngruppen, {} Personen (Stand {}).",
            courses.len(),
            persons,
            de(input.today)
        ));
        if !courses.is_empty() {
            let mut labels: Vec<String> = courses.iter().map(|c| c.label.clone()).collect();
            labels.sort();
            s.paragraphs
                .push(format!("Lerngruppen: {}.", labels.join(", ")));
        }
        sections.push(s);

        let mut s = section("4. Datenarten (Anlage 3 Teil I VO-DV I)");
        s.paragraphs.push("Gespeichert werden nur Daten aus Anlage 3 Teil I, und nur für die eigenen Lerngruppen. Zuordnung zu den Nummern der Anlage:".into());
        s.rows.push(("Name, Vorname".into(), "Nr. 1, 2".into()));
        if with_gender > 0 {
            s.rows
                .push(("Geschlecht (aus der Namensliste)".into(), "Nr. 3".into()));
        }
        s.rows.push((
            "Lerngruppe (Klasse/Stufe, Kurs), Zeitraum der Mitgliedschaft, Sitzplatz".into(),
            "Nr. 6".into(),
        ));
        if with_n42 > 0 {
            s.rows.push((
                "Kennung aus der Noten42-Datei (zur Zuordnung beim Ausfüllen)".into(),
                "Nr. 7".into(),
            ));
        }
        s.rows.push(("Fach der Lerngruppe".into(), "Nr. 9".into()));
        s.rows.push((
            format!(
                "Leistungsbewertungen: Leistungswerte, Unterrichtseindrücke (Skala ++ bis −−{}), gesetzte Halbjahres-, Teil- und Jahresnoten",
                if comments > 0 { ", mit kurzem Kommentar" } else { "" }
            ),
            "Nr. 10".into(),
        ));
        s.rows.push((
            "Fehlzeiten je Stunde mit Status entschuldigt / unentschuldigt / offen, Verspätung"
                .into(),
            "Nr. 11".into(),
        ));
        s.rows.push(("Vermerke über Benachrichtigungen (Mahnung, Zeugnisvermerk) und gegebene Quartalsrückmeldungen".into(), "Nr. 12".into()));
        if notes > 0 {
            s.rows.push((
                "Gesprächsnotizen je Person (z. B. Elternsprechtag, Notenbesprechung)".into(),
                "Nr. 14".into(),
            ));
        }
        if codes > 0 {
            s.rows.push((
                "Dauerkürzel je Lerngruppe (K01, K02 …) als Schlüssel zu pseudonymisierten Korrekturunterlagen außerhalb der App".into(),
                "Nr. 10".into(),
            ));
        }
        s.after.push("Nicht gespeichert: Geburtsdatum, Konfession, Anschrift und Erreichbarkeit, Gesundheitsdaten, Förderbedarf, Nachteilsausgleich, Gründe für Fehlzeiten, Atteste. Die App hat für diese Daten keine Felder.".into());
        if ni {
            // Datenrahmen nach PDVLKRdErl Nr. 3.2 (u. a. Namen, Geschlecht, Klasse/Kurs, Fächer,
            // Fehlzeiten, „Art, Datum und Ergebnisse von Leistungskontrollen“, Zeugnisnoten).
            // Was dort nicht ausdrücklich steht, ist zur Prüfung markiert.
            s.heading = "4. Datenarten (PDVLKRdErl Nr. 3.2)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen im Rahmen von Nr. 3.2 des Erlasses:".into()];
            for row in &mut s.rows {
                let unclear = ["Kennung", "Vermerke", "Gesprächsnotizen", "Dauerkürzel"]
                    .iter()
                    .any(|w| row.0.starts_with(w));
                row.1 = if unclear {
                    "Nr. 3.2 – Zuordnung mit der Schulleitung prüfen".into()
                } else {
                    "Nr. 3.2".into()
                };
            }
        }
        if bb {
            // Geprüft am Wortlaut (09.12.2026): DSV Anlage 1 Nr. 2 (Klassen- und Kursbücher:
            // 2.2 schriftliche Arbeiten, 2.3 Unterrichtsversäumnisse, 2.6 Schülerliste) und Nr. 3
            // (Notenbuch: 3.2 Noten/Punkte). Nicht Aufgeführtes nur, soweit erforderlich (§ 1 Abs. 1
            // Satz 2 DSV): zur Prüfung markiert.
            s.heading = "4. Datenarten (§ 1 Abs. 1 DSV, Anlage 1 Nr. 2 und 3)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen. Die Datenarten orientieren sich an den Klassen- und Kursbüchern und dem Notenbuch der Schule (DSV Anlage 1 Nr. 2 und 3); nicht aufgeführte Daten nur, „soweit sie für die Erfüllung der Aufgaben der Schulen erforderlich sind“ (§ 1 Abs. 1 Satz 2 DSV):".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") || row.0.starts_with("Lerngruppe") {
                    "Anlage 1 Nr. 2.6 (Liste der Schülerinnen und Schüler, Klassen-/Kursname)"
                        .into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "Anlage 1 Nr. 3.2 (Noten/Punktbewertung), Nr. 2.2 (schriftliche Arbeiten)"
                        .into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "Anlage 1 Nr. 2.3 (Unterrichtsversäumnisse)".into()
                } else if row.0.starts_with("Fach") {
                    "Anlage 1 Nr. 2.6 (Unterrichtsfächer)".into()
                } else {
                    "§ 1 Abs. 1 Satz 2 DSV – Erforderlichkeit mit der Schulleitung prüfen".into()
                };
            }
        }
        if hh {
            // Geprüft am Wortlaut (09.12.2026): § 1 Abs. 1 Nr. 1 Schul-Datenschutzverordnung,
            // Buchst. a (Familienname, Vorname, Geschlecht) und b („Leistungs- und
            // Schullaufbahndaten … sowie über Fehlzeiten, … besuchte Klasse oder Jahrgangstufe,
            // erteilter Unterricht“). Datenrahmen für private Geräte nach Nr. 2 der Richtlinie vom
            // 1. Juli 1997 (u. a. „Name, Vorname“, „Geschlecht“, „Klasse, Kurs“, „Fächer“, „Art,
            // Datum und Ergebnisse von Leistungskontrollen“, „Zeugnisnoten“,
            // „Versäumnisse/Verspätungen“, „Vermerke zur Schullaufbahn“). Übriges zur Prüfung.
            s.heading = "4. Datenarten (Nr. 2 Privatgeräte-Richtlinie, § 1 Abs. 1 Nr. 1 Schul-Datenschutzverordnung)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der Schülerinnen und Schüler, die du unterrichtest oder betreust, im Datenrahmen der Richtlinie zur Verwendung privater Datenverarbeitungsgeräte vom 1. Juli 1997 (Nr. 2: „Folgender Datenrahmen darf nicht überschritten werden“) und von § 1 Abs. 1 Nr. 1 der Schul-Datenschutzverordnung:".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") {
                    "Richtlinie Nr. 2 („Name, Vorname“); § 1 Abs. 1 Nr. 1 Buchst. a".into()
                } else if row.0.starts_with("Geschlecht") {
                    "Richtlinie Nr. 2 („Geschlecht“); § 1 Abs. 1 Nr. 1 Buchst. a".into()
                } else if row.0.starts_with("Lerngruppe") {
                    "Richtlinie Nr. 2 („Klasse, Kurs“); Sitzplatz mit der Schulleitung prüfen"
                        .into()
                } else if row.0.starts_with("Fach") {
                    "Richtlinie Nr. 2 („Fächer“)".into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "Richtlinie Nr. 2 („Art, Datum und Ergebnisse von Leistungskontrollen“, „Zeugnisnoten“)".into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "Richtlinie Nr. 2 („Versäumnisse/Verspätungen“)".into()
                } else if row.0.starts_with("Vermerke") {
                    "Richtlinie Nr. 2 („Vermerke zur Schullaufbahn“) – mit der Schulleitung prüfen"
                        .into()
                } else {
                    "Nicht ausdrücklich im Datenrahmen der Richtlinie – mit der Schulleitung prüfen"
                        .into()
                };
            }
        }
        if hb {
            // Bremen: die Datenverordnung nach § 2 Abs. 2 BremSchulDSG ist im Transparenzportal
            // nicht zu finden (Stand 09.12.2026). Maßstab bleibt die Erforderlichkeit (§ 2 Abs. 1,
            // § 4 Abs. 3 BremSchulDSG); alles außer Leistungen und Fehlzeiten ist zur Prüfung
            // markiert.
            s.heading =
                "4. Datenarten (Erforderlichkeit, § 2 Abs. 1 und § 4 Abs. 3 BremSchulDSG)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen, soweit sie für Leistungsbeurteilung und Unterricht erforderlich sind. Die Verordnung, die die zulässigen Daten näher bestimmt (§ 2 Abs. 2 BremSchulDSG), hat NoKuS nicht eingesehen; die Zuordnung ist mit der Schulleitung abzustimmen:".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Leistungsbewertungen") {
                    "Leistungsbeurteilung (§ 38 BremSchulG, § 3 Abs. 3 Zeugnisverordnung)".into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "Fehlzeiten im Zeugnis (§ 4 Abs. 2 Nr. 1 Zeugnisverordnung)".into()
                } else if row.0.starts_with("Name")
                    || row.0.starts_with("Lerngruppe")
                    || row.0.starts_with("Fach")
                {
                    "erforderlich für die Zuordnung – mit der Schulleitung prüfen".into()
                } else {
                    "Erforderlichkeit mit der Schulleitung prüfen".into()
                };
            }
        }
        if mv {
            // Geprüft am Wortlaut (09.12.2026): Anlage 2 Nr. I SchulDSVO M-V, u. a. 1 Name,
            // 2 Vorname, 3 Geschlecht, 5 Klasse/Jahrgangsstufe, Kurs, 8 Fächer, 9 Ergebnisse von
            // Leistungsüberprüfungen mit Art und Datum, 10 Zeiten des Fernbleibens. Übriges zur
            // Prüfung markiert.
            s.heading = "4. Datenarten (Anlage 2 Nr. I SchulDSVO M-V)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der Schülerinnen und Schüler, die du selbst unterrichtest und förderst (§ 7 Abs. 2 SchulDSVO M-V), aus dem Datensatz für private Anlagen der Lehrkräfte (§ 7 Abs. 3, Anlage 2 Nr. I):".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") {
                    "Nr. 1, 2".into()
                } else if row.0.starts_with("Geschlecht") {
                    "Nr. 3".into()
                } else if row.0.starts_with("Lerngruppe") {
                    "Nr. 5 (Klasse/Jahrgangsstufe, Kurs); Sitzplatz mit der Schulleitung prüfen"
                        .into()
                } else if row.0.starts_with("Fach") {
                    "Nr. 8".into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "Nr. 9 (Ergebnisse und Teilergebnisse mit Art und Datum)".into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "Nr. 10 (Zeiten des Fernbleibens vom Unterricht)".into()
                } else if row.0.starts_with("Kennung") {
                    "Nr. 6 (Schülernummer) – mit der Schulleitung prüfen".into()
                } else {
                    "nicht ausdrücklich in Anlage 2 Nr. I – mit der Schulleitung prüfen".into()
                };
            }
        }
        if st {
            // Sachsen-Anhalt: kein eigener Datenrahmen für Aufzeichnungen der Lehrkräfte; Maßstab
            // ist die Erforderlichkeit (§ 84a Abs. 1 SchulG LSA). Den Katalog des Schülerstammblatts
            // (RdErl. von 1995, Anlage) hat NoKuS nicht Zeile für Zeile zugeordnet.
            s.heading = "4. Datenarten (Erforderlichkeit, § 84a Abs. 1 SchulG LSA)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen, soweit sie für Leistungsbewertung und Unterricht erforderlich sind (§ 84a Abs. 1 SchulG LSA). Einen eigenen Datenrahmen für Aufzeichnungen der Lehrkräfte gibt es nicht; die Zuordnung ist mit der Schulleitung abzustimmen:".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Leistungsbewertungen") {
                    "Leistungsbewertung (Nr. 8.1 RdErl. Leistungsbewertung)".into()
                } else if row.0.starts_with("Name")
                    || row.0.starts_with("Lerngruppe")
                    || row.0.starts_with("Fach")
                {
                    "erforderlich für die Zuordnung – mit der Schulleitung prüfen".into()
                } else {
                    "Erforderlichkeit mit der Schulleitung prüfen".into()
                };
            }
        }
        if xx {
            s.heading = "4. Datenarten (Erforderlichkeit, Art. 5 Abs. 1 Buchst. c DSGVO)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen, soweit sie für Leistungsbeurteilung und Unterricht erforderlich sind. Ohne gewähltes Bundesland ordnet NoKuS die Daten keinem Datenkatalog zu; die Zuordnung ist mit der Schulleitung abzustimmen:".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Leistungsbewertungen") {
                    "Leistungsbeurteilung".into()
                } else {
                    "Erforderlichkeit mit der Schulleitung prüfen".into()
                };
            }
        }
        if be {
            // Berlin: den Datenkatalog der SchuldatenV hat NoKuS nicht Zeile für Zeile
            // zugeordnet. Maßstab bleibt die Erforderlichkeit (§ 16 Abs. 1 SchuldatenV);
            // alles außer den Leistungsdaten ist zur Prüfung markiert.
            s.heading = "4. Datenarten (Erforderlichkeit, SchulG und SchuldatenV)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen, soweit sie für Leistungsbeurteilung und Unterricht erforderlich sind. Die Zuordnung zu den Datenkatalogen der Schuldatenverordnung hat NoKuS nicht geprüft; sie ist mit der Schulleitung abzustimmen:".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Leistungsbewertungen") {
                    "Leistungsbeurteilung (§ 58 Abs. 5 SchulG)".into()
                } else if row.0.starts_with("Name")
                    || row.0.starts_with("Lerngruppe")
                    || row.0.starts_with("Fach")
                {
                    "erforderlich für die Zuordnung – mit der Schulleitung prüfen".into()
                } else {
                    "Erforderlichkeit mit der Schulleitung prüfen".into()
                };
            }
        }
        if th {
            // Geprüft am Wortlaut (09.12.2026): Thüringen hat keinen eigenen Datenrahmen für
            // private Geräte. Maßstab ist die Erforderlichkeit (§ 57 Abs. 1 ThürSchulG); zur
            // Orientierung der Inhalt der Klassen- und Kursbücher (§ 136 Abs. 4 ThürSchulO:
            // Nr. 1 Namen, Nr. 4 Noten, Nr. 5 Fernbleiben). Übriges zur Prüfung markiert.
            s.heading = "4. Datenarten (§ 57 Abs. 1 ThürSchulG, § 136 Abs. 4 ThürSchulO)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen, soweit sie für Leistungsbewertung und Unterricht erforderlich sind (§ 57 Abs. 1 ThürSchulG). Einen eigenen Datenrahmen für private Geräte gibt es nicht; zur Orientierung dient der Inhalt der Klassen- und Kursbücher (§ 136 Abs. 4 ThürSchulO):".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") {
                    "§ 136 Abs. 4 Nr. 1".into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "§ 136 Abs. 4 Nr. 4 (Noten)".into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "§ 136 Abs. 4 Nr. 5 (Fernbleiben)".into()
                } else if row.0.starts_with("Lerngruppe") || row.0.starts_with("Fach") {
                    "erforderlich für die Zuordnung (§ 57 Abs. 1 ThürSchulG)".into()
                } else {
                    "§ 57 Abs. 1 ThürSchulG – Erforderlichkeit mit der Schulleitung prüfen".into()
                };
            }
        }
        if by {
            // Geprüft am Wortlaut (08.12.2026): 3.3.1 Stammdaten (a Namensangaben, c Geschlecht,
            // h Zugehörigkeit zu Klassen, Fächern und Kursen), 3.3.2.3 Leistungsdaten (u. a.
            // „Gefährdung des Vorrückens“), 3.3.2.5 Absenzen. Noten42-Kennung, Sitzplatz,
            // Gesprächsnotizen und Dauerkürzel stehen dort nicht ausdrücklich: zur Prüfung markiert.
            s.heading = "4. Datenarten (BaySchO Anlage 1 Abschnitt 2)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen im Rahmen der Datenkategorien von Anlage 1 Abschnitt 2 („Pädagogische Tätigkeit“):".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") {
                    "Nr. 3.3.1 Buchst. a (Namensangaben)".into()
                } else if row.0.starts_with("Geschlecht") {
                    "Nr. 3.3.1 Buchst. c (Geschlecht)".into()
                } else if row.0.starts_with("Lerngruppe") {
                    "Nr. 3.3.1 Buchst. h (Zugehörigkeit zu Klassen, Fächern und Kursen); Sitzplatz mit der Schulleitung prüfen".into()
                } else if row.0.starts_with("Fach") {
                    "Nr. 3.3.1 Buchst. h (Fächer)".into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "Nr. 3.3.2.3 (Leistungsdaten)".into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "Nr. 3.3.2.5 (Absenzen)".into()
                } else if row.0.starts_with("Vermerke") {
                    "Nr. 3.3.2.3 („Gefährdung des Vorrückens“)".into()
                } else {
                    "Anlage 1 Abschnitt 2 – Nummer mit der Schulleitung prüfen".into()
                };
            }
        }
        if bw {
            // Anlage 1: Daten, wie sie „herkömmlich etwa in einem Notenbuch geführt oder bei der
            // manuellen Zeugniserstellung benötigt“ werden; übrige Zuordnungen zur Prüfung.
            s.heading = "4. Datenarten (VwV Datenschutz an öffentlichen Schulen, Anlage 1)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der Schülerinnen und Schüler, die die Lehrkraft selbst unterrichtet, im Umfang von Anlage 1 („herkömmlich etwa in einem Notenbuch geführten oder bei der manuellen Zeugniserstellung benötigten Daten“):".into()];
            for row in &mut s.rows {
                let book = [
                    "Name",
                    "Geschlecht",
                    "Lerngruppe",
                    "Fach",
                    "Leistungsbewertungen",
                    "Fehlzeiten",
                ]
                .iter()
                .any(|w| row.0.starts_with(w));
                row.1 = if book {
                    "Anlage 1 (Notenbuch-/Zeugnisdaten)".into()
                } else {
                    "Anlage 1 – Zuordnung mit der Schulleitung prüfen".into()
                };
            }
            s.after.push("Anlage 1: „Besonders schutzwürdige Daten, etwa über Krankheiten oder Erziehungs- und Ordnungsmaßnahmen von Schülerinnen und Schülern, dürfen nicht auf dem privaten Datenverarbeitungsgerät verarbeitet werden.“ Gesprächsnotizen und Kommentare enthalten solche Angaben nicht.".into());
        }
        if he {
            // Geprüft am Wortlaut (08.12.2026): Anlage 1 Teil A Nr. 6 „Datensatz bei der
            // Verarbeitung personenbezogener Schülerdaten auf privaten Endgeräten der Lehrkräfte“.
            // Noten42-Kennung, Sitzplatz, Vermerke, Gesprächsnotizen und Dauerkürzel stehen dort
            // nicht ausdrücklich: zur Prüfung markiert.
            s.heading = "4. Datenarten (SchDSV Anlage 1 Teil A Nr. 6)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen aus dem Datensatz für private Endgeräte (§ 20 Abs. 1 SchDSV, Anlage 1 Teil A Nr. 6):".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") {
                    "Nr. 6.1, 6.2".into()
                } else if row.0.starts_with("Geschlecht") {
                    "Nr. 6.3".into()
                } else if row.0.starts_with("Lerngruppe") {
                    "Nr. 6.5 (Klasse, Jahrgangsstufe, Kurs); Sitzplatz mit der Schulleitung prüfen"
                        .into()
                } else if row.0.starts_with("Fach") {
                    "Nr. 6.8, 6.10".into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "Nr. 6.11".into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "Nr. 6.12".into()
                } else {
                    "Anlage 1 Teil A Nr. 6 – Zuordnung mit der Schulleitung prüfen".into()
                };
            }
        }
        if rp {
            // Geprüft am Wortlaut (08.12.2026): Die ÜSchO hat keinen Datenkatalog für private
            // Geräte; § 89 Abs. 2 erlaubt Daten aus dem Schulverhältnis „insbesondere für die
            // Erstellung von Zeugnissen“. Alles, was nicht unmittelbar Zeugnisgrundlage ist, ist
            // zur Prüfung markiert.
            s.heading = "4. Datenarten (§ 89 Abs. 2 ÜSchO)".into();
            s.paragraphs = vec!["Gespeichert werden nur Daten der eigenen Lerngruppen, die sich im Rahmen des Schulverhältnisses ergeben (§ 89 Abs. 2 ÜSchO). Einen eigenen Datenkatalog für private Geräte hat die Verordnung nicht:".into()];
            for row in &mut s.rows {
                let report = [
                    "Name",
                    "Lerngruppe",
                    "Fach",
                    "Leistungsbewertungen",
                    "Fehlzeiten",
                ]
                .iter()
                .any(|w| row.0.starts_with(w));
                row.1 = if report {
                    "§ 89 Abs. 2 (Zeugniserstellung)".into()
                } else {
                    "§ 89 Abs. 2 – Umfang mit der Schulleitung prüfen".into()
                };
            }
        }
        if sl {
            // Geprüft am Wortlaut (08.12.2026): § 5 SchulwDSV, Nr. 1 Schülerstammdaten (Namen,
            // Geschlecht), Nr. 2 Teilnahmedaten (Jahrgangsstufe und Zugehörigkeit zu Lerngruppen,
            // An- und Abwesenheit), Nr. 5 Lernstandsdaten (Noten, auch soweit sie nicht in ein
            // Zeugnis aufzunehmen sind). Übriges zur Prüfung markiert.
            s.heading = "4. Datenarten (§ 5 SchulwDSV)".into();
            s.paragraphs = vec!["Gespeichert werden nur Schülerdaten der eigenen Lerngruppen aus den Kategorien von § 5 SchulwDSV:".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") || row.0.starts_with("Geschlecht") {
                    "Nr. 1 (Schülerstammdaten)".into()
                } else if row.0.starts_with("Lerngruppe") {
                    "Nr. 2 (Zugehörigkeit zu Lerngruppen); Sitzplatz mit der Schulleitung prüfen"
                        .into()
                } else if row.0.starts_with("Fach") {
                    "Nr. 2 (Zugehörigkeit zu Lerngruppen)".into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "Nr. 5 (Lernstandsdaten)".into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "Nr. 2 (An- und Abwesenheit)".into()
                } else {
                    "§ 5 SchulwDSV – Zuordnung mit der Schulleitung prüfen".into()
                };
            }
        }
        if sn {
            // Geprüft am Wortlaut (08.12.2026): Datenrahmen VwV Schuldatenschutz V.2 b, u. a.
            // (1) Name, Vorname, (3) Geschlecht, (6) Klassenstufe, Klasse, Gruppe, Kurs, (8) Fächer,
            // (9) Leistungen mit Datum und Art, (12) Zeugnisdaten. Fehlzeiten, Sitzplatz, Vermerke,
            // Gesprächsnotizen und Dauerkürzel stehen dort nicht ausdrücklich: zur Prüfung markiert.
            s.heading = "4. Datenarten (VwV Schuldatenschutz V.2, Datenrahmen)".into();
            s.paragraphs = vec!["Gespeichert werden nur Schülerdaten der eigenen Lerngruppen aus dem Datenrahmen für private Geräte (VwV Schuldatenschutz V.2 b):".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") {
                    "Nr. 1".into()
                } else if row.0.starts_with("Geschlecht") {
                    "Nr. 3".into()
                } else if row.0.starts_with("Lerngruppe") {
                    "Nr. 6 (Klasse, Gruppe, Kurs); Sitzplatz mit der Schulleitung prüfen".into()
                } else if row.0.starts_with("Fach") {
                    "Nr. 8".into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "Nr. 9 (Leistungen mit Datum und Art), Nr. 12 (Noten)".into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "nicht ausdrücklich genannt (am nächsten Nr. 5 Befreiung und Beurlaubung) – mit der Schulleitung prüfen".into()
                } else {
                    "Datenrahmen V.2 b – Zuordnung mit der Schulleitung prüfen".into()
                };
            }
        }
        if sh {
            // Geprüft am Wortlaut (08.12.2026): § 13 Abs. 4 SchulDSVO, u. a. (1) Name, Vorname,
            // Geschlecht, (5) Zwischenbewertungen und Zwischennoten; Fehlzeiten nennt nur Abs. 5
            // (digitale Klassen- und Kursbücher). Übriges zur Prüfung markiert.
            s.heading = "4. Datenarten (§ 13 Abs. 4 und 5 SchulDSVO)".into();
            s.paragraphs = vec!["Gespeichert werden nur Schülerdaten der eigenen Lerngruppen im Umfang von § 13 Abs. 4 SchulDSVO (digitales Notizbuch, § 13 Abs. 3):".into()];
            for row in &mut s.rows {
                row.1 = if row.0.starts_with("Name") || row.0.starts_with("Geschlecht") {
                    "Abs. 4 Nr. 1".into()
                } else if row.0.starts_with("Leistungsbewertungen") {
                    "Abs. 4 Nr. 5 (Zwischenbewertungen von Unterrichtsbeiträgen, Zwischennoten)"
                        .into()
                } else if row.0.starts_with("Fehlzeiten") {
                    "Abs. 5 Nr. 2 (für digitale Klassen- und Kursbücher) – mit der Schulleitung prüfen".into()
                } else if row.0.starts_with("Lerngruppe") || row.0.starts_with("Fach") {
                    "Abs. 4 („der jeweiligen Klasse oder Lerngruppe“)".into()
                } else {
                    "§ 13 Abs. 4 – Zuordnung mit der Schulleitung prüfen".into()
                };
            }
        }
        sections.push(s);

        // Abgleichwege: iCloud (CloudKit, nur iPad/iPhone) kommt zum gewählten Weg hinzu.
        // Beide setzen eine Kopplung voraus; ohne Kopplung geht nichts vom Gerät.
        let paired = !pairings.is_empty();
        let cloudkit = input.cloudkit && paired;
        let folder = paired && !matches!(input.sync_mode.as_str(), "off" | "wlan");

        let mut s = section("5. Empfänger und Weitergabe");
        if folder || cloudkit {
            let mut services = Vec::new();
            if folder {
                services.push(if input.cloud_service.is_empty() {
                    "des gewählten Cloud-Ordners".to_string()
                } else {
                    format!("des Cloud-Ordners ({})", input.cloud_service)
                });
            }
            if cloudkit {
                services.push("von iCloud (Apple)".to_string());
            }
            s.paragraphs.push(format!("Keine Empfänger lesbarer Schülerdaten außerhalb der Schule. NoKuS hat keinen Server, kein Konto und überträgt keine Nutzungsdaten. Für den Abgleich speichert der Anbieter {} Ende-zu-Ende verschlüsselte Pakete; er erhält dabei Verbindungs- und Kontodaten der Lehrkraft (z. B. Zeitpunkt und Größe der Pakete), aber keinen Schlüssel. Speicherorte des Anbieters können außerhalb der EU liegen (Art. 30 Abs. 1 Buchst. d, e DSGVO). Weitergaben erfolgen sonst nur durch die Lehrkraft auf dem dienstlich vorgesehenen Weg (z. B. die gefüllte Noten42-Datei an das Stufenteam, eine Auskunft an Eltern oder Schülerinnen und Schüler).", services.join(" und ")));
        } else {
            s.paragraphs.push("Keine Empfänger außerhalb der Schule. NoKuS hat keinen Server, kein Konto und überträgt keine Nutzungsdaten. Weitergaben erfolgen nur durch die Lehrkraft auf dem dienstlich vorgesehenen Weg (z. B. die gefüllte Noten42-Datei an das Stufenteam, eine Auskunft an Eltern oder Schülerinnen und Schüler).".into());
        }
        if sh {
            s.paragraphs.push("Persönliche Notizen der Lehrkraft dürfen für Entscheidungen und Maßnahmen im Schulverhältnis verwendet werden; „eine Übermittlung der Daten ist nur an die zuständige Schulaufsichtsbehörde oder an ein Gericht für die Durchführung von Verwaltungs-, Rechtsbehelfs- oder Gerichtsverfahren zulässig“ (§ 30 Abs. 10 SchulG).".into());
        }
        sections.push(s);

        let mut s = section("6. Geräte");
        for dv in &devices {
            s.rows
                .push((dv.label.clone(), owner_line(&dv.owner, &dv.name)));
        }
        if by {
            s.after.push("Bayern: Ein privates Gerät ist der Schule anzuzeigen und nur zulässig, wenn kein geeignetes schulisches Endgerät zur Verfügung steht, die Datenschutz-Geschäftsordnung der Schule die Abläufe regelt und die technisch-organisatorischen Mindestvorgaben des Staatsministeriums eingehalten werden; die Schule belehrt darüber und dokumentiert die Belehrung (VollzBek DS – Schulen Nr. 3.2.4). Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
        } else if sl {
            s.after.push("Saarland: Gesetz und Verordnung regeln private Geräte von Lehrkräften nicht eigens. Frag die Schulleitung, ob es eine Dienstanweisung oder ein Formular dafür gibt; ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
        } else if sn {
            s.after.push("Sachsen: Mit der unterschriebenen Erklärung nach Anlage 4 ist die Verarbeitung auf privaten Geräten erlaubt (VwV Schuldatenschutz V.5 a); speichern darf ein privates Gerät die Daten nur mit einer Ausnahme des Landesamtes für Schule und Bildung (V.4 b). Verstößt die Lehrkraft gegen die Vorgaben, kann die Schulleitung die Erlaubnis entziehen (V.5 b). Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
        } else if sh {
            s.after.push("Schleswig-Holstein: Für jedes oben genannte private Gerät erteilt die Schulleiterin oder der Schulleiter die Genehmigung schriftlich auf Antrag (§ 14 Abs. 1 SchulDSVO). Programm: NoKuS (lokal installiert, ohne Server). Änderungen an Geräten und Programmen teilst du unverzüglich mit (§ 14 Abs. 2 Nr. 2 SchulDSVO). Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
            s.after.push("Mit der Unterschrift unten sicherst du schriftlich zu (§ 14 Abs. 2 Nr. 1 SchulDSVO), a) die Daten nur dienstlich und persönlich zu verarbeiten und sie keinem Dritten offenzulegen, b) sie ausschließlich auf genehmigten Geräten zu verarbeiten, c) hinreichende technische und organisatorische Maßnahmen nach Art. 32 Abs. 1 und 2 DSGVO durchzuführen (Abschnitt 8) und d) dem Unabhängigen Landeszentrum für Datenschutz und der Schulleitung die Kontrolle zu ermöglichen.".into());
        } else if bb {
            s.after.push("Brandenburg: Für jedes oben genannte private Gerät dokumentiert die Schulleitung die Gestattung (§ 5 Abs. 1 Satz 2 DSV). Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
        } else if hh {
            s.after.push("Hamburg: Vorrangig sind dienstliche Endgeräte zu nutzen (§ 98 Abs. 5 Satz 1 HmbSG). Für jedes oben genannte private Gerät hältst du den sachlichen Grund (Abschnitt 2) und die Sicherheitsmaßnahmen (Abschnitt 8) fest und gibst die Verpflichtungserklärung nach der Richtlinie vom 1. Juli 1997 ab. In Diensträumen ist ein privates Gerät nur mit Einzelgenehmigung zulässig (Nr. 6). Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
        } else if hb {
            s.after.push("Bremen: Für jedes oben genannte private Gerät gilt die schriftliche Verpflichtung und das Einverständnis mit der Überwachung durch die Datenschutzbeauftragten (§ 4 Abs. 2 Satz 1 BremSchulDSG); eine Genehmigung ist nicht vorgesehen. Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
        } else if mv {
            s.after.push("Mecklenburg-Vorpommern: Für jedes oben genannte private Gerät erteilt die Schulleitung die Erlaubnis nur im Ausnahmefall, begründet und dokumentiert (§ 7 Abs. 1 SchulDSVO M-V); die Schule zeigt die Verwendung der unteren Schulbehörde an (§ 7 Abs. 3). Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
            s.after.push("Mit der Unterschrift unten erklärst du dich bereit, jedes oben genannte private Gerät auf Anforderung der Schulleitung zu Kontrollzwecken in der Schule zur Verfügung zu stellen (§ 7 Abs. 5 SchulDSVO M-V).".into());
        } else if st {
            s.after.push("Sachsen-Anhalt: Für die automatisierte Verarbeitung sind die dienstlichen digitalen Endgeräte zu nutzen (§ 84a Abs. 5 Satz 2 SchulG LSA). Ein oben als privat markiertes Gerät ist dafür nicht zulässig; eine Erlaubnis für Lehrkräfte sieht das Gesetz nicht vor.".into());
        } else if be {
            s.after.push("Berlin: Für jedes oben genannte private Gerät erteilt die Schulleiterin oder der Schulleiter die Genehmigung (§ 64 Abs. 2 Satz 5 SchulG), nur solange kein dienstliches Gerät zur Verfügung steht und im Einvernehmen mit der Schulaufsichtsbehörde (§ 17 Abs. 5 SchuldatenV). Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
            s.after.push("Mit der Unterschrift unten verpflichtest du dich schriftlich zur Beachtung der datenschutzrechtlichen Vorschriften (§ 64 Abs. 2 Satz 5 SchulG). Gibt es an der Schule ein eigenes Formular für die Verpflichtung, gilt dieses.".into());
        } else if th {
            s.after.push("Thüringen: Jedes oben genannte Gerät, das nicht vom Schulträger bereitgestellt ist, braucht vorher die schriftliche Genehmigung der Schulleitung (Verwaltungsvorschrift vom 5. Mai 2000, nach Darstellung des Landesbeauftragten für den Datenschutz). Für diese Geräte gewährleistest du die Maßnahmen aus Abschnitt 8 und weist sie auf Verlangen der Schulleitung, des Schulamts oder des Landesbeauftragten für den Datenschutz nach (§ 136 Abs. 6 ThürSchulO). Ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
        } else if xx {
            s.after.push("Ob ein privates Gerät zulässig ist und ob es dafür eine Genehmigung braucht, regelt das Recht deines Landes; kläre es mit der Schulleitung.".into());
        } else {
            s.after.push("Für ein privates Gerät ist die Genehmigung nötig; ein dienstliches Gerät mit eigenen Vorgaben der Schule ist hier nur zur Vollständigkeit genannt.".into());
        }
        if bw {
            s.after.push("Baden-Württemberg: Die Schulleitung muss über Art und Umfang der Verarbeitung auf jedem Gerät (PC, Laptop, Tablet, Smartphone) informiert sein und schriftlich zustimmen; dafür legst du eine Übersicht der Hard- und Software und eine Bestätigung der technischen und organisatorischen Maßnahmen vor (VwV Datenschutz Nr. 1.13.1, Anlage 1).".into());
        }
        if he {
            s.after.push("Hessen: Die Genehmigung erteilt die Schulleiterin oder der Schulleiter schriftlich auf Antrag (§ 20 Abs. 2 SchDSV). Sie ist zu widerrufen, wenn die Verarbeitung gegen die Verordnung oder andere Rechtsvorschriften verstößt (§ 20 Abs. 6 SchDSV).".into());
        }
        if rp {
            s.after.push("Rheinland-Pfalz: Die Schulleiterin oder der Schulleiter genehmigt die dienstliche Verwendung im Einzelfall. Mit der Unterschrift unten erklärst du dein Einverständnis, dass jedes oben genannte private Gerät unter den gleichen Bedingungen wie dienstliche Geräte kontrolliert werden kann (§ 89 Abs. 4 ÜSchO).".into());
        }
        if ni {
            s.after.push("Niedersachsen: Auf privaten Smartphones und Tablets dürfen keine personenbezogenen Daten gespeichert werden (PDVLKRdErl Nr. 1.1). Ein privates iPad mit NoKuS ist deshalb nicht genehmigungsfähig, ein privater PC mit Genehmigung schon.".into());
        }
        sections.push(s);

        let mut s = section("7. Abgleich zwischen den Geräten");
        match (input.sync_mode.as_str(), paired) {
            (_, false) => s.paragraphs.push(NO_SYNC.into()),
            ("off", _) => {
                if !cloudkit {
                    s.paragraphs.push(NO_SYNC.into());
                }
            }
            ("wlan", _) => {
                s.paragraphs.push("Abgleich direkt im lokalen WLAN zwischen den gekoppelten Geräten, ohne Cloud und ohne Server. Alle Daten sind Ende-zu-Ende verschlüsselt (Kopplung per QR-Code mit X25519, Pakete mit XChaCha20-Poly1305). Kein öffentliches WLAN.".into());
                if hh {
                    s.paragraphs.push("Achtung: Nach der Richtlinie vom 1. Juli 1997 sind „Datenübertragungen und der Austausch von Datenträgern … grundsätzlich unzulässig. Ausgenommen ist lediglich der Bereich der eigenen Schule“ (Nr. 3). Auch der Abgleich zwischen gekoppelten Geräten ist eine solche Übertragung, auch verschlüsselt. Kläre ihn vorher mit der Schulleitung; ohne ihre Zustimmung nutze NoKuS auf einem Gerät ohne Abgleich.".into());
                }
            }
            _ => {
                let service = if input.cloud_service.is_empty() {
                    "____________".to_string()
                } else {
                    input.cloud_service.clone()
                };
                s.paragraphs.push(format!("Abgleich über einen Cloud-Ordner ({service}). Dort liegen nur Ende-zu-Ende verschlüsselte Pakete (X25519, XChaCha20-Poly1305); der Anbieter kann sie nicht lesen. Dateinamen enthalten nur zufällige Gerätekennungen."));
            }
        }
        if cloudkit {
            s.paragraphs.push(ICLOUD_SYNC.into());
        }
        if folder || cloudkit {
            if by {
                s.paragraphs.push("Hinweis: Ob ein Cloud-Ordner zulässig ist, klärt die Schulleitung im Rahmen der Datenschutz-Geschäftsordnung der Schule (VollzBek DS – Schulen Nr. 2, 3.2.4); der Dienst ist in dieser Anzeige genannt.".into());
            } else if bw {
                s.paragraphs.push("Hinweis: Nach VwV Datenschutz Nr. 1.14.2 ist die Speicherung in einer Cloud unzulässig, „wenn die Voraussetzungen nach Artikel 28 EU-DSGVO nicht vorliegen oder wenn der Dienstleister oder die genutzten Server sich außerhalb des räumlichen Anwendungsbereichs der EU-DSGVO befinden“. Ob der Cloud-Ordner zulässig ist, klärt die Schulleitung; der Dienst ist in dieser Genehmigung genannt.".into());
            } else if he {
                s.paragraphs.push("Hinweis: Die SchDSV regelt Cloud-Dienste für private Endgeräte nicht eigens; die Schule bleibt die datenverarbeitende Stelle und für die Datensicherheit verantwortlich (§ 20 Abs. 5 SchDSV). Ob der Cloud-Ordner zulässig ist, klärt die Schulleitung; der Dienst ist in diesem Antrag genannt.".into());
            } else if rp {
                s.paragraphs.push("Hinweis: Die ÜSchO regelt Cloud-Dienste für private Geräte nicht eigens; die Schule trifft die erforderlichen technischen und organisatorischen Maßnahmen gegen den Zugriff Unbefugter (§ 90 Abs. 1 ÜSchO). Ob der Cloud-Ordner zulässig ist, klärt die Schulleitung; der Dienst ist in dieser Genehmigung genannt.".into());
            } else if sl {
                s.paragraphs.push("Hinweis: Das Schulwesen-Datenschutzgesetz regelt Cloud-Dienste für private Geräte nicht eigens; die Schutzmaßnahmen müssen der besonderen Schutzbedürftigkeit von Schülerinnen und Schülern Rechnung tragen (§ 10 SchulwDSG). Ob der Cloud-Ordner zulässig ist, klärt die Schulleitung; der Dienst ist in dieser Anlage genannt.".into());
            } else if sh {
                s.paragraphs.push("Achtung: „Eine Genehmigung nach Absatz 1 Satz 1 berechtigt nicht dazu, die personenbezogenen Daten durch Dritte verarbeiten zu lassen, auch nicht durch die Nutzung von so genannten „Cloud-Diensten“.“ (§ 14 Abs. 6 SchulDSVO) Ob das auch für Ende-zu-Ende verschlüsselte Pakete gilt, die der Anbieter nicht lesen kann, regelt die Verordnung nicht ausdrücklich; Ausnahmen kann nur das Bildungsministerium durch Verwaltungsvorschrift vorsehen. Sicher ist der Abgleich im lokalen WLAN; den Cloud-Ordner nutzt du nur, wenn die Schulleitung ihn ausdrücklich in die Genehmigung aufnimmt.".into());
            } else if bb {
                s.paragraphs.push("Hinweis: Die DSV regelt Cloud-Dienste für private Geräte nicht eigens; die Maßnahmen nach § 11 Abs. 2 DSV (Vertraulichkeit, Integrität, Verfügbarkeit) gelten auch hier. Ob der Cloud-Ordner zulässig ist, klärt die Schulleitung mit der Gestattung; der Dienst ist in dieser Anlage genannt.".into());
            } else if hh {
                s.paragraphs.push("Achtung: Nach der Richtlinie vom 1. Juli 1997 sind „Datenübertragungen und der Austausch von Datenträgern … grundsätzlich unzulässig. Ausgenommen ist lediglich der Bereich der eigenen Schule“ (Nr. 3). Der Abgleich über einen Cloud-Ordner und zwischen gekoppelten Geräten ist eine solche Übertragung, auch verschlüsselt. Kläre ihn vorher mit der Schulleitung; ohne ihre Zustimmung nutze NoKuS auf einem Gerät ohne Abgleich.".into());
            } else if hb {
                s.paragraphs.push("Hinweis: Das Schuldatenschutzgesetz regelt Cloud-Dienste für private Geräte von Lehrkräften nicht eigens; du stellst sicher, dass die Daten „vor dem Zugriff Dritter geschützt sind“ (§ 4 Abs. 2 Satz 2 BremSchulDSG). Der Anbieter sieht nur Ende-zu-Ende verschlüsselte Pakete. Ob der Cloud-Ordner zulässig ist, klärst du mit der Schulleitung oder der oder dem behördlichen Datenschutzbeauftragten; der Dienst ist in dieser Anlage genannt.".into());
            } else if mv {
                s.paragraphs.push("Hinweis: Die SchulDSVO M-V regelt Cloud-Dienste für private Anlagen nicht eigens; die Maßnahmen richten sich nach Art. 32 DSGVO, dem Standard-Datenschutzmodell und dem IT-Grundschutz (§ 7 Abs. 4). Der Anbieter sieht nur Ende-zu-Ende verschlüsselte Pakete. Ob der Cloud-Ordner zulässig ist, klärt die Schulleitung mit der Erlaubnis; der Dienst ist in dieser Anlage genannt.".into());
            } else if st {
                s.paragraphs.push("Hinweis: Das Schulgesetz regelt Cloud-Dienste für die Aufzeichnungen der Lehrkräfte nicht eigens; für digitale Notenbücher verlangt § 84a Abs. 6 Satz 1 Nr. 4 SchulG LSA, dass die Daten nicht außerhalb des digitalen Unterrichtsdokumentationssystems gespeichert werden. Der Anbieter sieht nur Ende-zu-Ende verschlüsselte Pakete. Ob der Cloud-Ordner zulässig ist, klärt die Schulleitung; der Dienst ist in dieser Anlage genannt.".into());
            } else if be {
                s.paragraphs.push("Achtung: „Die Verarbeitung personenbezogener Daten erfolgt lokal oder im Rahmen einer Auftragsverarbeitung gemäß Artikel 28 und 29 der Datenschutz-Grundverordnung.“ (§ 17 Abs. 2 SchuldatenV) Ob Ende-zu-Ende verschlüsselte Pakete, die der Anbieter nicht lesen kann, ohne Auftragsverarbeitung zulässig sind, regelt die Verordnung nicht ausdrücklich. Sicher ist der Abgleich im lokalen WLAN; den Cloud-Ordner nutzt du nur, wenn die Schulleitung ihn ausdrücklich in die Genehmigung aufnimmt.".into());
            } else if th {
                s.paragraphs.push("Hinweis: Schulgesetz und Schulordnung regeln Cloud-Dienste für private Geräte nicht eigens; die Maßnahmen müssen dem Schutzbedarf der Daten Rechnung tragen (§ 136 Abs. 6 ThürSchulO). Ob der Cloud-Ordner zulässig ist, klärt die Schulleitung; der Dienst ist in dieser Anlage genannt.".into());
            } else if sn {
                s.paragraphs.push("Hinweis: „Die Nutzung von Cloud-Computing-Diensten zur Notenverwaltung ist zulässig.“ (VwV Schuldatenschutz V.4 f) Welcher Dienst in Frage kommt, klärt die Schulleitung; der Dienst ist in dieser Anlage genannt.".into());
            } else if ni {
                s.paragraphs.push("Hinweis: Nach PDVLKRdErl Nr. 1.1 dürfen private Endgeräte genutzt werden, um personenbezogene Daten „auf einem gesicherten Server der Schule oder einer beauftragten Stelle“ zu verarbeiten. Ob ein Cloud-Ordner zulässig ist, klärt die Schulleitung; der Dienst ist in dieser Genehmigung genannt.".into());
            } else if xx {
                s.paragraphs.push("Hinweis: Ob ein Cloud-Ordner für diese Daten zulässig ist, klärt die Schulleitung; der Dienst ist in dieser Anlage genannt.".into());
            } else {
                s.paragraphs.push("Hinweis: Die Handreichung des Landes NRW untersagt Kopien schulischer Daten in Cloud-Diensten. Die Nutzung setzt die Zustimmung der Schulleitung mit der behördlichen Datenschutzbeauftragten bzw. dem behördlichen Datenschutzbeauftragten voraus; der Dienst ist in dieser Genehmigung genannt.".into());
            }
        }
        sections.push(s);

        let mut s = section(if by {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, VollzBek DS – Schulen Nr. 3.2.4)"
        } else if bw {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 3 LDSG, VwV Datenschutz Nr. 1.13.2)"
        } else if he {
            "8. Technische und organisatorische Maßnahmen (Art. 25 und 32 DSGVO, § 20 Abs. 2 Nr. 2 SchDSV)"
        } else if rp {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 89 Abs. 4, § 90 Abs. 1 ÜSchO)"
        } else if sl {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 10 SchulwDSG)"
        } else if sn {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, VwV Schuldatenschutz III.5, V.4)"
        } else if sh {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 14 Abs. 2 Nr. 3, § 15 Abs. 3 SchulDSVO)"
        } else if bb {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 11 Abs. 2 DSV)"
        } else if hh {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 98 Abs. 5 HmbSG)"
        } else if hb {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 4 Abs. 2 BremSchulDSG)"
        } else if mv {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 7 Abs. 4 SchulDSVO M-V)"
        } else if st {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 84a Abs. 6 SchulG LSA)"
        } else if be {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 64 Abs. 2 Satz 5 SchulG)"
        } else if th {
            "8. Technische und organisatorische Maßnahmen (Art. 24 und 32 DSGVO, § 136 Abs. 6 ThürSchulO)"
        } else if ni {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, PDVLKRdErl Nr. 4.1)"
        } else if xx {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO)"
        } else {
            "8. Technische und organisatorische Maßnahmen (Art. 32 DSGVO, § 5 VO-DV I)"
        });
        s.rows = vec![
            ("Datenbank".into(), "vollständig verschlüsselt (SQLCipher, AES-256)".into()),
            (
                "Schlüssel".into(),
                if input.lock_minutes.is_some() {
                    "im Schlüsselbund des iPad, nur entsperrt verfügbar".into()
                } else {
                    "mit Windows DPAPI an die Windows-Anmeldung gebunden".into()
                },
            ),
            (
                "Zugangsschutz".into(),
                match input.lock_minutes {
                    Some(0) => "App-Sperre mit Face ID oder Gerätecode, sofort im Hintergrund".into(),
                    Some(m) => format!("App-Sperre mit Face ID oder Gerätecode, spätestens nach {m} Minuten im Hintergrund"),
                    None => match input.hello_minutes {
                        Some(m) if m > 0 => format!("Windows-Anmeldung mit eigenem Benutzerkonto; zusätzlich App-Sperre mit Windows Hello beim Start und nach {m} Minuten ohne Eingabe"),
                        _ => "Windows-Anmeldung mit eigenem Benutzerkonto; Bildschirmsperre nach höchstens 15 Minuten".into(),
                    },
                },
            ),
            (
                "Sicherungen und Exporte".into(),
                if input.lock_minutes.is_some() {
                    "Datenbank vom iCloud-Backup ausgenommen; Sicherungsdateien und Exporte (ZIP mit CSV/Markdown) nur mit Passwort verschlüsselt (SQLCipher bzw. AES-256)".into()
                } else {
                    "Datenbank unter %LOCALAPPDATA% (nicht in OneDrive); Sicherungsdateien und Exporte (ZIP mit CSV/Markdown) nur mit Passwort verschlüsselt (SQLCipher bzw. AES-256)".into()
                },
            ),
            ("Sichtschutz".into(), "Notenbuch beim Teilen des Bildschirms automatisch verborgen (iPad)".into()),
            ("Andere Apps".into(), "kein Zugriff auf die Datenbank; Stundenplan aus WebUntis und Themen aus Notizen werden nur gelesen und enthalten keine Schülerdaten".into()),
        ];
        if webuntis {
            s.paragraphs.push(
                "WebUntis: abgerufen wird nur der eigene Stundenplan (iCal-Link der Lehrkraft)."
                    .into(),
            );
        }
        if obsidian.is_some() {
            s.paragraphs.push(
                "Notizen: gelesen wird nur der Kopf der Stundenentwürfe (Kurs, Datum, Thema)."
                    .into(),
            );
        }
        s.checklist = vec![
            "Gerät mit sicherem Code bzw. Passwort geschützt, automatische Sperre nach höchstens 15 Minuten".into(),
            "Betriebssystem und Apps aktuell; am PC Virenschutz und Firewall aktiv".into(),
            "Eigenes Benutzerkonto; andere Personen haben keinen Zugang".into(),
            "Verlust oder Vorfall wird der Schulleitung unverzüglich gemeldet; die Kopplung wird am anderen Gerät aufgehoben".into(),
        ];
        if by {
            s.paragraphs.push("Maßgeblich sind die technisch-organisatorischen Mindestvorgaben des Staatsministeriums für private Endgeräte (km.bayern.de); die Liste unten ersetzt sie nicht.".into());
        }
        if he {
            s.paragraphs.push("Mit dem Antrag sicherst du diese Maßnahmen zu (§ 20 Abs. 2 Nr. 2 SchDSV). Datenschutz durch Technikgestaltung (Art. 25 DSGVO): NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen.".into());
        }
        if rp {
            s.paragraphs.push("Diese Maßnahmen zeigen, dass „den Belangen des Datenschutzes Rechnung getragen“ ist (§ 89 Abs. 4 ÜSchO). Gesundheitsdaten aus schulärztlichen, schulzahnärztlichen oder schulpsychologischen Maßnahmen speichert NoKuS nicht (§ 89 Abs. 2 Satz 2 ÜSchO).".into());
        }
        if sl {
            s.paragraphs.push("Datensparsamkeit nach § 5 Abs. 1 SchulwDSG: NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen. Automatisierte Verfahren zur Lernstandserhebung setzt NoKuS nicht ein; jede Note setzt die Lehrkraft selbst (§ 6 SchulwDSG).".into());
        }
        if sn {
            s.paragraphs.push("Gespeicherte Daten sind „zu verschlüsseln und zusätzlich mindestens mit einem Passwortschutz zu versehen“ (VwV Schuldatenschutz III.5 a). „Es ist Vorsorge zu treffen, dass alle gespeicherten Daten beim Ausfall des Datenverarbeitungsgeräts oder des mobilen Datenträgers jederzeit zur Verfügung stehen.“ (V.4 c) Dafür erstellt die Lehrkraft regelmäßig eine passwortverschlüsselte Sicherungsdatei.".into());
        }
        if sh {
            s.paragraphs.push("Geräte und Programm müssen Gewähr bieten, „das nach dem Stand der Technik und der Schutzbedürftigkeit der Daten erforderliche und angemessene Maß an Vertraulichkeit sicherzustellen“ (§ 14 Abs. 2 Nr. 3 SchulDSVO); die Lehrkraft schützt ihre Aufzeichnungen vor dem Zugriff unbefugter Dritter (§ 15 Abs. 3). NoKuS meldet sich ohne Zwei-Faktor-Authentisierung an; das ist bei lokal installierten Notizbüchern auf genehmigten Geräten zulässig, wenn dem Schutzbedarf angemessene Sicherheitsmaßnahmen ergriffen werden (§ 13 Abs. 3 SchulDSVO).".into());
        }
        if bb {
            s.paragraphs.push("Die Maßnahmen sollen gewährleisten, dass nur Befugte die Daten zur Kenntnis nehmen können (Vertraulichkeit), die Daten unversehrt, vollständig und aktuell bleiben (Integrität) und zeitgerecht zur Verfügung stehen (Verfügbarkeit) (§ 11 Abs. 2 Satz 1 Nr. 1 bis 3 DSV). Sie „haben für den angestrebten Schutzzweck angemessen zu sein“ und richten sich nach dem Stand der Technik (§ 11 Abs. 2 Satz 2). NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen.".into());
        }
        if hh {
            s.paragraphs.push("Auflagen der Richtlinie vom 1. Juli 1997 (Nr. 3): Die Daten „dürfen nur von der Lehrkraft verwendet und Dritten nicht zugänglich gemacht werden“; das Gerät ist „auf geeignete Weise vor unbefugtem Datenzugriff“ zu sichern, etwa durch „paßwortgeschützten Datenzugriff“ (in NoKuS: Gerätesperre und verschlüsselte Datenbank); „Es ist Vorsorge zu treffen, daß alle gespeicherten Daten auch bei Rechnerausfall zur Verfügung stehen“ (in NoKuS: verschlüsselte Sicherungsdatei). Auf Verlangen ist der Schulleitung und der oder dem zuständigen Datenschutzbeauftragten „ein Ausdruck oder eine Kopie aller gespeicherten Daten zur Verfügung zu stellen“ (Nr. 4.2); dafür gibt es den Export.".into());
            s.paragraphs.push("Diese Maßnahmen sind die „erforderlichen Datensicherheitsmaßnahmen zum Schutz der Daten vor unbefugtem Zugriff“ (§ 98 Abs. 5 Satz 2 HmbSG). Für die Datensicherung bei der automatisierten Verarbeitung in der Schule ist die Schulleitung verantwortlich (§ 3 Abs. 2 Satz 2 Schul-Datenschutzverordnung). NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen.".into());
        }
        if hb {
            s.paragraphs.push("Diese Maßnahmen schützen die Daten „vor dem Zugriff Dritter“ (§ 4 Abs. 2 Satz 2 BremSchulDSG). Mit der Verpflichtung bist du mit der Überwachung durch die oder den behördlichen Datenschutzbeauftragten und die oder den Landesbeauftragten für den Datenschutz einverstanden (§ 4 Abs. 2 Satz 1); für eine Prüfung gibt es den Export. NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen.".into());
        }
        if mv {
            s.paragraphs.push("Die Maßnahmen richten sich nach Art. 32 DSGVO, dem Standard-Datenschutzmodell und dem IT-Grundschutz des BSI; empfohlen sind die Bausteine CON.2 bis CON.6, SYS.2, SYS.3 und INF.7 bis INF.9 (§ 7 Abs. 4 SchulDSVO M-V). Die Liste unten ersetzt die Prüfung nach diesen Bausteinen nicht. NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen.".into());
        }
        if st {
            s.paragraphs.push("Für digitale Notenbücher verlangt § 84a Abs. 6 SchulG LSA unter anderem eine Zwei-Faktor-Authentisierung (Nr. 3) und keine Speicherung der Daten auf dem Gerät (Nr. 4). NoKuS schützt die Daten mit Verschlüsselung und Gerätesperre; es meldet sich ohne Zwei-Faktor-Authentisierung an, und die Datenbank liegt auf dem Gerät. Diese Abweichung ist mit der Schulleitung zu klären. NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen.".into());
        }
        if be {
            s.paragraphs.push("Mit der Genehmigung unterliegt die Verarbeitung auf dem Gerät der Kontrolle der oder des Berliner Beauftragten für Datenschutz und Informationsfreiheit (§ 64 Abs. 2 Satz 5 SchulG). NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen.".into());
        }
        if th {
            s.paragraphs.push("Diese Maßnahmen weist du auf Verlangen der Schulleitung, eines Bediensteten des Schulamts oder des Landesbeauftragten für den Datenschutz nach (§ 136 Abs. 6 Satz 2 ThürSchulO). NoKuS hat keine Felder für Geburtsdatum, Anschrift, Gesundheits- oder Förderdaten und speichert nur die eigenen Lerngruppen.".into());
        }
        if bw {
            s.paragraphs.push("Nach Nr. 1.13.2 sind alle personenbezogenen Daten verschlüsselt zu speichern. Die Bestätigung der Maßnahmen gibst du auf der Vorlage des Kultusministeriums (it.kultus-bw.de) ab; die Liste unten ersetzt sie nicht.".into());
        }
        sections.push(s);

        let mut s = if by {
            let mut s = section("9. Löschfristen (BaySchO Anlage 1 Abschnitt 2 Nr. 5)");
            s.paragraphs.push("Die Daten werden spätestens zum 30. September des Schuljahres gelöscht, das dem Schuljahr nachfolgt, in dem sie zuletzt verarbeitet wurden; Sicherungsdateien und Exporte eingeschlossen. Als Zeitpunkt gilt einheitlich das Ende des Schuljahres, in dem die Person zuletzt einer eigenen Lerngruppe angehörte.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "BY"))
                ));
            }
            s
        } else if bw {
            let mut s =
                section("9. Löschfristen (VwV Datenschutz an öffentlichen Schulen, Anlage 1)");
            s.paragraphs.push("Die Daten werden spätestens nach dem Ende des nächsten Schuljahres gelöscht; Sicherungsdateien und Exporte eingeschlossen. Als Bezugspunkt gilt einheitlich das Ende des Schuljahres, in dem die Person zuletzt einer eigenen Lerngruppe angehörte. Jeder Verlust wird sofort der Schulleitung gemeldet.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "BW"))
                ));
            }
            s
        } else if he {
            let mut s = section("9. Löschfristen (§ 17 Abs. 3, § 20 Abs. 3 SchDSV)");
            s.paragraphs.push("Die Daten werden gelöscht, wenn ihre Kenntnis für die Aufgabenerfüllung nicht mehr erforderlich ist, spätestens ein Jahr nach dem Ende des Schuljahres, in dem sie angefallen sind; Sicherungsdateien und Exporte eingeschlossen. Die Frist läuft je Schuljahr: Die Lerngruppen eines Schuljahres werden mit allen Einträgen gelöscht, auch wenn die Lehrkraft die Personen im folgenden Schuljahr weiter unterrichtet. Bei einem Widerspruchs- oder Klageverfahren verlängert sich die Frist bis zu dessen Abschluss.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Die Daten dieses Schuljahres werden also spätestens am {} gelöscht.",
                    de(crate::retention::deadline_for_land(y.end, "HE"))
                ));
            }
            s
        } else if rp {
            let mut s = section("9. Löschfristen (§ 90 Abs. 2 ÜSchO)");
            s.paragraphs.push("Die Daten werden gelöscht, sobald ihre Kenntnis zur Aufgabenerfüllung nicht mehr erforderlich ist, spätestens ein Jahr nach dem Ende des Schuljahres, in dem die Person die Schule verlassen hat; Sicherungsdateien und Exporte eingeschlossen. Den Schulabgang kennt die App nicht; als Bezugspunkt gilt deshalb einheitlich das Ende des Schuljahres, in dem die Person zuletzt einer eigenen Lerngruppe angehörte. Das liegt nie später als die Frist der Verordnung.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "RP"))
                ));
            }
            s
        } else if sl {
            let mut s = section("9. Löschfristen (§ 5 Abs. 1, § 9 SchulwDSG)");
            s.paragraphs.push("Gespeichert wird nur, solange die Daten für die Aufgabe nötig sind (§ 5 Abs. 1 SchulwDSG). Eine eigene Frist für die Unterlagen der Lehrkraft nennt das Saarland nicht; die Aufbewahrungsfristen in § 9 SchulwDSG gelten für die Akten der Schule. Die Daten werden deshalb ein Jahr nach dem Ende des Schuljahres gelöscht, in dem die Person zuletzt einer eigenen Lerngruppe angehörte; Sicherungsdateien und Exporte eingeschlossen. Ob die Notenliste zu den Schulakten gehört, klärt die Schulleitung.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "SL"))
                ));
            }
            s
        } else if sn {
            let mut s = section(
                "9. Löschfristen (VwV Schuldatenschutz III.3, V.4 d, Anlage 4 Nr. 2 Buchst. b)",
            );
            s.paragraphs.push("Personenbezogene Daten sind zu löschen, „sobald sie zur Erfüllung der Aufgaben der Schule nicht mehr benötigt werden“ (VwV Schuldatenschutz III.3). Nach der Erklärung zum Datenschutz in der Schule (Anlage 4 Nr. 2 Buchst. b) werden die Daten auf privaten Geräten „grundsätzlich spätestens am letzten Tag des jeweiligen Schuljahres“ gelöscht; Sicherungsdateien und Exporte eingeschlossen. Die Frist läuft je Schuljahr: Die Lerngruppen eines Schuljahres werden mit allen Einträgen gelöscht, auch wenn die Lehrkraft die Personen im folgenden Schuljahr weiter unterrichtet. Über das Schuljahresende hinaus werden Daten nur verarbeitet, wenn zwingende Gründe es erfordern (zum Beispiel Wiederholung einer Prüfung). Die Aufbewahrungsfristen der VwV AusSchul (Notenbücher zehn Jahre) gelten für die Akten der Schule.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Die Daten dieses Schuljahres werden also spätestens am {} gelöscht.",
                    de(crate::retention::deadline_for_land(y.end, "SN"))
                ));
            }
            s
        } else if bb {
            let mut s = section("9. Löschfristen (§ 11 Abs. 3, § 12 Abs. 1 DSV)");
            s.paragraphs.push("Sonstige personenbezogene Daten von Schülerinnen, Schülern und Eltern „sind nach Abschluss des Zwecks, für den sie erhoben wurden, zu löschen oder zu vernichten, spätestens zu dem Zeitpunkt, zu dem die Schülerin oder der Schüler die Schule verlässt“ (§ 12 Abs. 1 Satz 3 DSV); Notizen, die nicht Bestandteil eines Vorganges werden, sind zu vernichten, „wenn sie nicht mehr erforderlich sind“ (§ 11 Abs. 3 Satz 2). Die drei Jahre für Notenbücher (§ 12 Abs. 1 Satz 2 Nr. 3) gelten für das Notenbuch der Klasse oder des Kurses, in das alle Fachlehrkräfte eintragen (§ 9 Abs. 3) und das verschlossen in der Schule bleibt (§ 3). Die Liste in NoKuS ist eine Notiz der Lehrkraft; die Noten werden ins Notenbuch der Schule übertragen. Die Daten werden ein Jahr nach dem Ende des Schuljahres gelöscht, in dem die Person zuletzt einer eigenen Lerngruppe angehörte; Sicherungsdateien und Exporte eingeschlossen. Erklärt die Schule NoKuS ausdrücklich zum Notenbuch, gilt die Frist von drei Jahren.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "BB"))
                ));
            }
            s
        } else if hh {
            let mut s = section(
                "9. Löschfristen (Nr. 2 Privatgeräte-Richtlinie, § 4 Schul-Datenschutzverordnung)",
            );
            s.paragraphs.push("„Sobald der Lehrkraft die Unterrichtung bzw. Betreuung einer Klasse oder eines Kurses nicht mehr obliegt, sind jegliche Daten zu löschen.“ Im Übrigen sind die Daten „spätestens nach dem Ende des jeweils nächsten Schuljahres“ zu löschen, und zwar „physikalisch“ (Nr. 2 der Richtlinie vom 1. Juli 1997; ebenso § 4 Abs. 1 Satz 1 Schul-Datenschutzverordnung: löschen, soweit „nicht mehr erforderlich“). NoKuS erinnert am Ende des Schuljahres, in dem die Person zuletzt einer eigenen Lerngruppe angehörte, also wenn die Unterrichtung endet; Sicherungsdateien und Exporte eingeschlossen. Gibst du eine Lerngruppe vorher ab, löschst du ihre Daten selbst.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also am {}.",
                    de(crate::retention::deadline_for_land(y.end, "HH"))
                ));
            }
            s
        } else if hb {
            let mut s = section("9. Löschfristen (§ 4 Abs. 2 BremSchulDSG)");
            s.paragraphs.push("Du hast sicherzustellen, dass die Daten auf dem privaten Gerät „spätestens nach dem Ende des jeweils nächsten Schuljahres gelöscht werden“ (§ 4 Abs. 2 Satz 2 BremSchulDSG). NoKuS erinnert ein Jahr nach dem Ende des Schuljahres, in dem die Person zuletzt einer eigenen Lerngruppe angehörte, also am Ende des nächsten Schuljahres; Sicherungsdateien und Exporte eingeschlossen.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "HB"))
                ));
            }
            s
        } else if mv {
            let mut s = section("9. Löschfristen (§ 5 Abs. 1, § 6 Abs. 6 SchulDSVO M-V)");
            s.paragraphs.push("Personenbezogene Daten „sind unwiderruflich zu löschen, wenn ihre Kenntnis für die Aufgabenerfüllung nicht mehr erforderlich ist“ (§ 6 Abs. 6 SchulDSVO M-V). Die 15 Jahre für Notenbücher und Notenlisten (§ 5 Abs. 1 Nr. 2) gelten für die Akten der Schule. Die Daten werden deshalb ein Jahr nach dem Ende des Schuljahres gelöscht, in dem die Person zuletzt einer eigenen Lerngruppe angehörte; Sicherungsdateien und Exporte eingeschlossen. Ob die Liste in NoKuS zu den Notenlisten der Schule gehört, klärt die Schulleitung.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "MV"))
                ));
            }
            s
        } else if st {
            let mut s = section("9. Löschfristen (§ 84e Abs. 2 SchulG LSA)");
            s.paragraphs.push("Personenbezogene Daten „sind nach Abschluss der Aufgabe zu löschen, für die sie erhoben und gespeichert wurden“ (§ 84e Abs. 2 SchulG LSA). Die zwei Jahre nach Ende des Schuljahrganges für Notenbücher (RdErl. Schülerstammblatt Nr. 9.1.1 Buchst. g) gelten für den Datenbestand der Schule. Die Daten werden deshalb ein Jahr nach dem Ende des Schuljahres gelöscht, in dem die Person zuletzt einer eigenen Lerngruppe angehörte; Sicherungsdateien und Exporte eingeschlossen. Ob die Liste in NoKuS zum Notenbuch der Schule gehört, klärt die Schulleitung.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "ST"))
                ));
            }
            s
        } else if be {
            let mut s = section("9. Löschfristen (§ 16 SchuldatenV)");
            s.paragraphs.push("Personenbezogene Daten „sind zu löschen, sobald und soweit ihre Speicherung zur Erfüllung der schulischen Aufgaben nicht mehr erforderlich ist“ (§ 16 Abs. 1 Satz 1 SchuldatenV). Eine feste Frist für die persönlichen Aufzeichnungen der Lehrkraft nennt Berlin nicht; die Aufbewahrungsfristen in § 16 Abs. 2 und 3 (Klassen- und Kursbücher zwei Jahre) gelten für die Unterlagen der Schule. Die Daten werden deshalb ein Jahr nach dem Ende des Schuljahres gelöscht, in dem die Person zuletzt einer eigenen Lerngruppe angehörte; Sicherungsdateien und Exporte eingeschlossen.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "BE"))
                ));
            }
            s
        } else if th {
            let mut s = section("9. Löschfristen (§ 136 Abs. 9 und 10 ThürSchulO)");
            s.paragraphs.push("Automatisiert verarbeitete personenbezogene Daten „sind zu löschen, sobald ihre Kenntnis für den Verantwortlichen zur Erfüllung seiner Aufgabe nicht mehr erforderlich ist“ (§ 136 Abs. 10 Satz 4 ThürSchulO). Eine feste Frist für die Unterlagen der Lehrkraft nennt Thüringen nicht; die Aufbewahrungsfristen in § 136 Abs. 9 (Notenbücher zwei Jahre) gelten für die Akten der Schule. Die Daten werden deshalb ein Jahr nach dem Ende des Schuljahres gelöscht, in dem die Person zuletzt einer eigenen Lerngruppe angehörte; Sicherungsdateien und Exporte eingeschlossen. Ob die Notenliste als Notenbuch der Schule gilt, klärt die Schulleitung.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "TH"))
                ));
            }
            s
        } else if sh {
            let mut s = section("9. Löschfristen (§ 15 Abs. 1 und 2 SchulDSVO)");
            s.paragraphs.push("Daten, die die Lehrkraft bei sich gespeichert hat, sind zu löschen, „sobald sie für die konkrete Aufgabenerfüllung nicht mehr erforderlich sind“ (§ 15 Abs. 1 SchulDSVO). Notizen zur Dokumentation von Leistungsbewertungen sind „noch für zwei Jahre nach Ablauf des Schuljahres“ aufzubewahren, in dem die Leistung bewertet worden ist (§ 15 Abs. 2). Die Daten werden deshalb zwei Jahre nach dem Ende des Schuljahres gelöscht, in dem die Person zuletzt einer eigenen Lerngruppe angehörte; Sicherungsdateien und Exporte eingeschlossen. Die Schulleitung kann bestimmen, dass solche Unterlagen in der Schulverwaltung gespeichert werden (§ 15 Abs. 2 Satz 2).".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am {}.",
                    de(crate::retention::deadline_for_land(y.end, "SH"))
                ));
            }
            s
        } else if ni {
            let mut s = section("9. Löschfristen (PDVLKRdErl Nr. 4.3)");
            s.paragraphs.push("Die Daten werden nur so lange gespeichert, wie die Lehrkraft die Schülerin oder den Schüler unterrichtet, und danach gelöscht; Sicherungsdateien und Exporte eingeschlossen. Als Ende gilt einheitlich das Ende des Schuljahres, in dem die Person zuletzt einer eigenen Lerngruppe angehörte.".into());
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also am {}.",
                    de(y.end)
                ));
            }
            s
        } else if xx {
            let mut s = section("9. Löschfristen (Art. 5 Abs. 1 Buchst. e DSGVO)");
            s.paragraphs.push("Ohne gewähltes Bundesland kennt NoKuS keine Löschfrist des Landes. Gespeichert wird nur, solange die Daten für die Aufgabe nötig sind. NoKuS erinnert vorläufig ein Jahr nach Ablauf des Kalenderjahres, in dem du die Person zuletzt unterrichtet hast; Sicherungsdateien und Exporte eingeschlossen. Die maßgebliche Frist klärst du mit der Schulleitung.".into());
            s
        } else {
            let mut s = section("9. Löschfristen (§ 9 Abs. 2 VO-DV I)");
            let deadline = year.as_ref().map(|y| y.end.year() + 1);
            s.paragraphs.push("Die Daten werden ein Jahr nach Ablauf des Kalenderjahres gelöscht, in dem die Lehrkraft die Schülerin oder den Schüler zuletzt unterrichtet hat; Sicherungsdateien und Exporte eingeschlossen. Als Zeitpunkt des letzten Unterrichts gilt einheitlich das Ende des Schuljahres, in dem die Person zuletzt einer eigenen Lerngruppe angehörte.".into());
            if let Some(d) = deadline {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, also spätestens am 31.12.{d}."
                ));
            }
            s
        };
        // eigene Frist: ohne Bundesland allein maßgeblich, sonst nur, wenn sie früher endet
        if let Some(m) = self.retention_months()? {
            if xx {
                s.paragraphs.clear();
                s.paragraphs.push(format!("Die Daten werden {m} Monate nach dem Ende des Schuljahres gelöscht, in dem die Person zuletzt einer eigenen Lerngruppe angehörte; Sicherungsdateien und Exporte eingeschlossen. Die Frist hat die Lehrkraft selbst festgelegt; sie ist mit der Schulleitung abzustimmen."));
            } else {
                s.paragraphs.push(format!("Die Lehrkraft hat zusätzlich eine eigene, kürzere Frist von {m} Monaten nach dem Ende des Schuljahres festgelegt. Es gilt die frühere der beiden Fristen."));
            }
            if let Some(y) = &year {
                s.paragraphs.push(format!(
                    "Für Personen, die nur in diesem Schuljahr unterrichtet werden, damit spätestens am {}.",
                    de(crate::retention::deadline_with(y.end, &y.land, Some(m)))
                ));
            }
        }
        // Nachlaufende Kopien (Datenschutzprüfung 20.12.2026, S2; Art. 30 Abs. 1 Buchst. f DSGVO)
        s.paragraphs.push("Nachlaufende Kopien auf den Geräten: Gelöschte Leistungen und Gesprächsnotizen liegen 30 Tage im Papierkorb. Zur Seite gelegte Stände (vor einer Wiederherstellung oder einem Update der App) bleiben 30 Tage. Die wöchentliche Prüfkopie der Datenbank wird gleich behandelt, die letzten drei bleiben liegen. Alle sind wie die Datenbank verschlüsselt und werden bei „Alles löschen“ mit entfernt; nach einer Löschfrist gelöschte Daten stehen so noch höchstens 30 Tage in diesen Kopien. Den Papierkorb und die Kopie „Stand vor dem letzten Abgleich“ bereinigt das Löschen nach Frist sofort. Löschmarken für den Abgleich enthalten nur zufällige Kennungen, keine Namen, und werden nach 90 Tagen entfernt.".into());
        s.paragraphs.push("NoKuS zeigt fällige und in den nächsten drei Monaten fällige Löschfristen an und löscht auf Knopfdruck alle Daten dieser Personen; über den Abgleich auch auf dem gekoppelten Gerät. Ein Löschprotokoll ohne Personendaten hält Datum und Anzahl fest. Selbst erstellte Sicherungsdateien und Exporte löscht die Lehrkraft.".into());
        sections.push(s);

        let mut s = section("10. Rechte der Betroffenen");
        s.paragraphs.push(if sl {
            "Auskunft (Art. 15 DSGVO) und Einsicht (§ 8 Abs. 2 SchulwDSG): Die App erzeugt je Person und Lerngruppe eine Übersicht aller dort gespeicherten Daten als PDF und nennt darin die übrigen Lerngruppen der Person. Berichtigung: Einträge lassen sich jederzeit ändern oder löschen.".into()
        } else if sh {
            "Für persönliche Zwischenbewertungen und persönliche Notizen der Lehrkräfte bestehen die Rechte nach Art. 12 bis 21 DSGVO nicht (§ 30 Abs. 10 SchulG). Die App erzeugt je Person und Lerngruppe eine Übersicht aller dort gespeicherten Daten als PDF und nennt darin die übrigen Lerngruppen der Person, etwa für ein Gespräch über die Noten. Berichtigung: Einträge lassen sich jederzeit ändern oder löschen.".into()
        } else if hh {
            "Auskunft (Art. 15 DSGVO) und Einsicht (§ 32 Abs. 3 HmbSG): Die App erzeugt je Person und Lerngruppe eine Übersicht aller dort gespeicherten Daten als PDF und nennt darin die übrigen Lerngruppen der Person. Berichtigung: Einträge lassen sich jederzeit ändern oder löschen.".into()
        } else if hb {
            "Auskunft (Art. 15 DSGVO, § 3 BremSchulDSG): Die App erzeugt je Person und Lerngruppe eine Übersicht aller dort gespeicherten Daten als PDF und nennt darin die übrigen Lerngruppen der Person. Für Schülerinnen und Schüler unter sechzehn Jahren üben die Erziehungsberechtigten das Recht aus (§ 3 Satz 2). Berichtigung: Einträge lassen sich jederzeit ändern oder löschen.".into()
        } else if be {
            "Auskunft (Art. 15 DSGVO): Die App erzeugt je Person und Lerngruppe eine Übersicht aller dort gespeicherten Daten als PDF und nennt darin die übrigen Lerngruppen der Person. Vom Recht auf Einsichtnahme nach dem Schulgesetz sind „Zwischenbewertungen und persönliche Aufzeichnungen von Lehrkräften“ ausgenommen (§ 64 Abs. 9 Satz 2 SchulG). Berichtigung: Einträge lassen sich jederzeit ändern oder löschen.".into()
        } else if by || bw || he || rp || sn || th || bb || mv || st || xx {
            "Auskunft (Art. 15 DSGVO): Die App erzeugt je Person und Lerngruppe eine Übersicht aller dort gespeicherten Daten als PDF und nennt darin die übrigen Lerngruppen der Person. Berichtigung: Einträge lassen sich jederzeit ändern oder löschen.".into()
        } else if ni {
            "Auskunft (Art. 15 DSGVO; Verpflichtungserklärung nach PDVLKRdErl Nr. 5): Die App erzeugt je Person und Lerngruppe eine Übersicht aller dort gespeicherten Daten als PDF und nennt darin die übrigen Lerngruppen der Person. Berichtigung: Einträge lassen sich jederzeit ändern oder löschen.".into()
        } else {
            "Auskunft und Einsicht (§ 120 Abs. 9 SchulG, Art. 15 DSGVO): Die App erzeugt je Person und Lerngruppe eine Übersicht aller dort gespeicherten Daten als PDF und nennt darin die übrigen Lerngruppen der Person. Berichtigung: Einträge lassen sich jederzeit ändern oder löschen.".into()
        });
        sections.push(s);

        let mut s = section("11. Unterschriften");
        let sign = if place.is_empty() {
            "Ort, Datum, Unterschrift: ________________________".to_string()
        } else {
            format!("{place}, den ____________   Unterschrift: ________________________")
        };
        s.rows = vec![
            (
                if teacher.is_empty() {
                    "Lehrkraft".into()
                } else {
                    format!("Lehrkraft ({teacher})")
                },
                sign.clone(),
            ),
            (
                if by {
                    "Anzeige zur Kenntnis genommen (Schulleitung)".into()
                } else if rp {
                    "Im Einzelfall genehmigt (Schulleitung, § 89 Abs. 4 ÜSchO)".into()
                } else if sl {
                    "Zur Kenntnis genommen und einverstanden (Schulleitung)".into()
                } else if sn {
                    "Zur Kenntnis genommen (Schulleitung; Erklärung nach Anlage 4 liegt vor)".into()
                } else if sh {
                    "Schriftlich genehmigt (Schulleitung, § 14 Abs. 1 SchulDSVO; wirksam bis vier Jahre nach Ablauf dieses Schuljahres)".into()
                } else if bb {
                    "Gestattet und dokumentiert (Schulleitung, § 5 Abs. 1 DSV)".into()
                } else if hh {
                    "Verpflichtungserklärung abgegeben, Empfangsbestätigung erhalten am (Schulbüro, Nr. 5 Privatgeräte-Richtlinie)".into()
                } else if hb {
                    "Schriftlich verpflichtet und mit der Überwachung einverstanden (§ 4 Abs. 2 Satz 1 BremSchulDSG) am".into()
                } else if be {
                    "Genehmigt (Schulleitung, § 64 Abs. 2 Satz 5 SchulG; Einvernehmen der Schulaufsicht nach § 17 Abs. 5 SchuldatenV hergestellt)".into()
                } else if th {
                    "Schriftlich genehmigt (Schulleitung, Verwaltungsvorschrift vom 5. Mai 2000; Nachweis nach § 136 Abs. 6 ThürSchulO)".into()
                } else if st {
                    "Zur Kenntnis genommen; Einsatz nur auf dienstlichem Gerät, § 84a Abs. 6 geklärt (Schulleitung, § 84a Abs. 5 und 6 SchulG LSA)".into()
                } else if mv {
                    "Im Ausnahmefall erlaubt, Begründung dokumentiert (Schulleitung, § 7 Abs. 1 SchulDSVO M-V); Anzeige an die untere Schulbehörde (§ 7 Abs. 3) am".into()
                } else {
                    "Genehmigt (Schulleitung)".into()
                },
                sign,
            ),
        ];
        sections.push(s);

        // Schwellwertprüfung zur DSFA, nur NRW: Muss-Listen der DSK (Fassung 1.1 vom 17.10.2018)
        // und der LDI NRW für den öffentlichen Bereich (Fassung 0.2, Stand 03.08.2018), beide
        // abgerufen am 20.12.2026; Datenschutzprüfung 20.12.2026, S4. Andere Länder: eigene
        // Listen, nicht geprüft.
        let nw = !(by
            || bw
            || he
            || rp
            || sl
            || sn
            || sh
            || bb
            || hh
            || hb
            || be
            || th
            || ni
            || mv
            || st
            || xx);
        if nw {
            let mut s = section(
                "12. Anhang: Schwellwertprüfung zur Datenschutz-Folgenabschätzung (Art. 35 DSGVO)",
            );
            s.paragraphs.push("Eine Datenschutz-Folgenabschätzung ist nötig, wenn eine Verarbeitung voraussichtlich ein hohes Risiko für die Rechte und Freiheiten der Betroffenen hat (Art. 35 Abs. 1 DSGVO). Die Muss-Liste der Datenschutzkonferenz (Fassung 1.1 vom 17.10.2018, veröffentlicht bei der LDI NRW) und die Liste der LDI NRW für den öffentlichen Bereich (Fassung 0.2, Stand 03.08.2018) nennen diese Verarbeitung nicht (Abruf 20.12.2026). Beide Listen sind nicht abschließend; deshalb hier die neun Kriterien, an denen sich die Listen orientieren:".into());
            s.rows = vec![
                ("a) Vertrauliche oder höchst persönliche Daten".into(), "teilweise: Gesprächsnotizen; Gesundheitsdaten sind nicht vorgesehen".into()),
                ("b) Daten zu schutzbedürftigen Betroffenen".into(), "ja: überwiegend Minderjährige".into()),
                ("c) Datenverarbeitung in großem Umfang".into(), format!("nein: {persons} Personen aus den eigenen Lerngruppen, Geräte einer Lehrkraft")),
                ("d) Systematische Überwachung".into(), "nein: Anwesenheit und Eindrücke nur aus dem eigenen Unterricht".into()),
                ("e) Innovative Nutzung neuer Technologien".into(), "nein".into()),
                ("f) Bewerten oder Einstufen (Scoring)".into(), "teilweise: Leistungsbewertung als schulische Aufgabe; kein Profiling, keine Prognose".into()),
                ("g) Abgleichen oder Zusammenführen von Datensätzen".into(), "nein: nur Schülerlisten der eigenen Lerngruppen".into()),
                ("h) Automatisierte Entscheidung mit Rechtswirkung".into(), "nein: NoKuS setzt keine Noten, Vorschläge sind mit ≈ gekennzeichnet".into()),
                ("i) Betroffene werden an Rechten oder Leistungen gehindert".into(), "nein".into()),
            ];
            s.after.push("Einschätzung, keine Rechtsberatung: Kriterium b ist erfüllt, a und f sind berührt. Für zwei oder mehr Kriterien sehen die Leitlinien in den meisten Fällen eine Folgenabschätzung vor. Dagegen sprechen der geringe Umfang, die verschlüsselte Speicherung nur auf den Geräten der Lehrkraft, das Fehlen automatisierter Entscheidungen und dass die Leistungsbewertung selbst schulrechtlich vorgegeben ist. Ob eine Folgenabschätzung durchzuführen ist, entscheidet die Schule als Verantwortliche mit der oder dem behördlichen Datenschutzbeauftragten; diese Übersicht kann dafür als Grundlage dienen.".into());
            sections.push(s);
        }

        Ok(SelfDoc {
            title: "Selbstdokumentation NoKuS".into(),
            subtitle: if by {
                "Anlage zur Anzeige nach VollzBek DS – Schulen Nr. 3.2.4 (Bayern)".into()
            } else if bw {
                "Anlage zur Genehmigung nach VwV Datenschutz an öffentlichen Schulen Nr. 1.13 (Baden-Württemberg)".into()
            } else if he {
                "Anlage zum Antrag auf Genehmigung nach § 20 Abs. 2 SchDSV (Hessen)".into()
            } else if rp {
                "Anlage zur Genehmigung nach § 89 Abs. 4 ÜSchO (Rheinland-Pfalz)".into()
            } else if sl {
                "Anlage zur Abstimmung mit der Schulleitung nach SchulwDSG und SchulwDSV (Saarland)"
                    .into()
            } else if sn {
                "Anlage zur Erklärung nach Anlage 4 VwV Schuldatenschutz (Sachsen)".into()
            } else if sh {
                "Anlage zum Antrag auf Genehmigung nach § 14 SchulDSVO (Schleswig-Holstein)".into()
            } else if bb {
                "Anlage zur Gestattung nach § 5 DSV (Brandenburg)".into()
            } else if hh {
                "Anlage zur Verpflichtungserklärung nach der Privatgeräte-Richtlinie und § 98 Abs. 5 HmbSG (Hamburg)".into()
            } else if hb {
                "Anlage zur Verpflichtung nach § 4 Abs. 2 BremSchulDSG (Bremen)".into()
            } else if be {
                "Anlage zur Genehmigung nach § 64 Abs. 2 SchulG und § 17 SchuldatenV (Berlin)".into()
            } else if th {
                "Anlage zur Genehmigung und zum Nachweis nach § 136 Abs. 6 ThürSchulO (Thüringen)"
                    .into()
            } else if ni {
                "Anlage zur Genehmigung nach PDVLKRdErl Nr. 2.1 (Niedersachsen)".into()
            } else if mv {
                "Anlage zum Antrag auf Erlaubnis nach § 7 SchulDSVO M-V (Mecklenburg-Vorpommern)"
                    .into()
            } else if st {
                "Anlage zur Abstimmung mit der Schulleitung nach § 84a SchulG LSA (Sachsen-Anhalt)"
                    .into()
            } else if xx {
                "Anlage zur Abstimmung mit der Schulleitung (ohne Bundesland)".into()
            } else {
                "Anlage zur Genehmigung nach § 2 Abs. 2 VO-DV I (Nordrhein-Westfalen)".into()
            },
            sections,
            footer: format!(
                "Erstellt mit NoKuS {} am {} auf dem Gerät „{}“. Vorlage zur Ergänzung; maßgeblich ist das Formular deiner Schule.",
                crate::version(),
                de(input.today),
                input.device
            ),
            devices,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn input(mode: &str) -> SelfDocInput {
        SelfDocInput {
            device: "iPad".into(),
            sync_mode: mode.into(),
            cloud_service: "iCloud Drive".into(),
            cloudkit: false,
            lock_minutes: Some(5),
            hello_minutes: None,
            today: date!(2026 - 11 - 30),
        }
    }

    /// NRW-Schuljahr mit einem gekoppelten PC (Kopplung ist Voraussetzung für jeden Abgleich).
    fn paired_store(dir: &std::path::Path) -> Store {
        let mut s = Store::open(&dir.join("d.db"), &[3; 32]).unwrap();
        crate::demo::build_unmarked(&mut s, date!(2026 - 11 - 30)).unwrap();
        let mut pc = Store::open(&dir.join("p.db"), &[4; 32]).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        s.accept_pairing(&qr, "PC").unwrap();
        s
    }

    fn section_text(d: &SelfDoc, prefix: &str) -> String {
        d.sections
            .iter()
            .find(|s| s.heading.starts_with(prefix))
            .map(|s| s.paragraphs.join("\n"))
            .unwrap_or_default()
    }

    /// iCloud (CloudKit) läuft neben dem Weg zum PC; die Anlage muss ihn nennen und Apple als
    /// Empfänger von Chiffrat und Verbindungsdaten aufführen (Art. 30 Abs. 1 Buchst. d, e DSGVO).
    #[test]
    fn icloud_neben_wlan_und_ohne_pc_weg_wird_genannt() {
        let dir = tempfile::tempdir().unwrap();
        let s = paired_store(dir.path());
        for mode in ["wlan", "off", "folder"] {
            let mut i = input(mode);
            i.cloudkit = true;
            let d = s.self_documentation(&i).unwrap();
            let sync = section_text(&d, "7.");
            let recv = section_text(&d, "5.");
            assert!(
                sync.contains("iCloud-Datenbank (CloudKit)"),
                "{mode}: {sync}"
            );
            assert!(!sync.contains("Kein Abgleich"), "{mode}: {sync}");
            assert!(
                sync.contains("Handreichung des Landes NRW"),
                "{mode}: {sync}"
            );
            assert!(recv.contains("von iCloud (Apple)"), "{mode}: {recv}");
            assert!(recv.contains("außerhalb der EU"), "{mode}: {recv}");
            assert!(!recv.starts_with("Keine Empfänger außerhalb der Schule"));
        }
    }

    /// Datenschutzbeauftragte/r (S1), nachlaufende Kopien (S2) und Schwellwertprüfung (S4, nur NRW).
    #[test]
    fn dsb_kopien_und_schwellwertpruefung() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = paired_store(dir.path());
        let d = s.self_documentation(&input("wlan")).unwrap();
        let row = |d: &SelfDoc| {
            d.sections[0]
                .rows
                .iter()
                .find(|r| r.0.starts_with("Datenschutzbeauftragte"))
                .map(|r| r.1.clone())
                .unwrap()
        };
        assert_eq!(row(&d), BLANK);
        s.set_setting(KEY_DPO, Some("Frau Beispiel, dsb@beispiel.invalid"))
            .unwrap();
        let d = s.self_documentation(&input("wlan")).unwrap();
        assert_eq!(row(&d), "Frau Beispiel, dsb@beispiel.invalid");

        let deletion = section_text(&d, "9.");
        assert!(deletion.contains("30 Tage im Papierkorb"));
        assert!(deletion.contains("die letzten drei bleiben liegen"));
        assert!(deletion.contains("nach 90 Tagen entfernt"));
        assert_eq!(
            crate::folder::TOMBSTONE_KEEP_DAYS,
            90,
            "Text in Abschnitt 9 nachziehen"
        );

        let dsfa = d
            .sections
            .iter()
            .find(|x| x.heading.contains("Schwellwertprüfung"))
            .expect("Schwellwertprüfung in NRW");
        assert_eq!(dsfa.rows.len(), 9);
        assert!(dsfa.after[0].starts_with("Einschätzung, keine Rechtsberatung"));
        // Unterschriften bleiben davor, der Anhang ist der letzte Abschnitt
        assert!(d.sections[d.sections.len() - 2]
            .heading
            .contains("Unterschriften"));

        // Andere Länder: eigene Muss-Listen, nicht geprüft – kein Anhang
        s.conn()
            .execute("UPDATE school_year SET land = 'BY'", [])
            .unwrap();
        let d = s.self_documentation(&input("wlan")).unwrap();
        assert!(!d
            .sections
            .iter()
            .any(|x| x.heading.contains("Schwellwertprüfung")));
    }

    /// Ohne iCloud bleibt die bisherige Fassung: WLAN ohne Cloud, keine Empfänger.
    #[test]
    fn ohne_icloud_keine_empfaenger_und_ohne_kopplung_kein_abgleich() {
        let dir = tempfile::tempdir().unwrap();
        let s = paired_store(dir.path());
        let d = s.self_documentation(&input("wlan")).unwrap();
        assert!(!section_text(&d, "7.").contains("CloudKit"));
        assert!(section_text(&d, "5.").starts_with("Keine Empfänger außerhalb der Schule"));
        let d = s.self_documentation(&input("folder")).unwrap();
        assert!(section_text(&d, "5.").contains("des Cloud-Ordners (iCloud Drive)"));

        // Ohne Kopplung gelten iCloud und Ordner nicht: es geht nichts vom Gerät.
        let dir = tempfile::tempdir().unwrap();
        let mut lone = Store::open(&dir.path().join("l.db"), &[5; 32]).unwrap();
        crate::demo::build_unmarked(&mut lone, date!(2026 - 11 - 30)).unwrap();
        let mut i = input("folder");
        i.cloudkit = true;
        let d = lone.self_documentation(&i).unwrap();
        assert!(section_text(&d, "7.").contains("Kein Abgleich"));
        assert!(section_text(&d, "5.").starts_with("Keine Empfänger außerhalb der Schule"));
    }

    /// Beispiel als Markdown zum Gegenlesen (erfundene Testdaten, WLAN-Abgleich mit einem PC):
    /// `NOKUS_SELFDOC_OUT=datei.md cargo test -p nokus-core -- --ignored selfdoc_beispiel`
    #[test]
    #[ignore]
    fn selfdoc_beispiel() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        let mut pc = Store::open(&dir.path().join("p.db"), &[4; 32]).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        s.accept_pairing(&qr, "PC").unwrap();
        let d = s.self_documentation(&input("wlan")).unwrap();
        let mut md = format!("# {}\n\n*{}*\n", d.title, d.subtitle);
        for sec in &d.sections {
            md.push_str(&format!("\n## {}\n\n", sec.heading));
            for p in &sec.paragraphs {
                md.push_str(&format!("{p}\n\n"));
            }
            if !sec.rows.is_empty() {
                md.push_str("| | |\n|---|---|\n");
                for (l, r) in &sec.rows {
                    md.push_str(&format!("| {l} | {r} |\n"));
                }
                md.push('\n');
            }
            for p in &sec.after {
                md.push_str(&format!("{p}\n\n"));
            }
            for c in &sec.checklist {
                md.push_str(&format!("- [ ] {c}\n"));
            }
        }
        md.push_str(&format!("\n---\n{}\n", d.footer));
        std::fs::write(std::env::var("NOKUS_SELFDOC_OUT").unwrap(), md).unwrap();
    }

    #[test]
    fn dokumentation_mit_testdaten() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        let d = s.self_documentation(&input("off")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(text.contains("5 Lerngruppen"), "{text}");
        assert!(text.contains("Nr. 10") && text.contains("Nr. 11") && text.contains("Nr. 12"));
        assert!(text.contains("Nr. 7"), "Noten42-Kennungen der Q2 fehlen");
        assert!(text.contains("31.12.2028"));
        assert!(text.contains("Kein Abgleich"));
        assert!(text.contains("spätestens nach 5 Minuten"));
        // keine Schülernamen in der Dokumentation
        let first = s.courses(s.school_years().unwrap()[0].id).unwrap()[0].id;
        let name = s.members(first, date!(2026 - 11 - 30)).unwrap()[0]
            .last_name
            .clone();
        assert!(!text.contains(&name));
    }

    #[test]
    fn niedersachsen_nach_erlass() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'NI'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("off")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Niedersachsen"));
        assert!(!text.contains("VO-DV"), "NRW-Norm in der NI-Fassung");
        assert!(text.contains("PDVLKRdErl Nr. 4.3") && text.contains(&de(end)));
        // iPad: Hinweis auf Nr. 1.1 gleich oben
        assert!(d.sections[0]
            .paragraphs
            .iter()
            .any(|p| p.contains("Nr. 1.1")));
        // PC: kein Warnabsatz in Abschnitt 1, aber der Hinweis bei den Geräten
        let pc = SelfDocInput {
            lock_minutes: None,
            ..input("off")
        };
        let d = s.self_documentation(&pc).unwrap();
        assert_eq!(d.sections[0].paragraphs.len(), 1);
        assert!(d.sections[5].after.iter().any(|p| p.contains("Nr. 1.1")));
    }

    #[test]
    fn bayern_anzeige_statt_genehmigung() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'BY'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("off")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Bayern") && d.subtitle.contains("Anzeige"));
        assert!(!text.contains("VO-DV"), "NRW-Norm in der BY-Fassung");
        assert!(!text.contains("PDVLKRdErl"), "NI-Norm in der BY-Fassung");
        assert!(!text.contains("Genehmigt"));
        assert!(text.contains("Nr. 3.3.2.3") && text.contains("Nr. 3.3.2.5"));
        assert!(text.contains("Nr. 3.3.1 Buchst. a") && text.contains("Nr. 3.3.1 Buchst. h"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "BY"))));
        // kein Tablet-Verbot wie in Niedersachsen: nur ein Absatz in Abschnitt 1
        assert_eq!(d.sections[0].paragraphs.len(), 1);
    }

    #[test]
    fn baden_wuerttemberg_genehmigung_mit_ministeriumsvorlage() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'BW'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("cloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Baden-Württemberg") && d.subtitle.contains("Nr. 1.13"));
        assert!(!text.contains("VO-DV"), "NRW-Norm in der BW-Fassung");
        assert!(!text.contains("SchulG"), "NRW-Norm in der BW-Fassung");
        assert!(!text.contains("PDVLKRdErl"), "NI-Norm in der BW-Fassung");
        assert!(!text.contains("BaySchO"), "BY-Norm in der BW-Fassung");
        assert!(text.contains("it.kultus-bw.de"));
        assert!(text.contains("Notenbuch-/Zeugnisdaten"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "BW"))));
    }

    #[test]
    fn hessen_antrag_nach_schdsv() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'HE'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("off")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Hessen") && d.subtitle.contains("§ 20 Abs. 2 SchDSV"));
        assert!(!text.contains("VO-DV"), "NRW-Norm in der HE-Fassung");
        assert!(!text.contains("SchulG"), "NRW-Norm in der HE-Fassung");
        assert!(!text.contains("PDVLKRdErl"), "NI-Norm in der HE-Fassung");
        assert!(!text.contains("BaySchO"), "BY-Norm in der HE-Fassung");
        assert!(
            !text.contains("VwV Datenschutz"),
            "BW-Norm in der HE-Fassung"
        );
        assert!(text.contains("Nr. 6.11") && text.contains("Nr. 6.12"));
        assert!(text.contains("§ 17 Abs. 3"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "HE"))));
        assert_eq!(d.sections[0].paragraphs.len(), 1);
    }

    #[test]
    fn rheinland_pfalz_genehmigung_nach_uescho() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'RP'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Rheinland-Pfalz") && d.subtitle.contains("§ 89 Abs. 4 ÜSchO"));
        for other in [
            "VO-DV",
            "SchulG",
            "PDVLKRdErl",
            "BaySchO",
            "VwV Datenschutz",
            "SchDSV",
        ] {
            assert!(!text.contains(other), "{other} in der RP-Fassung");
        }
        // Einverständnis zur Kontrolle des Geräts, Löschfrist nach § 90 Abs. 2
        assert!(text.contains("kontrolliert werden kann"));
        assert!(text.contains("§ 90 Abs. 2"));
        assert!(text.contains("§ 90 Abs. 1 ÜSchO"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "RP"))));
        assert!(d.sections[3].heading.contains("§ 89 Abs. 2 ÜSchO"));
    }

    #[test]
    fn saarland_abstimmung_nach_schulwdsg() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'SL'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Saarland") && d.subtitle.contains("SchulwDSG"));
        for other in [
            "VO-DV",
            "SchulG",
            "PDVLKRdErl",
            "BaySchO",
            "VwV Datenschutz",
            "SchDSV",
            "ÜSchO",
            "Genehmigung nötig",
        ] {
            assert!(!text.contains(other), "{other} in der SL-Fassung");
        }
        // keine Genehmigungsregel, Datenarten nach § 5 SchulwDSV, Löschfrist als Auslegung
        assert!(text.contains("keine eigene Genehmigungsregel"));
        assert!(text.contains("§ 10 SchulwDSG"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "SL"))));
        assert!(d.sections[3].heading.contains("§ 5 SchulwDSV"));
        assert!(d.sections[8].heading.contains("§ 9 SchulwDSG"));
    }

    #[test]
    fn sachsen_erklaerung_nach_anlage_4() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'SN'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Sachsen") && d.subtitle.contains("Anlage 4"));
        for other in [
            "VO-DV",
            "SchulG",
            "PDVLKRdErl",
            "BaySchO",
            "VwV Datenschutz",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "Genehmigung nötig",
        ] {
            assert!(!text.contains(other), "{other} in der SN-Fassung");
        }
        // Speichern auf privaten Geräten nur mit Ausnahme des Landesamtes (V.4 b)
        assert!(text.contains("Landesamt für Schule und Bildung"));
        assert!(text.contains("V.5 a"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "SN"))));
        assert!(d.sections[3].heading.contains("V.2"));
        assert!(d.sections[8].heading.contains("III.3"));
    }

    #[test]
    fn schleswig_holstein_genehmigung_nach_schuldsvo() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[4; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'SH'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Schleswig-Holstein") && d.subtitle.contains("§ 14 SchulDSVO"));
        for other in [
            "VO-DV",
            "PDVLKRdErl",
            "BaySchO",
            "VwV",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "Genehmigung nötig",
            "§ 120 Abs. 9",
        ] {
            assert!(!text.contains(other), "{other} in der SH-Fassung");
        }
        // Zusicherungen nach § 14 Abs. 2 Nr. 1, Geltungsdauer, lokales Notizbuch
        assert!(text.contains("§ 14 Abs. 2 Nr. 1 SchulDSVO"));
        assert!(text.contains("§ 13 Abs. 3 SchulDSVO"));
        assert!(text.contains("vier Jahre"));
        // Notizen der Lehrkraft: keine Betroffenenrechte, Übermittlung nur an Schulaufsicht/Gericht
        assert!(d.sections[9].paragraphs[0].contains("§ 30 Abs. 10 SchulG"));
        assert!(d.sections[4].paragraphs[1].contains("Schulaufsichtsbehörde"));
        // Löschfrist zwei Jahre nach Ablauf des Schuljahres (§ 15 Abs. 2 SchulDSVO)
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "SH"))));
        assert!(d.sections[3].heading.contains("§ 13 Abs. 4"));
        assert!(d.sections[8].heading.contains("§ 15"));
    }

    #[test]
    fn ohne_bundesland_ohne_landesnormen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[6; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'XX'", [])
            .unwrap();
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("ohne Bundesland"));
        for other in [
            "VO-DV",
            "SchulG",
            "NRW",
            "PDVLKRdErl",
            "BaySchO",
            "VwV",
            "SchDSV",
            "SchulDSVO",
            "§ 120",
            "§ 50",
        ] {
            assert!(
                !text.contains(other),
                "{other} in der Fassung ohne Bundesland"
            );
        }
        assert!(text.contains("Schulleitung"));
        assert!(d.sections[8].heading.contains("DSGVO"));
        // eigene Frist ersetzt den vorläufigen Text
        s.set_retention_months(Some(18)).unwrap();
        let d = s.self_documentation(&input("icloud")).unwrap();
        let nine = d.sections[8].paragraphs.join(" ");
        assert!(nine.contains("18 Monate") && !nine.contains("vorläufig"));
        assert!(nine.contains("31.01.2029"), "{nine}");
    }

    #[test]
    fn thueringen_nachweis_nach_schulordnung() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[5; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'TH'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Thüringen") && d.subtitle.contains("§ 136 Abs. 6"));
        for other in [
            "VO-DV",
            "PDVLKRdErl",
            "BaySchO",
            "VwV Schuldatenschutz",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "SchulDSVO",
            "Genehmigung nötig",
            "§ 120 Abs. 9",
        ] {
            assert!(!text.contains(other), "{other} in der TH-Fassung");
        }
        // schriftliche Genehmigung (VwV vom 05.05.2000, nach TLfDI) und Nachweis (§ 136 Abs. 6)
        assert!(d.sections[0].heading.contains("Genehmigung"));
        assert!(text.contains("5. Mai 2000") && text.contains("Z/Z5/02 803"));
        assert!(text.contains("Landesbeauftragten für den Datenschutz"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "TH"))));
        assert!(d.sections[7].heading.contains("§ 136"));
        assert!(d.sections[8].heading.contains("§ 136 Abs. 9 und 10"));
    }

    #[test]
    fn brandenburg_gestattung_nach_dsv() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[6; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'BB'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Brandenburg") && d.subtitle.contains("§ 5 DSV"));
        for other in [
            "VO-DV",
            "PDVLKRdErl",
            "BaySchO",
            "VwV",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "SchulDSVO",
            "ThürSchulO",
            "Genehmigung nötig",
            "§ 120 Abs. 9",
        ] {
            assert!(!text.contains(other), "{other} in der BB-Fassung");
        }
        assert!(d.sections[0].heading.contains("Gestattung"));
        assert!(text.contains("ist zu dokumentieren"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "BB"))));
        assert!(d.sections[3].heading.contains("DSV"));
        assert!(d.sections[7].heading.contains("§ 11 Abs. 2 DSV"));
        assert!(d.sections[8].heading.contains("§ 12 Abs. 1 DSV"));
    }

    #[test]
    fn hamburg_warnt_auch_beim_wlan_abgleich() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[14; 32]).unwrap();
        // ohne Beispieldaten: im Beispiel ist das Koppeln gesperrt
        s.create_school_year(
            "2026/27",
            date!(2026 - 08 - 01),
            date!(2027 - 07 - 31),
            "HH",
        )
        .unwrap();
        let mut pc = Store::open(&dir.path().join("p.db"), &[15; 32]).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        s.accept_pairing(&qr, "PC").unwrap();
        let d = s.self_documentation(&input("wlan")).unwrap();
        let text = serde_json::to_string(&d.sections[6]).unwrap();
        assert!(text.contains("lokalen WLAN"));
        assert!(text.contains("grundsätzlich unzulässig"));
    }

    #[test]
    fn hamburg_dokumentation_nach_hmbsg() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[8; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'HH'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Hamburg") && d.subtitle.contains("§ 98 Abs. 5 HmbSG"));
        for other in [
            "VO-DV",
            "Anlage 3 Teil I",
            "PDVLKRdErl",
            "BaySchO",
            "VwV",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "SchulDSVO",
            "ThürSchulO",
            " DSV",
            "SchuldatenV",
            "Genehmigung nötig",
            "§ 120 Abs. 9",
        ] {
            assert!(!text.contains(other), "{other} in der HH-Fassung");
        }
        assert!(d.sections[0].heading.contains("Nutzung"));
        assert!(text.contains("sachliche Gründe"));
        assert!(text.contains("§ 3 Abs. 4 Schul-Datenschutzverordnung"));
        // Richtlinie vom 1. Juli 1997: Verpflichtungserklärung, Diensträume, Löschfrist
        assert!(text.contains("Empfangsbestätigung"));
        assert!(text.contains("in Diensträumen ist grundsätzlich unzulässig"));
        assert!(text.contains("spätestens nach dem Ende des jeweils nächsten Schuljahres"));
        assert!(d.sections[3].heading.contains("Privatgeräte-Richtlinie"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "HH"))));
        assert!(d.sections[3].heading.contains("§ 1 Abs. 1 Nr. 1"));
        assert!(d.sections[7].heading.contains("§ 98 Abs. 5 HmbSG"));
        assert!(d.sections[8]
            .heading
            .contains("§ 4 Schul-Datenschutzverordnung"));
    }

    #[test]
    fn bremen_verpflichtung_nach_bremschuldsg() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[9; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'HB'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Bremen") && d.subtitle.contains("§ 4 Abs. 2 BremSchulDSG"));
        for other in [
            "VO-DV",
            "Anlage 3 Teil I",
            "PDVLKRdErl",
            "BaySchO",
            "VwV",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "SchulDSVO",
            "ThürSchulO",
            " DSV",
            "SchuldatenV",
            "HmbSG",
            "Genehmigung nötig",
            "§ 120 Abs. 9",
        ] {
            assert!(!text.contains(other), "{other} in der HB-Fassung");
        }
        assert!(d.sections[0].heading.contains("Verpflichtung"));
        assert!(text.contains("mit der Überwachung"));
        assert!(text.contains("spätestens nach dem Ende des jeweils nächsten Schuljahres"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "HB"))));
        assert!(d.sections[3].heading.contains("BremSchulDSG"));
        assert!(d.sections[7].heading.contains("§ 4 Abs. 2 BremSchulDSG"));
        assert!(d.sections[8].heading.contains("§ 4 Abs. 2 BremSchulDSG"));
    }

    #[test]
    fn mecklenburg_vorpommern_erlaubnis_im_ausnahmefall() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[11; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'MV'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Mecklenburg-Vorpommern") && d.subtitle.contains("§ 7"));
        for other in [
            "VO-DV",
            "Anlage 3 Teil I",
            "PDVLKRdErl",
            "BaySchO",
            "VwV",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "ThürSchulO",
            " DSV",
            "SchuldatenV",
            "HmbSG",
            "BremSchulDSG",
            "Genehmigung nötig",
            "§ 120 Abs. 9",
        ] {
            assert!(!text.contains(other), "{other} in der MV-Fassung");
        }
        assert!(d.sections[0].heading.contains("Erlaubnis"));
        assert!(text.contains("grundsätzlich nicht zulässig"));
        assert!(text.contains("§ 70 Abs. 6 SchulG M-V"));
        assert!(text.contains("zu Kontrollzwecken"));
        assert!(text.contains("untere Schulbehörde") || text.contains("unteren Schulbehörde"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "MV"))));
        assert!(d.sections[3].heading.contains("Anlage 2 Nr. I"));
        assert!(text.contains("Nr. 10 (Zeiten des Fernbleibens"));
        assert!(d.sections[7].heading.contains("§ 7 Abs. 4 SchulDSVO M-V"));
        assert!(d.sections[8].heading.contains("§ 6 Abs. 6 SchulDSVO M-V"));
    }

    #[test]
    fn sachsen_anhalt_nur_dienstliche_geraete() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[13; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'ST'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Sachsen-Anhalt") && d.subtitle.contains("§ 84a SchulG LSA"));
        for other in [
            "VO-DV",
            "Anlage 3 Teil I",
            "PDVLKRdErl",
            "BaySchO",
            "VwV",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "SchulDSVO",
            "ThürSchulO",
            " DSV",
            "SchuldatenV",
            "HmbSG",
            "BremSchulDSG",
            "Genehmigung nötig",
            "§ 120 Abs. 9",
        ] {
            assert!(!text.contains(other), "{other} in der ST-Fassung");
        }
        assert!(d.sections[0].heading.contains("Abstimmung"));
        assert!(text.contains("dienstlichen digitalen Endgeräte zu nutzen"));
        assert!(text.contains("Zwei-Faktor-Authentisierung"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "ST"))));
        assert!(d.sections[3].heading.contains("§ 84a Abs. 1 SchulG LSA"));
        assert!(d.sections[7].heading.contains("§ 84a Abs. 6 SchulG LSA"));
        assert!(d.sections[8].heading.contains("§ 84e Abs. 2 SchulG LSA"));
    }

    #[test]
    fn berlin_genehmigung_nach_schulg() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[7; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        s.conn()
            .execute("UPDATE school_year SET land = 'BE'", [])
            .unwrap();
        let end = s.school_years().unwrap()[0].end;
        let d = s.self_documentation(&input("icloud")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(d.subtitle.contains("Berlin") && d.subtitle.contains("§ 64 Abs. 2 SchulG"));
        for other in [
            "VO-DV",
            "Anlage 3 Teil I",
            "PDVLKRdErl",
            "BaySchO",
            "VwV",
            "SchDSV",
            "ÜSchO",
            "SchulwDSG",
            "SchulDSVO",
            "ThürSchulO",
            " DSV",
            "Genehmigung nötig",
            "§ 120 Abs. 9",
        ] {
            assert!(!text.contains(other), "{other} in der BE-Fassung");
        }
        assert!(text.contains("schriftlich zur Beachtung"));
        assert!(text.contains("§ 17 Abs. 5 SchuldatenV"));
        assert!(text.contains(&de(crate::retention::deadline_for_land(end, "BE"))));
        assert!(d.sections[7].heading.contains("§ 64 Abs. 2 Satz 5 SchulG"));
        assert!(d.sections[8].heading.contains("§ 16 SchuldatenV"));
    }

    #[test]
    fn angaben_der_lehrkraft_vorausgefuellt() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        let mut pc = Store::open(&dir.path().join("p.db"), &[4; 32]).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        s.accept_pairing(&qr, "PC").unwrap();
        let blank = s.self_documentation(&input("wlan")).unwrap();
        assert_eq!(blank.devices.len(), 2);
        assert!(serde_json::to_string(&blank).unwrap().contains(BLANK));

        s.set_setting(KEY_TEACHER, Some("Erika Beispiel")).unwrap();
        s.set_setting(KEY_SCHOOL, Some("Muster-Gymnasium")).unwrap();
        s.set_setting(KEY_PLACE, Some("Musterstadt")).unwrap();
        s.set_setting(&blank.devices[0].owner_key, Some("dienstlich"))
            .unwrap();
        s.set_setting(&blank.devices[1].owner_key, Some("privat"))
            .unwrap();
        s.set_setting(&blank.devices[1].name_key, Some("Laptop zu Hause"))
            .unwrap();
        let d = s.self_documentation(&input("wlan")).unwrap();
        let rows = |i: usize| d.sections[i].rows.clone();
        assert_eq!(rows(0)[0].1, "Erika Beispiel");
        assert_eq!(rows(0)[1].1, "Muster-Gymnasium, Musterstadt");
        let geraete = rows(5);
        assert!(geraete[0].1.contains("☐ privat  ☒ dienstlich"));
        assert!(geraete[1].1.contains("☒ privat") && geraete[1].1.contains("Laptop zu Hause"));
        // Nach den Unterschriften kann in NRW noch der Anhang zur Schwellwertprüfung folgen
        let sign = d
            .sections
            .iter()
            .find(|x| x.heading.contains("Unterschriften"))
            .unwrap()
            .rows[0]
            .clone();
        assert_eq!(sign.0, "Lehrkraft (Erika Beispiel)");
        assert!(sign.1.starts_with("Musterstadt, den"));
    }

    #[test]
    fn cloud_ordner_mit_hinweis() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[3; 32]).unwrap();
        let mut pc = Store::open(&dir.path().join("p.db"), &[4; 32]).unwrap();
        let qr = pc.start_pairing("iPad").unwrap();
        s.accept_pairing(&qr, "Schreibtisch-PC").unwrap();
        let d = s.self_documentation(&input("folder")).unwrap();
        let text = serde_json::to_string(&d).unwrap();
        assert!(text.contains("Schreibtisch-PC"));
        assert!(text.contains("Cloud-Ordner (iCloud Drive)"));
        assert!(text.contains("Zustimmung der Schulleitung"));
        let mut pc_input = input("wlan");
        pc_input.device = "PC (Windows)".into();
        pc_input.lock_minutes = None;
        let t = serde_json::to_string(&s.self_documentation(&pc_input).unwrap()).unwrap();
        assert!(t.contains("DPAPI") && t.contains("lokalen WLAN"));
        assert!(t.contains("Bildschirmsperre nach höchstens 15 Minuten"));
        // App-Sperre mit Windows Hello (S5)
        pc_input.hello_minutes = Some(5);
        let t = serde_json::to_string(&s.self_documentation(&pc_input).unwrap()).unwrap();
        assert!(t.contains("App-Sperre mit Windows Hello beim Start und nach 5 Minuten"));
        pc_input.hello_minutes = Some(0);
        let t = serde_json::to_string(&s.self_documentation(&pc_input).unwrap()).unwrap();
        assert!(!t.contains("Windows Hello"));
    }
}
