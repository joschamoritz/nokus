//! Löschfristen nach § 9 Abs. 2 VO-DV I: Daten auf privaten Geräten werden ein Jahr nach Ablauf
//! des Kalenderjahres gelöscht, in dem die Lehrkraft die Schülerin oder den Schüler zuletzt
//! unterrichtet hat.
//!
//! Als „zuletzt unterrichtet“ gilt einheitlich das **Ende des Schuljahres**, in dem die Person
//! zuletzt Mitglied einer eigenen Lerngruppe war (Entscheidung 30.11.2026). Frist = 31.12. des
//! Folgejahres. NoKuS erinnert und löscht auf Knopfdruck; über den Abgleich auch auf dem anderen
//! Gerät (Löschmarken). Das Löschprotokoll enthält keine Personendaten.
//!
//! Niedersachsen (PDVLKRdErl Nr. 4.3): keine Jahresfrist, die Frist ist das Ende des letzten
//! Schuljahres. Bayern (BaySchO Anlage 1 Abschnitt 2 Nr. 5): 30.09. nach dem Ende des letzten
//! Schuljahres. Baden-Württemberg (VwV Datenschutz an öffentlichen Schulen, Anlage 1): Ende des
//! nächsten Schuljahres. Maßgeblich ist das Land dieses Schuljahres ([`deadline_for_land`]).

use rusqlite::params;
use serde::Serialize;
use time::{Date, Duration, Month};
use uuid::Uuid;

use crate::store::Store;
use crate::CoreError;

/// So viele Tage vor der Frist erscheint sie als „bald fällig“.
pub const SOON_DAYS: i64 = 90;

/// Personen mit derselben Frist (alle, deren letztes Schuljahr gleich ist).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RetentionGroup {
    /// Bezeichnung des Schuljahres; leer bei Personen ohne Lerngruppe
    pub school_year: String,
    pub school_year_end: Option<Date>,
    /// Spätester Löschtermin
    pub deadline: Date,
    pub persons: u32,
    /// Lerngruppen des Schuljahres (Namen, keine Personen)
    pub courses: Vec<String>,
    pub due: bool,
    pub soon: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DeletionReport {
    pub persons: u32,
    pub courses: u32,
    pub school_years: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeletionLogEntry {
    pub done_on: String,
    pub persons: u32,
    pub courses: u32,
    pub school_years: u32,
}

/// Frist zu einem Schuljahresende in NRW: 31.12. des Folgejahres.
pub fn deadline_for(end: Date) -> Date {
    Date::from_calendar_date(end.year() + 1, Month::December, 31).expect("gültiges Datum")
}

/// Frist nach dem Land des letzten Schuljahres.
///
/// - Niedersachsen: Daten nur so lange, wie die Lehrkraft die Person unterrichtet, danach zu
///   vernichten (PDVLKRdErl Nr. 4.3) – also das Ende des letzten Schuljahres selbst.
/// - Bayern: „spätestens zum 30. September des Schuljahres …, das dem Schuljahr nachfolgt, in dem
///   die Daten zuletzt verarbeitet wurden“ (BaySchO Anlage 1 Abschnitt 2 Nr. 5 Satz 2) – also
///   der 30.09. nach dem Ende des letzten Schuljahres.
/// - Baden-Württemberg: „spätestens nach dem Ende des nächsten Schuljahres“ (VwV Datenschutz an
///   öffentlichen Schulen, Anlage 1) – also das Ende des letzten Schuljahres plus ein Jahr.
/// - Hessen: „spätestens ein Jahr nach dem Ende des jeweiligen Schuljahres, in dem sie
///   angefallen sind“ (§ 17 Abs. 3 Satz 2 SchDSV) – Ende plus ein Jahr, und zwar je Schuljahr der
///   Daten, nicht je Person (siehe `per_year`).
/// - Rheinland-Pfalz: löschen, „sobald ihre Kenntnis … nicht mehr erforderlich ist, spätestens
///   jedoch ein Jahr nach dem Ende des Schuljahres, in dem die Schülerin oder der Schüler die
///   Schule verlassen hat“ (§ 90 Abs. 2 ÜSchO). Den Schulabgang kennt NoKuS nicht; es rechnet mit
///   dem Ende des letzten eigenen Schuljahres plus ein Jahr, das liegt nie später.
/// - Saarland: Für Unterlagen der Lehrkraft gibt es keine eigene Frist. § 9 Abs. 1 SchulwDSG
///   regelt die Aufbewahrung der Schulunterlagen (fünf Jahre nach dem Ausscheiden); für die
///   Notizen der Lehrkraft gilt die Erforderlichkeit (§ 5 Abs. 1 SchulwDSG). NoKuS rechnet wie
///   Hessen und Rheinland-Pfalz mit dem Ende des Schuljahres plus ein Jahr (Auslegung).
/// - Sachsen: Auf privaten Geräten lösche die Lehrkraft die Daten „grundsätzlich spätestens am
///   letzten Tag des jeweiligen Schuljahres“ (VwV Schuldatenschutz, Anlage 4 Nr. 2 Buchst. b;
///   dazu III.3 und V.4 d). Frist ist das Ende des Schuljahres selbst, und zwar je Schuljahr der
///   Daten, nicht je Person (siehe `per_year`; Nutzerentscheidung 09.12.2026).
/// - Schleswig-Holstein: Notizen der Lehrkraft zur Leistungsbewertung sind „noch für zwei Jahre
///   nach Ablauf des Schuljahres“ aufzubewahren, in dem die Leistung bewertet wurde (§ 15 Abs. 2
///   SchulDSVO), danach zu löschen (§ 15 Abs. 1). Ende des Schuljahres plus zwei Jahre.
/// - Thüringen: automatisiert verarbeitete Daten sind zu löschen, „sobald ihre Kenntnis für den
///   Verantwortlichen zur Erfüllung seiner Aufgabe nicht mehr erforderlich ist“ (§ 136 Abs. 10
///   Satz 4 ThürSchulO). Die Fristen in § 136 Abs. 8 und 9 (Notenbücher zwei Jahre nach der
///   Einschränkung ein Jahr nach dem Schulabgang) gelten für die Akten der Schule. NoKuS rechnet
///   wie in Sachsen mit dem Ende des Schuljahres plus ein Jahr (Auslegung).
/// - Brandenburg: sonstige Daten „nach Abschluss des Zwecks, für den sie erhoben wurden“ löschen,
///   spätestens beim Verlassen der Schule (§ 12 Abs. 1 Satz 3 DSV); Notenbücher drei Jahre
///   (Nr. 3) betreffen die Schule. Auslegung wie Thüringen: Ende des Schuljahres plus ein Jahr.
/// - Berlin: löschen, „sobald und soweit ihre Speicherung zur Erfüllung der schulischen Aufgaben
///   nicht mehr erforderlich ist“ (§ 16 Abs. 1 SchuldatenV); die Fristen in Abs. 2 und 3 gelten
///   für Schülerunterlagen und Bücher der Schule. Auslegung wie Brandenburg: plus ein Jahr.
/// - Hamburg: löschen, soweit die Daten „für die Erfüllung der schulischen Aufgaben nicht mehr
///   erforderlich sind“ (§ 4 Abs. 1 Schul-Datenschutzverordnung); die Fristen in Abs. 2 gelten
///   für Akten, Klassenbücher und Kurshefte der Schule. Für private Geräte der Lehrkräfte: löschen,
///   sobald die Unterrichtung nicht mehr obliegt, „spätestens nach dem Ende des jeweils nächsten
///   Schuljahres“ (Nr. 2 der Richtlinie vom 1. Juli 1997, MBlSchul 1997 S. 65). NoKuS erinnert
///   am Ende des letzten Schuljahres, in dem du die Person unterrichtet hast (Nutzerentscheidung
///   09.12.2026); die Spätestgrenze nennt der Regeltext.
/// - Mecklenburg-Vorpommern: „unwiderruflich zu löschen, wenn ihre Kenntnis für die
///   Aufgabenerfüllung nicht mehr erforderlich ist“ (§ 6 Abs. 6 SchulDSVO M-V); die 15 Jahre für
///   Notenbücher und Notenlisten (§ 5 Abs. 1 Nr. 2) gelten für die Akten der Schule. Auslegung:
///   plus ein Jahr.
/// - Sachsen-Anhalt: „nach Abschluss der Aufgabe zu löschen, für die sie erhoben und gespeichert
///   wurden“ (§ 84e Abs. 2 SchulG LSA); die zwei Jahre für Notenbücher (RdErl. Schülerstammblatt
///   Nr. 9.1.1 Buchst. g) gelten für den Datenbestand der Schule. Auslegung: plus ein Jahr.
/// - sonst (NRW und noch nicht geprüfte Länder): 31.12. des Folgejahres (§ 9 Abs. 2 VO-DV I).
pub fn deadline_for_land(end: Date, land: &str) -> Date {
    match crate::laender::code(land).as_str() {
        "NI" | "HH" | "SN" => end,
        "BY" => {
            // der nächste 30. September nach dem Ende des Schuljahres; ist in NoKuS ein Ende im
            // September eingetragen, zählt der 30.09. desselben Jahres, solange er noch folgt
            // (vorher sprang die Frist dann ein ganzes Jahr weiter)
            let year = if (end.month() as u8, end.day()) < (9, 30) {
                end.year()
            } else {
                end.year() + 1
            };
            Date::from_calendar_date(year, Month::September, 30).expect("gültiges Datum")
        }
        "BW" | "HE" | "RP" | "SL" | "TH" | "BB" | "BE" | "HB" | "MV" | "ST" => {
            Date::from_calendar_date(end.year() + 1, end.month(), end.day())
                .unwrap_or_else(|_| end + Duration::days(365))
        }
        "SH" => Date::from_calendar_date(end.year() + 2, end.month(), end.day())
            .unwrap_or_else(|_| end + Duration::days(730)),
        _ => deadline_for(end),
    }
}

/// Einstellung mit der eigenen Löschfrist in Monaten nach dem Ende des Schuljahres; wird mit den
/// anderen Geräten abgeglichen.
pub const RETENTION_SETTING: &str = "retention_months";

/// Höchstwert der eigenen Löschfrist (zehn Jahre).
pub const RETENTION_MAX_MONTHS: u32 = 120;

/// Frist mit eigener Einstellung: Ohne Bundesland gilt die eigene Frist allein; in einem Land
/// gilt die frühere von eigener und gesetzlicher Frist – früher löschen ist erlaubt, länger
/// aufbewahren nicht.
pub fn deadline_with(end: Date, land: &str, own_months: Option<u32>) -> Date {
    let legal = deadline_for_land(end, land);
    let Some(m) = own_months else {
        return legal;
    };
    let total = end.year() * 12 + (end.month() as i32 - 1) + m as i32;
    let (year, month) = (total.div_euclid(12), total.rem_euclid(12) as u8 + 1);
    let month = Month::try_from(month).expect("1 bis 12");
    let day = end.day().min(month.length(year));
    let own = Date::from_calendar_date(year, month, day).expect("gültiges Datum");
    if crate::laender::code(land) == crate::laender::OHNE_LAND {
        own
    } else {
        own.min(legal)
    }
}

/// Regel zur Löschfrist für die Oberflächen: (Norm, Erklärung). Noch nicht geprüfte Länder
/// bekommen die NRW-Regel mit Hinweis, weil [`deadline_for_land`] dort wie in NRW rechnet.
pub fn rule_for_land(land: &str) -> (&'static str, &'static str) {
    match crate::laender::code(land).as_str() {
        "NI" => (
            "PDVLKRdErl Nr. 4.3",
            "Gespeichert wird nur, solange du die Person unterrichtest; danach werden die Daten gelöscht (PDVLKRdErl Nr. 4.3). Als Ende gilt das Ende des Schuljahres. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "BY" => (
            "BaySchO Anlage 1 Abschnitt 2 Nr. 5",
            "Gelöscht wird spätestens zum 30. September des Schuljahres, das auf das letzte Schuljahr mit deinen Daten zu der Person folgt (BaySchO Anlage 1 Abschnitt 2 Nr. 5). Als Zeitpunkt gilt das Ende des Schuljahres. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "BW" => (
            "VwV Datenschutz an öffentlichen Schulen, Anlage 1",
            "Gelöscht wird spätestens nach dem Ende des Schuljahres, das auf das letzte Schuljahr mit der Person folgt (VwV Datenschutz an öffentlichen Schulen, Anlage 1). Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "HE" => (
            "§ 17 Abs. 3 SchDSV",
            "Gelöscht wird, sobald du die Daten nicht mehr brauchst, spätestens ein Jahr nach dem Ende des Schuljahres, in dem sie angefallen sind (§ 17 Abs. 3 SchDSV). Bei einem Widerspruchs- oder Klageverfahren verlängert sich die Frist bis zu dessen Abschluss. Die Frist gilt je Schuljahr: Ein Jahr nach dem Ende eines Schuljahres löscht NoKuS dessen Lerngruppen mit allen Einträgen, auch wenn du die Personen im nächsten Schuljahr weiter unterrichtest.",
        ),
        "RP" => (
            "§ 90 Abs. 2 ÜSchO",
            "Gelöscht wird, sobald du die Daten nicht mehr brauchst, spätestens ein Jahr nach dem Ende des Schuljahres, in dem die Person die Schule verlassen hat (§ 90 Abs. 2 ÜSchO). Den Schulabgang kennt NoKuS nicht; es rechnet mit dem Ende des letzten Schuljahres, in dem du die Person unterrichtet hast, plus ein Jahr. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "SL" => (
            "§ 5 Abs. 1 SchulwDSG",
            "Gespeichert werden darf nur, was du noch brauchst (§ 5 Abs. 1 SchulwDSG). Eine eigene Frist für die Unterlagen der Lehrkraft gibt es im Saarland nicht; die fünf Jahre in § 9 SchulwDSG gelten für die Akten der Schule. Ans Löschen erinnert NoKuS ein Jahr nach dem Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast. Kläre mit deiner Schulleitung, ob deine Notenliste zu den Schulakten gehört. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "SN" => (
            "VwV Schuldatenschutz, Anlage 4 Nr. 2 b",
            "Mit der Erklärung nach Anlage 4 verpflichtest du dich, die Daten auf privaten Geräten „grundsätzlich spätestens am letzten Tag des jeweiligen Schuljahres“ zu löschen; länger nur, wenn zwingende Gründe es erfordern, etwa die Wiederholung einer Prüfung (VwV Schuldatenschutz, Anlage 4 Nr. 2 Buchst. b). Die zehn Jahre für Notenbücher (VwV AusSchul) gelten für die Akten der Schule. Die Frist gilt je Schuljahr: Am letzten Tag eines Schuljahres löscht NoKuS dessen Lerngruppen mit allen Einträgen, auch wenn du die Personen im nächsten Schuljahr weiter unterrichtest.",
        ),
        "SH" => (
            "§ 15 Abs. 1 und 2 SchulDSVO",
            "Deine Notizen zur Leistungsbewertung bewahrst du noch zwei Jahre nach dem Ende des Schuljahres auf, in dem die Leistung bewertet wurde (§ 15 Abs. 2 SchulDSVO); danach löschst du sie (§ 15 Abs. 1). Ans Löschen erinnert NoKuS zwei Jahre nach dem Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "TH" => (
            "§ 136 Abs. 10 Satz 4 ThürSchulO",
            "Gelöscht wird, sobald du die Daten für deine Aufgabe nicht mehr brauchst (§ 136 Abs. 10 Satz 4 ThürSchulO). Eine feste Frist für die Unterlagen der Lehrkraft gibt es in Thüringen nicht; die Aufbewahrungsfristen für Notenbücher (§ 136 Abs. 9) gelten für die Akten der Schule. Ans Löschen erinnert NoKuS ein Jahr nach dem Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast. Kläre mit deiner Schulleitung, ob deine Notenliste als Notenbuch der Schule gilt. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "BB" => (
            "§ 12 Abs. 1 DSV",
            "Sonstige personenbezogene Daten sind nach Abschluss des Zwecks zu löschen, spätestens wenn die Person die Schule verlässt (§ 12 Abs. 1 Satz 3 DSV). Die drei Jahre für Notenbücher (§ 12 Abs. 1 Nr. 3 DSV) gelten für das Notenbuch der Schule, in das alle Fachlehrkräfte eintragen (§ 9 Abs. 3 DSV); deine Liste ist eine Notiz, die zu vernichten ist, wenn sie nicht mehr erforderlich ist (§ 11 Abs. 3 DSV). Ans Löschen erinnert NoKuS ein Jahr nach dem Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "BE" => (
            "§ 16 Abs. 1 SchuldatenV",
            "Personenbezogene Daten sind zu löschen, „sobald und soweit ihre Speicherung zur Erfüllung der schulischen Aufgaben nicht mehr erforderlich ist“ (§ 16 Abs. 1 SchuldatenV). Die Fristen in § 16 Abs. 2 und 3 (zum Beispiel Kursbücher zwei Jahre) gelten für die Unterlagen der Schule; deine Liste ist eine persönliche Aufzeichnung (§ 64 Abs. 9 Satz 2 SchulG). Ans Löschen erinnert NoKuS ein Jahr nach dem Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "HH" => (
            "Nr. 2 Privatgeräte-Richtlinie, § 4 Abs. 1 Schul-Datenschutzverordnung",
            "Auf privaten Geräten sind die Daten zu löschen, sobald dir die Unterrichtung der Klasse oder des Kurses nicht mehr obliegt, „spätestens nach dem Ende des jeweils nächsten Schuljahres“ (Nr. 2 der Richtlinie zur Verwendung privater Datenverarbeitungsgeräte vom 1. Juli 1997; ebenso § 4 Abs. 1 Schul-Datenschutzverordnung: löschen, soweit nicht mehr erforderlich). Ans Löschen erinnert NoKuS deshalb am Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast; spätestens müssen die Daten nach dem Ende des nächsten Schuljahres gelöscht sein. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist. Gibst du eine Lerngruppe früher ab, lösche ihre Daten selbst.",
        ),
        "HB" => (
            "§ 4 Abs. 2 BremSchulDSG",
            "Auf privaten Geräten hast du sicherzustellen, dass die Daten „spätestens nach dem Ende des jeweils nächsten Schuljahres gelöscht werden“ (§ 4 Abs. 2 Satz 2 BremSchulDSG). Ans Löschen erinnert NoKuS ein Jahr nach dem Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "MV" => (
            "§ 6 Abs. 6 SchulDSVO M-V",
            "Personenbezogene Daten sind „unwiderruflich zu löschen, wenn ihre Kenntnis für die Aufgabenerfüllung nicht mehr erforderlich ist“ (§ 6 Abs. 6 SchulDSVO M-V). Die 15 Jahre für Notenbücher und Notenlisten (§ 5 Abs. 1 Nr. 2) gelten für die Akten der Schule. Ans Löschen erinnert NoKuS ein Jahr nach dem Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast. Kläre mit deiner Schulleitung, ob deine Liste zu den Notenlisten der Schule gehört. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "ST" => (
            "§ 84e Abs. 2 SchulG LSA",
            "Personenbezogene Daten sind „nach Abschluss der Aufgabe zu löschen, für die sie erhoben und gespeichert wurden“ (§ 84e Abs. 2 SchulG LSA). Die zwei Jahre nach Ende des Schuljahrganges für Notenbücher (RdErl. Schülerstammblatt Nr. 9.1.1 Buchst. g) gelten für den Datenbestand der Schule. Ans Löschen erinnert NoKuS ein Jahr nach dem Ende des Schuljahres, in dem du die Person zuletzt unterrichtet hast. Kläre mit deiner Schulleitung, ob deine Liste zum Notenbuch der Schule gehört. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        "NW" => (
            "§ 9 Abs. 2 VO-DV I",
            "Gelöscht wird ein Jahr nach Ablauf des Kalenderjahres, in dem du die Person zuletzt unterrichtet hast (§ 9 Abs. 2 VO-DV I). Als Zeitpunkt gilt das Ende des Schuljahres. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.",
        ),
        crate::laender::OHNE_LAND => (
            "Art. 5 Abs. 1 Buchst. e DSGVO",
            "Ohne gewähltes Bundesland kennt NoKuS keine Löschfrist des Landes. Gespeichert wird nur, solange die Daten nötig sind. NoKuS erinnert vorläufig ein Jahr nach Ablauf des Kalenderjahres, in dem du die Person zuletzt unterrichtet hast. Kläre die Frist mit deiner Schulleitung.",
        ),
        _ => (
            "§ 9 Abs. 2 VO-DV I (NRW)",
            "Die Löschfrist deines Landes ist in NoKuS noch nicht geprüft. NoKuS rechnet vorläufig nach der NRW-Regel: ein Jahr nach Ablauf des Kalenderjahres, in dem du die Person zuletzt unterrichtet hast (§ 9 Abs. 2 VO-DV I). Prüfe die Frist mit deiner Schulleitung.",
        ),
    }
}

/// Länder, in denen die Frist je Schuljahr der Daten läuft, nicht je Person: Hessen (§ 17 Abs. 3
/// Satz 2 SchDSV, „in dem sie angefallen sind“; Nutzerentscheidung 09.12.2026). Dort löscht
/// NoKuS die Lerngruppen eines fälligen Schuljahres samt Mitgliedschaften, auch wenn die Personen
/// in einem späteren Schuljahr weiter bei dir sind.
fn per_year(land: &str) -> bool {
    matches!(crate::laender::code(land).as_str(), "HE" | "SN")
}

/// Person und (Ende, Kennung) ihres letzten Schuljahres.
type PersonLastYear = (String, Option<(String, String)>);

fn pd(s: &str) -> Result<Date, CoreError> {
    Date::parse(s, time::macros::format_description!("[year]-[month]-[day]"))
        .map_err(|_| CoreError::Data(format!("Datum „{s}“ unlesbar")))
}

/// Liste mit ausgegrauten Zeilen: je Stelle `Some(i)` (i-te Person der Liste) oder `None`
/// (gelöschte Person). Stellen hinter dem Ende rücken ans Ende; so stimmt die Zahl immer.
pub fn merge_gaps(members: usize, gaps: &[u32]) -> Vec<Option<usize>> {
    let total = members + gaps.len();
    let mut next = 0;
    (0..total)
        .map(|pos| {
            if next >= members || gaps.contains(&(pos as u32)) {
                None
            } else {
                next += 1;
                Some(next - 1)
            }
        })
        .collect()
}

impl Store {
    /// (Person, Ende des letzten Schuljahres) – None bei Personen ohne Mitgliedschaft.
    fn last_years(&self) -> Result<Vec<PersonLastYear>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT p.id,
                    (SELECT sy.end FROM membership m JOIN course c ON c.id = m.course
                       JOIN school_year sy ON sy.id = c.school_year
                      WHERE m.person = p.id ORDER BY sy.end DESC LIMIT 1),
                    (SELECT sy.id FROM membership m JOIN course c ON c.id = m.course
                       JOIN school_year sy ON sy.id = c.school_year
                      WHERE m.person = p.id ORDER BY sy.end DESC LIMIT 1)
             FROM person p",
        )?;
        let rows = st
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let end: Option<String> = r.get(1)?;
                let year: Option<String> = r.get(2)?;
                Ok((id, end.zip(year)))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Eigene Löschfrist in Monaten ([`RETENTION_SETTING`]); `None` = gesetzliche Frist.
    pub fn retention_months(&self) -> Result<Option<u32>, CoreError> {
        Ok(self
            .setting(RETENTION_SETTING)?
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|m| *m <= RETENTION_MAX_MONTHS))
    }

    /// Eigene Löschfrist setzen (`None` = gesetzliche Frist des Landes).
    pub fn set_retention_months(&mut self, months: Option<u32>) -> Result<(), CoreError> {
        if months.is_some_and(|m| m > RETENTION_MAX_MONTHS) {
            return Err(CoreError::Data(format!(
                "Höchstens {RETENTION_MAX_MONTHS} Monate."
            )));
        }
        self.set_setting(RETENTION_SETTING, months.map(|m| m.to_string()).as_deref())
    }

    /// Überblick über die Löschfristen, früheste zuerst.
    pub fn retention_overview(&self, today: Date) -> Result<Vec<RetentionGroup>, CoreError> {
        let years = self.school_years()?;
        let own = self.retention_months()?;
        // Zurückgestellte Löschungen zählen nicht mit (stehen eigens in `retention_holds`)
        let held = self.held_persons(today)?;
        let mut groups: Vec<RetentionGroup> = Vec::new();
        for (person, last) in self.last_years()? {
            if held.contains(&person) {
                continue;
            }
            let (label, land, end, year_id) = match &last {
                Some((end, year)) => {
                    let e = pd(end)?;
                    let y = years.iter().find(|y| y.id.to_string() == *year);
                    let label = y.map(|y| y.label.clone()).unwrap_or_default();
                    let land = y.map(|y| y.land.clone()).unwrap_or_default();
                    (label, land, Some(e), Some(year.clone()))
                }
                None => (String::new(), String::new(), None, None),
            };
            // Hessen: Frist je Schuljahr der Daten, Gruppen unten
            if per_year(&land) {
                continue;
            }
            let deadline = end.map(|e| deadline_with(e, &land, own)).unwrap_or(today);
            if let Some(g) = groups.iter_mut().find(|g| g.school_year_end == end) {
                g.persons += 1;
                continue;
            }
            let courses = match &year_id {
                Some(y) => {
                    let mut st = self.conn().prepare(
                        "SELECT label FROM course WHERE school_year = ?1 ORDER BY label",
                    )?;
                    let v = st
                        .query_map([y], |r| r.get::<_, String>(0))?
                        .collect::<Result<Vec<_>, _>>()?;
                    v
                }
                None => vec![],
            };
            groups.push(RetentionGroup {
                school_year: label,
                school_year_end: end,
                deadline,
                persons: 1,
                courses,
                due: deadline <= today,
                soon: deadline > today && deadline - today <= Duration::days(SOON_DAYS),
            });
        }
        // Hessen: Daten sind „spätestens ein Jahr nach dem Ende des jeweiligen Schuljahres, in dem
        // sie angefallen sind“, zu löschen (§ 17 Abs. 3 Satz 2 SchDSV), auch wenn die Person im
        // nächsten Schuljahr wieder bei dir ist: eine Gruppe je Schuljahr mit allen Mitgliedern
        for y in years.iter().filter(|y| per_year(&y.land)) {
            let courses: Vec<String> = {
                let mut st = self
                    .conn()
                    .prepare("SELECT label FROM course WHERE school_year = ?1 ORDER BY label")?;
                let v = st
                    .query_map([y.id.to_string()], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                v
            };
            if courses.is_empty() {
                continue;
            }
            let persons: u32 = self.conn().query_row(
                "SELECT count(DISTINCT m.person) FROM membership m JOIN course c ON c.id = m.course
                  WHERE c.school_year = ?1",
                [y.id.to_string()],
                |r| r.get(0),
            )?;
            let deadline = deadline_with(y.end, &y.land, own);
            groups.push(RetentionGroup {
                school_year: y.label.clone(),
                school_year_end: Some(y.end),
                deadline,
                persons,
                courses,
                due: deadline <= today,
                soon: deadline > today && deadline - today <= Duration::days(SOON_DAYS),
            });
        }
        groups.sort_by_key(|g| g.deadline);
        Ok(groups)
    }

    /// Löscht alle Personen, deren Frist erreicht ist, samt allen Einträgen; danach Lerngruppen
    /// und Schuljahre, die dadurch leer sind und deren Frist ebenfalls erreicht ist.
    pub fn delete_due_data(&mut self, today: Date) -> Result<DeletionReport, CoreError> {
        let own = self.retention_months()?;
        let years: Vec<(String, String, String)> = {
            let mut st = self
                .conn()
                .prepare("SELECT id, end, land FROM school_year")?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        let land_of = |year: &str| {
            years
                .iter()
                .find(|(id, _, _)| id == year)
                .map(|(_, _, l)| l.as_str())
                .unwrap_or("")
        };
        let held = self.held_persons(today)?;
        let due: Vec<String> = self
            .last_years()?
            .into_iter()
            .filter(|(p, _)| !held.contains(p))
            .filter(|(_, last)| match last {
                Some((end, year)) => pd(end)
                    .map(|e| deadline_with(e, land_of(year), own) <= today)
                    .unwrap_or(false),
                None => true,
            })
            .map(|(id, _)| id)
            .collect();
        let due_years: Vec<String> = years
            .iter()
            .filter(|(_, end, land)| {
                pd(end)
                    .map(|e| deadline_with(e, land, own) <= today)
                    .unwrap_or(false)
            })
            .map(|(id, _, _)| id.clone())
            .collect();

        // Ausgegraute Zeilen: Stellen der gelöschten Personen in den Listen ihrer Lerngruppen
        // (Jahresliste: alle, die im Schuljahr Mitglied waren; siehe `year_members`)
        let mut new_gaps: Vec<(Uuid, Vec<u32>)> = Vec::new();
        if !due.is_empty() {
            let affected: Vec<String> = {
                let mut st = self
                    .conn()
                    .prepare("SELECT DISTINCT course FROM membership")?;
                let v = st
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                v
            };
            for course in affected {
                let course =
                    Uuid::parse_str(&course).map_err(|e| CoreError::Data(e.to_string()))?;
                let members = self.year_members(course)?;
                if !members
                    .iter()
                    .any(|m| due.contains(&m.person_id.to_string()))
                {
                    continue;
                }
                let gaps = self.member_gaps(course)?;
                let positions: Vec<u32> = merge_gaps(members.len(), &gaps)
                    .into_iter()
                    .enumerate()
                    .filter(|(_, slot)| match slot {
                        None => true,
                        Some(i) => due.contains(&members[*i].person_id.to_string()),
                    })
                    .map(|(pos, _)| pos as u32)
                    .collect();
                new_gaps.push((course, positions));
            }
        }

        let tx = self.conn_mut().transaction()?;
        for (course, positions) in &new_gaps {
            let keep: Vec<String> = positions.iter().map(|p| p.to_string()).collect();
            tx.execute(
                &format!(
                    "DELETE FROM member_gap WHERE course = ?1 AND position NOT IN ({})",
                    keep.join(",")
                ),
                [course.to_string()],
            )?;
            for p in positions {
                let id = crate::syncmeta::stable_id(&format!("member_gap|{course}|{p}"));
                tx.execute(
                    "INSERT OR IGNORE INTO member_gap(id, course, position) VALUES (?1, ?2, ?3)",
                    params![id.to_string(), course.to_string(), p],
                )?;
            }
        }
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS del_p (id TEXT PRIMARY KEY);
             CREATE TEMP TABLE IF NOT EXISTS del_c (id TEXT PRIMARY KEY);
             CREATE TEMP TABLE IF NOT EXISTS del_y (id TEXT PRIMARY KEY);
             DELETE FROM del_p; DELETE FROM del_c; DELETE FROM del_y;",
        )?;
        for p in &due {
            tx.execute("INSERT INTO del_p(id) VALUES (?1)", [p])?;
        }
        // Personen mit allen Einträgen
        tx.execute_batch(
            "DELETE FROM attendance WHERE person IN (SELECT id FROM del_p);
             DELETE FROM impression WHERE person IN (SELECT id FROM del_p);
             DELETE FROM quick_mark WHERE person IN (SELECT id FROM del_p);
             DELETE FROM seat WHERE person IN (SELECT id FROM del_p);
             DELETE FROM score WHERE person IN (SELECT id FROM del_p);
             DELETE FROM set_grade WHERE person IN (SELECT id FROM del_p);
             DELETE FROM set_part_grade WHERE person IN (SELECT id FROM del_p);
             DELETE FROM warning WHERE person IN (SELECT id FROM del_p);
             DELETE FROM year_grade WHERE person IN (SELECT id FROM del_p);
             DELETE FROM feedback_given WHERE person IN (SELECT id FROM del_p);
             DELETE FROM closing_mark WHERE person IN (SELECT id FROM del_p);
             DELETE FROM person_note WHERE person IN (SELECT id FROM del_p);
             DELETE FROM check_mark WHERE person IN (SELECT id FROM del_p);
             DELETE FROM grade_flag WHERE person IN (SELECT id FROM del_p);
             DELETE FROM retention_hold WHERE person IN (SELECT id FROM del_p);
             DELETE FROM membership_pause WHERE person IN (SELECT id FROM del_p);
             DELETE FROM membership WHERE person IN (SELECT id FROM del_p);
             DELETE FROM sync_conflict WHERE EXISTS (SELECT 1 FROM del_p WHERE instr(sync_conflict.pk || coalesce(sync_conflict.local, '') || coalesce(sync_conflict.remote, ''), del_p.id) > 0);
             DELETE FROM trash WHERE EXISTS (SELECT 1 FROM del_p WHERE instr(trash.payload, del_p.id) > 0);
             DELETE FROM ops WHERE entity_id IN (SELECT id FROM del_p);
             DELETE FROM person WHERE id IN (SELECT id FROM del_p);",
        )?;
        // Leere Lerngruppen, deren Schuljahr die Frist erreicht hat; in Hessen alle Lerngruppen
        // des fälligen Schuljahres, auch mit Mitgliedern, die später weiter bei dir sind
        for y in &due_years {
            if per_year(land_of(y)) {
                // Lerngruppen mit einer zurückgestellten Person bleiben bis zum Ende der Frist
                tx.execute(
                    "INSERT OR IGNORE INTO del_c(id) SELECT c.id FROM course c WHERE c.school_year = ?1
                       AND NOT EXISTS (SELECT 1 FROM membership m JOIN retention_hold h ON h.person = m.person
                                        WHERE m.course = c.id AND h.until > ?2)",
                    params![y, crate::setup::d(&today)],
                )?;
            } else {
                tx.execute(
                    "INSERT OR IGNORE INTO del_c(id) SELECT c.id FROM course c WHERE c.school_year = ?1
                       AND NOT EXISTS (SELECT 1 FROM membership m WHERE m.course = c.id)",
                    [y],
                )?;
            }
        }
        tx.execute_batch(
            "DELETE FROM membership_pause WHERE course IN (SELECT id FROM del_c);
             DELETE FROM membership WHERE course IN (SELECT id FROM del_c);
             DELETE FROM attendance WHERE lesson IN (SELECT id FROM lesson WHERE course IN (SELECT id FROM del_c));
             DELETE FROM impression WHERE lesson IN (SELECT id FROM lesson WHERE course IN (SELECT id FROM del_c));
             DELETE FROM quick_mark WHERE lesson IN (SELECT id FROM lesson WHERE course IN (SELECT id FROM del_c));
             DELETE FROM lesson_mark WHERE lesson IN (SELECT id FROM lesson WHERE course IN (SELECT id FROM del_c));
             DELETE FROM person_note WHERE course IN (SELECT id FROM del_c);
             DELETE FROM trash WHERE course IN (SELECT id FROM del_c);
             DELETE FROM check_mark WHERE checklist IN (SELECT id FROM checklist WHERE course IN (SELECT id FROM del_c));
             DELETE FROM checklist WHERE course IN (SELECT id FROM del_c);
             DELETE FROM lesson WHERE course IN (SELECT id FROM del_c);
             DELETE FROM timetable_slot WHERE course IN (SELECT id FROM del_c);
             DELETE FROM seat WHERE course IN (SELECT id FROM del_c);
             DELETE FROM seat_layout WHERE course IN (SELECT id FROM del_c);
             DELETE FROM score WHERE assessment IN (SELECT a.id FROM assessment a JOIN grade_node n ON n.id = a.node
                                                    WHERE n.course IN (SELECT id FROM del_c));
             DELETE FROM assessment WHERE node IN (SELECT id FROM grade_node WHERE course IN (SELECT id FROM del_c));
             DELETE FROM grade_node WHERE course IN (SELECT id FROM del_c);
             DELETE FROM grade_book WHERE course IN (SELECT id FROM del_c);
             DELETE FROM set_grade WHERE course IN (SELECT id FROM del_c);
             DELETE FROM set_part_grade WHERE course IN (SELECT id FROM del_c);
             DELETE FROM warning WHERE course IN (SELECT id FROM del_c);
             DELETE FROM year_share WHERE course IN (SELECT id FROM del_c);
             DELETE FROM year_grade WHERE course IN (SELECT id FROM del_c);
             DELETE FROM feedback_given WHERE course IN (SELECT id FROM del_c);
             DELETE FROM closing_mark WHERE course IN (SELECT id FROM del_c);
             DELETE FROM grade_flag WHERE course IN (SELECT id FROM del_c);
             DELETE FROM period WHERE course IN (SELECT id FROM del_c);
             DELETE FROM member_gap WHERE course IN (SELECT id FROM del_c);
             DELETE FROM ops WHERE entity_id IN (SELECT id FROM del_c);
             DELETE FROM course WHERE id IN (SELECT id FROM del_c);",
        )?;
        // Leere Schuljahre, deren Frist erreicht ist
        for y in &due_years {
            tx.execute(
                "INSERT OR IGNORE INTO del_y(id) SELECT ?1 WHERE NOT EXISTS
                   (SELECT 1 FROM course WHERE school_year = ?1)",
                [y],
            )?;
        }
        tx.execute_batch(
            "DELETE FROM timetable_slot WHERE version IN (SELECT id FROM timetable_version WHERE school_year IN (SELECT id FROM del_y));
             DELETE FROM timetable_version WHERE school_year IN (SELECT id FROM del_y);
             DELETE FROM calendar_exception WHERE school_year IN (SELECT id FROM del_y);
             DELETE FROM period WHERE school_year IN (SELECT id FROM del_y);
             DELETE FROM school_year WHERE id IN (SELECT id FROM del_y);",
        )?;
        let count = |t: &str| -> Result<u32, CoreError> {
            Ok(tx.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| {
                r.get::<_, u32>(0)
            })?)
        };
        let report = DeletionReport {
            persons: count("del_p")?,
            courses: count("del_c")?,
            school_years: count("del_y")?,
        };
        if report != DeletionReport::default() {
            tx.execute(
                "INSERT INTO deletion_log(done_on, persons, courses, school_years) VALUES (?1, ?2, ?3, ?4)",
                params![today.to_string(), report.persons, report.courses, report.school_years],
            )?;
        }
        tx.execute_batch("DELETE FROM del_p; DELETE FROM del_c; DELETE FROM del_y;")?;
        tx.commit()?;
        if report != DeletionReport::default() {
            // Gelöschtes auch aus dem Protokoll (WAL) holen: `secure_delete` (beim Öffnen gesetzt)
            // überschreibt die freien Seiten erst in der Hauptdatei (Datenbankprüfung 19.12.2026, M2)
            self.conn()
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        }
        Ok(report)
    }

    /// Jahresliste einer Lerngruppe: alle, die im Schuljahr irgendwann Mitglied waren.
    /// Auf sie beziehen sich die Stellen der ausgegrauten Zeilen.
    pub fn year_members(&self, course: Uuid) -> Result<Vec<crate::setup::Member>, CoreError> {
        let (start, end): (String, String) = self.conn().query_row(
            "SELECT sy.start, sy.end FROM course c JOIN school_year sy ON sy.id = c.school_year
              WHERE c.id = ?1",
            [course.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        self.members_between(course, pd(&start)?, pd(&end)?)
    }

    /// Ausgegraute Zeilen für eine Teilliste (z. B. die Mitglieder eines Halbjahres): Stellen
    /// relativ zu `shown`, so dass Personen und Lücken in der Reihenfolge der Jahresliste stehen.
    pub fn gaps_for(&self, course: Uuid, shown: &[Uuid]) -> Result<Vec<u32>, CoreError> {
        let gaps = self.member_gaps(course)?;
        if gaps.is_empty() {
            return Ok(gaps);
        }
        let full = self.year_members(course)?;
        let mut pos = 0u32;
        let mut out = Vec::new();
        for slot in merge_gaps(full.len(), &gaps) {
            match slot {
                None => {
                    out.push(pos);
                    pos += 1;
                }
                Some(i) if shown.contains(&full[i].person_id) => pos += 1,
                Some(_) => {}
            }
        }
        Ok(out)
    }

    /// Stellen gelöschter Personen in der Jahresliste einer Lerngruppe (aufsteigend, ab 0).
    pub fn member_gaps(&self, course: Uuid) -> Result<Vec<u32>, CoreError> {
        let mut st = self
            .conn()
            .prepare("SELECT position FROM member_gap WHERE course = ?1 ORDER BY position")?;
        let v = st
            .query_map([course.to_string()], |r| r.get::<_, u32>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    }

    /// Löschprotokoll (ohne Personendaten), neueste zuerst.
    pub fn deletion_log(&self) -> Result<Vec<DeletionLogEntry>, CoreError> {
        let mut st = self.conn().prepare(
            "SELECT done_on, persons, courses, school_years FROM deletion_log ORDER BY id DESC",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok(DeletionLogEntry {
                    done_on: r.get(0)?,
                    persons: r.get(1)?,
                    courses: r.get(2)?,
                    school_years: r.get(3)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn demo() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("d.db"), &[6; 32]).unwrap();
        crate::demo::build(&mut s, date!(2026 - 11 - 30)).unwrap();
        (dir, s)
    }

    fn n(s: &Store, t: &str) -> i64 {
        s.conn()
            .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn frist_ist_ende_des_folgejahres() {
        assert_eq!(deadline_for(date!(2027 - 07 - 31)), date!(2028 - 12 - 31));
        let (_d, s) = demo();
        let g = s.retention_overview(date!(2026 - 11 - 30)).unwrap();
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].deadline, date!(2028 - 12 - 31));
        assert_eq!(g[0].persons, 101);
        assert!(!g[0].due && !g[0].soon);
        assert_eq!(g[0].courses.len(), 5);
        let soon = s.retention_overview(date!(2028 - 11 - 01)).unwrap();
        assert!(soon[0].soon);
        // am Fristtag fällig und nicht mehr „bald“
        let am = s.retention_overview(date!(2028 - 12 - 31)).unwrap();
        assert!(am[0].due && !am[0].soon);
    }

    #[test]
    fn niedersachsen_loescht_mit_ende_des_unterrichts() {
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "NI"),
            date!(2027 - 07 - 31)
        );
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "NRW"),
            date!(2028 - 12 - 31)
        );
        // Bayern: 30.09. des folgenden Schuljahres
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "BY"),
            date!(2027 - 09 - 30)
        );
        // Ende im September: der 30.09. desselben Jahres, ab dem 30.09. das Folgejahr
        assert_eq!(
            deadline_for_land(date!(2027 - 09 - 10), "BY"),
            date!(2027 - 09 - 30)
        );
        assert_eq!(
            deadline_for_land(date!(2027 - 09 - 30), "BY"),
            date!(2028 - 09 - 30)
        );
        // Baden-Württemberg: Ende des nächsten Schuljahres
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "BW"),
            date!(2028 - 07 - 31)
        );
        assert!(rule_for_land("BW").1.contains("nächsten Schuljahr"));
        // Hessen: spätestens ein Jahr nach dem Ende des Schuljahres (§ 17 Abs. 3 SchDSV)
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "HE"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("HE").0, "§ 17 Abs. 3 SchDSV");
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "RP"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("RP").0, "§ 90 Abs. 2 ÜSchO");
        // Saarland: keine eigene Frist für die Lehrkraft, Auslegung wie RP
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "SL"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("SL").0, "§ 5 Abs. 1 SchulwDSG");
        // Sachsen: spätestens am letzten Tag des jeweiligen Schuljahres (Anlage 4 Nr. 2 b)
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "SN"),
            date!(2027 - 07 - 31)
        );
        assert_eq!(
            rule_for_land("SN").0,
            "VwV Schuldatenschutz, Anlage 4 Nr. 2 b"
        );
        // Schleswig-Holstein: zwei Jahre nach Ablauf des Schuljahres (§ 15 Abs. 2 SchulDSVO)
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "SH"),
            date!(2029 - 07 - 31)
        );
        assert_eq!(rule_for_land("SH").0, "§ 15 Abs. 1 und 2 SchulDSVO");
        // Thüringen: Erforderlichkeit (§ 136 Abs. 10 Satz 4 ThürSchulO), Auslegung wie SN
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "TH"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("TH").0, "§ 136 Abs. 10 Satz 4 ThürSchulO");
        // Brandenburg: Abschluss des Zwecks (§ 12 Abs. 1 Satz 3 DSV), Auslegung wie TH
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "BB"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("BB").0, "§ 12 Abs. 1 DSV");
        // Berlin: sobald nicht mehr erforderlich (§ 16 Abs. 1 SchuldatenV), Auslegung wie BB
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "BE"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("BE").0, "§ 16 Abs. 1 SchuldatenV");
        // Hamburg: löschen, sobald die Unterrichtung nicht mehr obliegt (Richtlinie Nr. 2)
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "HH"),
            date!(2027 - 07 - 31)
        );
        assert!(rule_for_land("HH")
            .0
            .starts_with("Nr. 2 Privatgeräte-Richtlinie"));
        // Bremen: spätestens nach dem Ende des jeweils nächsten Schuljahres (§ 4 Abs. 2
        // BremSchulDSG)
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "HB"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("HB").0, "§ 4 Abs. 2 BremSchulDSG");
        // Mecklenburg-Vorpommern: löschen, wenn nicht mehr erforderlich (§ 6 Abs. 6 SchulDSVO
        // M-V); Auslegung plus ein Jahr
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "MV"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("MV").0, "§ 6 Abs. 6 SchulDSVO M-V");
        // Sachsen-Anhalt: löschen nach Abschluss der Aufgabe (§ 84e Abs. 2 SchulG LSA);
        // Auslegung plus ein Jahr
        assert_eq!(
            deadline_for_land(date!(2027 - 07 - 31), "ST"),
            date!(2028 - 07 - 31)
        );
        assert_eq!(rule_for_land("ST").0, "§ 84e Abs. 2 SchulG LSA");
        let (_d, mut s) = demo();
        s.conn()
            .execute("UPDATE school_year SET land = 'NI'", [])
            .unwrap();
        let g = s.retention_overview(date!(2027 - 07 - 31)).unwrap();
        assert_eq!(g[0].deadline, g[0].school_year_end.unwrap());
        assert!(g[0].due);
        let r = s
            .delete_due_data(g[0].school_year_end.unwrap() - Duration::days(1))
            .unwrap();
        assert_eq!(r, DeletionReport::default());
        let r = s.delete_due_data(g[0].school_year_end.unwrap()).unwrap();
        assert_eq!((r.persons, r.school_years), (101, 1));
    }

    /// Jedes Land und „ohne Bundesland“ nennen ihre eigene Norm; nur ein unbekanntes Kürzel
    /// bekommt die vorläufige NRW-Regel mit Hinweis (Mutationstest 20.12.2026: die Zweige NI,
    /// BY, NW und ohne Land ließen sich streichen, ohne dass ein Test fehlschlug).
    #[test]
    fn regel_je_land_nennt_die_eigene_norm() {
        assert_eq!(rule_for_land("NI").0, "PDVLKRdErl Nr. 4.3");
        assert_eq!(rule_for_land("BY").0, "BaySchO Anlage 1 Abschnitt 2 Nr. 5");
        assert_eq!(rule_for_land("NW").0, "§ 9 Abs. 2 VO-DV I");
        assert_eq!(rule_for_land("NRW").0, "§ 9 Abs. 2 VO-DV I");
        assert_eq!(
            rule_for_land(crate::laender::OHNE_LAND).0,
            "Art. 5 Abs. 1 Buchst. e DSGVO"
        );
        let vorlaeufig = rule_for_land("ZZ");
        assert!(vorlaeufig.1.contains("noch nicht geprüft"));
        for (k, _) in crate::laender::LAENDER {
            assert_ne!(rule_for_land(k), vorlaeufig, "{k}");
            assert!(!rule_for_land(k).1.contains("noch nicht geprüft"), "{k}");
        }
    }

    /// Endet ein Schuljahr am 29.02., gibt es den Tag im Folgejahr nicht: dann ein bzw. zwei
    /// Jahre in Tagen.
    #[test]
    fn frist_ab_dem_29_februar() {
        let end = date!(2028 - 02 - 29);
        assert_eq!(deadline_for_land(end, "BW"), date!(2029 - 02 - 28));
        assert_eq!(deadline_for_land(end, "SH"), date!(2030 - 02 - 28));
    }

    #[test]
    fn eigene_frist() {
        let end = date!(2027 - 07 - 31);
        // im Land nur kürzer, nie länger als das Gesetz
        assert_eq!(deadline_with(end, "NRW", Some(6)), date!(2028 - 01 - 31));
        assert_eq!(deadline_with(end, "NRW", Some(60)), date!(2028 - 12 - 31));
        assert_eq!(deadline_with(end, "NRW", None), date!(2028 - 12 - 31));
        // ohne Bundesland gilt die eigene Frist allein
        assert_eq!(deadline_with(end, "XX", Some(36)), date!(2030 - 07 - 31));
        assert_eq!(deadline_with(end, "XX", Some(0)), end);
        assert_eq!(
            deadline_with(date!(2027 - 08 - 31), "XX", Some(6)),
            date!(2028 - 02 - 29)
        );

        let (_d, mut s) = demo();
        assert!(s.set_retention_months(Some(121)).is_err());
        // der Höchstwert selbst ist erlaubt
        s.set_retention_months(Some(RETENTION_MAX_MONTHS)).unwrap();
        assert_eq!(s.retention_months().unwrap(), Some(120));
        s.set_retention_months(Some(6)).unwrap();
        assert_eq!(s.retention_months().unwrap(), Some(6));
        let g = s.retention_overview(date!(2028 - 02 - 01)).unwrap();
        assert!(g.iter().all(|g| g.due));
        s.delete_due_data(date!(2028 - 02 - 01)).unwrap();
        assert_eq!(n(&s, "person"), 0);
        s.set_retention_months(None).unwrap();
        assert_eq!(s.retention_months().unwrap(), None);
    }

    #[test]
    fn vor_der_frist_wird_nichts_geloescht() {
        let (_d, mut s) = demo();
        let r = s.delete_due_data(date!(2028 - 12 - 30)).unwrap();
        assert_eq!(r, DeletionReport::default());
        assert_eq!(n(&s, "person"), 101);
        assert!(s.deletion_log().unwrap().is_empty());
    }

    #[test]
    fn loeschung_je_person_zurueckstellen() {
        let (_d, mut s) = demo();
        let today = date!(2028 - 12 - 31);
        let anna: String = s
            .conn()
            .query_row(
                "SELECT id FROM person ORDER BY last_name LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let anna = Uuid::parse_str(&anna).unwrap();
        // Grund ist Pflicht, Datum in der Zukunft
        assert!(s
            .set_retention_hold(anna, Some(date!(2029 - 06 - 30)), " ", today)
            .is_err());
        assert!(s
            .set_retention_hold(anna, Some(today), "Widerspruch", today)
            .is_err());
        s.set_retention_hold(
            anna,
            Some(date!(2029 - 06 - 30)),
            "Widerspruch gegen die Note",
            today,
        )
        .unwrap();
        let g = s.retention_overview(today).unwrap();
        assert_eq!(g.iter().map(|g| g.persons).sum::<u32>(), 100);
        let r = s.delete_due_data(today).unwrap();
        assert_eq!(r.persons, 100);
        assert_eq!(n(&s, "person"), 1);
        // Lerngruppen mit der Person bleiben, ihre Einträge auch
        assert!(n(&s, "membership") > 0);
        let h = s.retention_holds(today).unwrap();
        assert_eq!((h.len(), h[0].expired), (1, false));
        // Nach dem Datum gilt die Frist wieder
        let later = date!(2029 - 06 - 30);
        assert!(s.retention_holds(later).unwrap()[0].expired);
        s.delete_due_data(later).unwrap();
        assert_eq!(n(&s, "person"), 0);
        assert_eq!(n(&s, "retention_hold"), 0);
    }

    #[test]
    fn nach_der_frist_ist_alles_weg_und_protokolliert() {
        let (d, mut s) = demo();
        let r = s.delete_due_data(date!(2028 - 12 - 31)).unwrap();
        assert_eq!((r.persons, r.courses, r.school_years), (101, 5, 1));
        // M2 (Datenbankprüfung 19.12.2026): freie Seiten werden überschrieben, das Protokoll
        // (WAL) ist nach dem Löschen geleert
        let secure: i64 = s
            .conn()
            .query_row("PRAGMA secure_delete", [], |r| r.get(0))
            .unwrap();
        assert_eq!(secure, 1);
        let wal = d.path().join("d.db-wal");
        assert_eq!(std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0), 0);
        for t in [
            "person",
            "membership",
            "score",
            "impression",
            "attendance",
            "lesson",
            "course",
            "school_year",
            "grade_node",
            "assessment",
            "set_grade",
            "calendar_exception",
            "timetable_version",
        ] {
            assert_eq!(n(&s, t), 0, "{t} nicht leer");
        }
        // Änderungsprotokoll ohne Inhalte, Löschprotokoll ohne Namen
        let with_values: i64 = s
            .conn()
            .query_row(
                "SELECT count(*) FROM ops WHERE value IS NOT NULL AND value <> '1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(with_values, 0);
        let log = s.deletion_log().unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].persons, 101);
    }

    #[test]
    fn wer_im_neuen_schuljahr_bleibt_wird_nicht_geloescht() {
        let (_d, mut s) = demo();
        // neues Schuljahr, eine Person weiter unterrichtet
        let y = s
            .create_school_year(
                "2027/28",
                date!(2027 - 08 - 01),
                date!(2028 - 07 - 31),
                "NW",
            )
            .unwrap();
        let c = s.create_course(y.id, "11a Deutsch", "", "", "").unwrap();
        let old_year = s.school_years().unwrap()[0].id;
        let old_course = s.courses(old_year).unwrap()[0].id;
        let keep = s.members(old_course, date!(2026 - 11 - 30)).unwrap()[0].person_id;
        s.conn()
            .execute(
                "INSERT INTO membership(id, person, course, valid_from, reason) VALUES (?1, ?2, ?3, '2027-08-15', 'test')",
                params![uuid::Uuid::now_v7().to_string(), keep.to_string(), c.id.to_string()],
            )
            .unwrap();
        let g = s.retention_overview(date!(2028 - 12 - 31)).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].persons, g[0].due), (100, true));
        assert_eq!((g[1].deadline, g[1].persons), (date!(2029 - 12 - 31), 1));
        let r = s.delete_due_data(date!(2028 - 12 - 31)).unwrap();
        assert_eq!(r.persons, 100);
        // Die bleibende Person behält ihre alte Mitgliedschaft; Lerngruppe und Schuljahr bleiben
        assert_eq!(n(&s, "person"), 1);
        assert!(r.courses < 5);
        assert_eq!(r.school_years, 0);
    }

    #[test]
    fn hessen_loescht_je_schuljahr_der_daten() {
        let (_d, mut s) = demo();
        s.conn()
            .execute("UPDATE school_year SET land = 'HE'", [])
            .unwrap();
        let old_year = s.school_years().unwrap()[0].clone();
        let old_course = s.courses(old_year.id).unwrap()[0].id;
        let keep = s.members(old_course, date!(2026 - 11 - 30)).unwrap()[0].person_id;
        let y = s
            .create_school_year(
                "2027/28",
                date!(2027 - 08 - 01),
                date!(2028 - 07 - 31),
                "HE",
            )
            .unwrap();
        let c = s.create_course(y.id, "11a Deutsch", "", "", "").unwrap();
        s.conn()
            .execute(
                "INSERT INTO membership(id, person, course, valid_from, reason) VALUES (?1, ?2, ?3, '2027-08-15', 'test')",
                params![uuid::Uuid::now_v7().to_string(), keep.to_string(), c.id.to_string()],
            )
            .unwrap();
        // Gruppe je Schuljahr; das alte Schuljahr zählt alle 101 Personen, auch die bleibende
        let today = old_year.end + Duration::days(366);
        let g = s.retention_overview(today).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].persons, g[0].due), (101, true));
        assert_eq!((g[1].persons, g[1].due), (1, false));
        // „bald fällig“ auch für die Gruppe je Schuljahr: in den 90 Tagen vor der Frist,
        // am Fristtag selbst fällig und nicht mehr „bald“
        {
            let frist = g[0].deadline;
            let am = |d: Date| {
                s.retention_overview(d)
                    .unwrap()
                    .into_iter()
                    .find(|x| x.school_year == old_year.label)
                    .unwrap()
            };
            let g = am(frist - Duration::days(10));
            assert!(g.soon && !g.due);
            let g = am(frist - Duration::days(SOON_DAYS));
            assert!(g.soon && !g.due);
            let g = am(frist - Duration::days(SOON_DAYS + 1));
            assert!(!g.soon && !g.due);
            let g = am(frist);
            assert!(g.due && !g.soon);
        }
        let r = s.delete_due_data(today).unwrap();
        // alle Lerngruppen des alten Schuljahres weg, auch mit der bleibenden Person
        assert_eq!((r.persons, r.courses, r.school_years), (100, 5, 1));
        assert_eq!(n(&s, "person"), 1);
        assert_eq!(s.courses(y.id).unwrap().len(), 1);
        assert_eq!(n(&s, "membership"), 1);
    }

    #[test]
    fn sachsen_loescht_am_letzten_tag_je_schuljahr() {
        let (_d, mut s) = demo();
        s.conn()
            .execute("UPDATE school_year SET land = 'SN'", [])
            .unwrap();
        let old_year = s.school_years().unwrap()[0].clone();
        let old_course = s.courses(old_year.id).unwrap()[0].id;
        let keep = s.members(old_course, date!(2026 - 11 - 30)).unwrap()[0].person_id;
        let y = s
            .create_school_year(
                "2027/28",
                date!(2027 - 08 - 01),
                date!(2028 - 07 - 31),
                "SN",
            )
            .unwrap();
        let c = s.create_course(y.id, "11a Deutsch", "", "", "").unwrap();
        s.conn()
            .execute(
                "INSERT INTO membership(id, person, course, valid_from, reason) VALUES (?1, ?2, ?3, '2027-08-15', 'test')",
                params![uuid::Uuid::now_v7().to_string(), keep.to_string(), c.id.to_string()],
            )
            .unwrap();
        // am Tag vor dem Ende noch nicht fällig, am letzten Tag des Schuljahres schon
        let before = s
            .retention_overview(old_year.end - Duration::days(1))
            .unwrap();
        assert!(!before[0].due);
        let g = s.retention_overview(old_year.end).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].persons, g[0].due), (101, true));
        assert_eq!((g[1].persons, g[1].due), (1, false));
        let r = s.delete_due_data(old_year.end).unwrap();
        // alle Lerngruppen des alten Schuljahres weg, auch mit der bleibenden Person
        assert_eq!((r.persons, r.courses, r.school_years), (100, 5, 1));
        assert_eq!(n(&s, "person"), 1);
        assert_eq!(s.courses(y.id).unwrap().len(), 1);
    }

    #[test]
    fn liste_behaelt_ausgegraute_zeilen() {
        assert_eq!(merge_gaps(2, &[1]), vec![Some(0), None, Some(1)]);
        assert_eq!(merge_gaps(1, &[0, 7]), vec![None, Some(0), None]);
        assert_eq!(merge_gaps(0, &[]), Vec::<Option<usize>>::new());

        let (dir, mut a) = demo();
        let mut b = Store::open(&dir.path().join("b.db"), &[7; 32]).unwrap();
        let (ida, idb) = (a.device_id().unwrap(), b.device_id().unwrap());
        b.apply_changes(&a.export_changes(&idb).unwrap()).unwrap();
        a.apply_changes(&b.export_changes(&ida).unwrap()).unwrap();
        let y = a
            .create_school_year(
                "2027/28",
                date!(2027 - 08 - 01),
                date!(2028 - 07 - 31),
                "NW",
            )
            .unwrap();
        let c = a.create_course(y.id, "11a Deutsch", "", "", "").unwrap();
        let old_year = a.school_years().unwrap()[0].clone();
        let old_course = a.courses(old_year.id).unwrap()[0].id;
        let before = a.members(old_course, old_year.end).unwrap();
        let keep = before[3].person_id;
        a.conn()
            .execute(
                "INSERT INTO membership(id, person, course, valid_from, reason) VALUES (?1, ?2, ?3, '2027-08-15', 'test')",
                params![uuid::Uuid::now_v7().to_string(), keep.to_string(), c.id.to_string()],
            )
            .unwrap();
        a.delete_due_data(date!(2028 - 12 - 31)).unwrap();
        // Die alte Liste bleibt gleich lang, die bleibende Person an ihrer Stelle
        let after = a.members(old_course, old_year.end).unwrap();
        let gaps = a.member_gaps(old_course).unwrap();
        assert_eq!(after.len(), 1);
        assert_eq!(gaps.len(), before.len() - 1);
        let slots = merge_gaps(after.len(), &gaps);
        assert_eq!(slots[3], Some(0));
        assert_eq!(
            slots.iter().filter(|s| s.is_none()).count(),
            before.len() - 1
        );
        // Gelöschte Lerngruppen hinterlassen keine Zeilen
        let left: i64 = a
            .conn()
            .query_row("SELECT count(DISTINCT course) FROM member_gap", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(left, 1);
        // Das andere Gerät sieht dieselben Zeilen
        b.apply_changes(&a.export_changes(&idb).unwrap()).unwrap();
        assert_eq!(b.member_gaps(old_course).unwrap(), gaps);
        // Zweites Löschen (später, auch die letzte Person) ändert die Stellen nicht doppelt
        a.delete_due_data(date!(2028 - 12 - 31)).unwrap();
        assert_eq!(a.member_gaps(old_course).unwrap(), gaps);
    }

    #[test]
    fn loeschung_wandert_zum_anderen_geraet() {
        let (dir, mut a) = demo();
        let mut b = Store::open(&dir.path().join("b.db"), &[7; 32]).unwrap();
        let (ida, idb) = (a.device_id().unwrap(), b.device_id().unwrap());
        b.apply_changes(&a.export_changes(&idb).unwrap()).unwrap();
        a.apply_changes(&b.export_changes(&ida).unwrap()).unwrap();
        a.delete_due_data(date!(2028 - 12 - 31)).unwrap();
        b.apply_changes(&a.export_changes(&idb).unwrap()).unwrap();
        assert_eq!(n(&b, "person"), 0);
        assert_eq!(n(&b, "score"), 0);
        assert_eq!(n(&b, "course"), 0);
    }

    /// M3 (Datenbankprüfung 19.12.2026): Jede Tabelle mit Bezug zu einer Person, Lerngruppe,
    /// einem Schuljahr oder einem ihrer Einträge kommt in `delete_due_data` vor. Eine neue
    /// Tabelle, die hier fehlt, behielte Personenbezug über die Löschfrist hinaus (oder ließe
    /// die Löschung an einem Fremdschlüssel scheitern).
    #[test]
    fn jede_tabelle_mit_personenbezug_wird_geloescht() {
        // Bezugsspalte → woran die Löschung hängt
        const REFS: &[(&str, &str)] = &[
            ("person", "person IN (SELECT id FROM del_p)"),
            ("course", "course IN (SELECT id FROM del_c)"),
            ("school_year", "school_year IN (SELECT id FROM del_y)"),
            ("lesson", "lesson IN (SELECT id FROM lesson WHERE course IN (SELECT id FROM del_c))"),
            ("checklist", "checklist IN (SELECT id FROM checklist WHERE course IN (SELECT id FROM del_c))"),
            ("node", "node IN (SELECT id FROM grade_node WHERE course IN (SELECT id FROM del_c))"),
            ("assessment", "assessment IN (SELECT a.id FROM assessment a"),
            ("version", "version IN (SELECT id FROM timetable_version WHERE school_year IN (SELECT id FROM del_y))"),
        ];
        // Bewusst anders gelöscht, mit Grund
        const AUSNAHMEN: &[(&str, &str)] = &[
            // Lerngruppen werden über del_c gelöscht, das aus dem Schuljahr gebildet wird
            ("course", "school_year"),
        ];
        let source = include_str!("retention.rs");
        let body = &source[..source.find("#[cfg(test)]").unwrap()];
        let body = body.split_whitespace().collect::<Vec<_>>().join(" ");

        let (_d, s) = demo();
        let tables: Vec<String> = s
            .conn()
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let mut missing = Vec::new();
        for t in &tables {
            let cols: Vec<String> = s
                .conn()
                .prepare(&format!("SELECT name FROM pragma_table_info('{t}')"))
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            for (col, cond) in REFS {
                if !cols.iter().any(|c| c == col) || AUSNAHMEN.contains(&(t.as_str(), *col)) {
                    continue;
                }
                let needle = format!("DELETE FROM {t} WHERE {cond}");
                if !body.contains(&needle) {
                    missing.push(format!("{t}.{col}"));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "In delete_due_data fehlen Löschanweisungen für: {missing:?}"
        );
    }
}
