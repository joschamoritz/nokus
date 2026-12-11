//! Fristen-Radar für Sek I und EF (Rechtsquellen in der App.md, „Mahnung und Zeugnisvermerk“):
//!
//! - **Mahnung** (2. Halbjahr): Reichen die Leistungen abweichend von der Note im letzten Zeugnis
//!   nicht mehr aus, sind die Eltern schriftlich zu benachrichtigen (§ 50 Abs. 4 SchulG),
//!   spätestens zehn Wochen vor dem Versetzungstermin (§ 7 Abs. 4 APO-S I; EF: § 9 Abs. 7
//!   APO-GOSt, „in der Regel“).
//! - **Zeugnisvermerk** (1. Halbjahr): Ist die Versetzung auf Grund der Leistungen im ersten
//!   Halbjahr gefährdet, steht ein Vermerk im Halbjahreszeugnis (§ 7 Abs. 3 APO-S I).
//!
//! NoKuS erinnert nur und vermerkt, dass die Lehrkraft gehandelt hat. Ob eine Benachrichtigung
//! nötig ist, entscheidet die Lehrkraft. In der Qualifikationsphase gelten andere Regeln; dort
//! erscheint nichts.

use rusqlite::params;
use serde::Serialize;
use time::{Date, Duration};
use uuid::Uuid;

use crate::grades::{self, Template};
use crate::setup::{d, pd, record};
use crate::store::Store;
use crate::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DeadlineKind {
    /// Benachrichtigung der Eltern im 2. Halbjahr
    Mahnung,
    /// Vermerk im Halbjahreszeugnis
    Vermerk,
    /// Quartalsrückmeldung in der Oberstufe (§ 13 Abs. 3 APO-GOSt)
    Rueckmeldung,
}

impl DeadlineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DeadlineKind::Mahnung => "mahnung",
            DeadlineKind::Vermerk => "vermerk",
            DeadlineKind::Rueckmeldung => "rueckmeldung",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeadlineItem {
    pub course: Uuid,
    pub course_label: String,
    pub person: Uuid,
    pub last_name: String,
    pub first_name: String,
    pub kind: DeadlineKind,
    pub half: u8,
    /// Aktueller Stand (gesetzte Note oder Vorschlag), z. B. „5+“
    pub current: String,
    /// Zeugnisnote des 1. Halbjahres (nur bei Mahnung), falls gesetzt
    pub first_half: Option<String>,
    pub deadline: Date,
    /// Vermerkt erledigt am …
    pub done_on: Option<Date>,
    /// Kurzangabe der Norm, z. B. „§ 50 Abs. 4 SchulG, § 7 Abs. 4 APO-S I“
    pub norm: String,
}

/// Beschriftung eines Vermerks: Rheinland-Pfalz Kl. 9/10 schickt eine gesonderte Mitteilung
/// statt eines Zeugnisvermerks (§ 77 Abs. 1 Satz 2 ÜSchO), Baden-Württemberg setzt einen Hinweis
/// in die Halbjahresinformation (§ 4 Abs. 2 NVO), Hessen Kl. 10 erteilt den Vermerk auf einem
/// besonderen Blatt zum Halbjahreszeugnis (§ 23 Abs. 4 VOGSV).
pub fn vermerk_label(norm: &str) -> &'static str {
    if norm.contains("gesonderte Mitteilung") {
        "Gesonderte Mitteilung prüfen"
    } else if norm.contains("besonderes Blatt") {
        "Vermerk auf besonderem Blatt prüfen"
    } else if norm.contains("NVO") {
        "Hinweis in der Halbjahresinformation prüfen"
    } else {
        "Zeugnisvermerk prüfen"
    }
}

/// Betrifft eine Frist diese Person? Nicht bei „nicht benotet“ (Gast, Austausch) und nicht nach
/// dem Austritt bzw. Wechsel in eine andere Lerngruppe: Mahnung, Vermerk und Rückmeldung kämen
/// sonst für Personen, die hier keine Note bekommen.
fn concerned(r: &crate::gradebook::GradeRow, today: Date) -> bool {
    r.graded() && r.left.is_none_or(|l| l >= today)
}

fn is_deficient(v: f64) -> bool {
    grades::whole_grade(v) >= 5
}

/// Berlin: Norm der „rechtzeitigen Information“ (Sek I bzw. Einführungsphase am Gymnasium).
fn be_norm(ef: bool) -> &'static str {
    if ef {
        "§ 3 Nr. 8 Sek I-VO, § 18 Abs. 1 VO-GO (rechtzeitig)"
    } else {
        "§ 3 Nr. 8 Sek I-VO (rechtzeitig)"
    }
}

/// Erster Tag der Sommerferien nach dem 2. Halbjahr: die längsten hinterlegten Ferien, die
/// zwischen Halbjahresbeginn und zwei Monaten nach Halbjahresende anfangen. Ohne hinterlegte
/// Ferien der Tag nach dem Halbjahresende.
fn summer_start(land: &str, s2: Date, e2: Date) -> Date {
    crate::laender::holidays(land, s2, e2 + Duration::days(60))
        .unwrap_or_default()
        .into_iter()
        .filter(|h| h.start > s2 && h.start <= e2 + Duration::days(60))
        .max_by_key(|h| (h.end - h.start, std::cmp::Reverse(h.start)))
        .map(|h| h.start)
        .unwrap_or(e2 + Duration::days(1))
}

/// Erster Schultag (Mo–Fr) nach den Sommerferien, die auf das 2. Halbjahr folgen. Ohne
/// hinterlegte Ferien der erste Werktag nach dem Halbjahresende.
fn next_year_start(land: &str, s2: Date, e2: Date) -> Date {
    let mut d = crate::laender::holidays(land, s2, e2 + Duration::days(60))
        .unwrap_or_default()
        .into_iter()
        .filter(|h| h.start > s2 && h.start <= e2 + Duration::days(60))
        .max_by_key(|h| (h.end - h.start, std::cmp::Reverse(h.start)))
        .map(|h| h.end + Duration::days(1))
        .unwrap_or(e2 + Duration::days(1));
    while matches!(d.weekday(), time::Weekday::Saturday | time::Weekday::Sunday) {
        d += Duration::days(1);
    }
    d
}

/// Erster Tag der Osterferien im 2. Halbjahr. Ohne hinterlegte Osterferien zwölf Wochen vor
/// der Zeugnisausgabe.
fn easter_start(land: &str, s2: Date, e2: Date) -> Date {
    crate::laender::holidays(land, s2, e2)
        .unwrap_or_default()
        .into_iter()
        .filter(|h| h.label.contains("Oster") && h.start > s2 && h.start <= e2)
        .map(|h| h.start)
        .min()
        .unwrap_or_else(|| report_day(land, s2, e2) - Duration::weeks(12))
}

/// Datum `n` Kalendermonate früher; gibt es den Tag im Zielmonat nicht, der letzte Tag des
/// Zielmonats.
fn minus_months(d: Date, n: u8) -> Date {
    let mut month = d.month();
    let mut year = d.year();
    for _ in 0..n {
        month = month.previous();
        if month == time::Month::December {
            year -= 1;
        }
    }
    let last = month.length(year);
    Date::from_calendar_date(year, month, d.day().min(last)).expect("gültiges Datum")
}

/// Tag der Zeugnisausgabe am Ende des Schuljahres: der letzte Werktag (Mo–Fr) vor den
/// Sommerferien.
fn report_day(land: &str, s2: Date, e2: Date) -> Date {
    let mut d = summer_start(land, s2, e2) - Duration::days(1);
    while matches!(d.weekday(), time::Weekday::Saturday | time::Weekday::Sunday) {
        d -= Duration::days(1);
    }
    d
}

impl Store {
    /// Vermerkt, dass die Benachrichtigung bzw. der Vermerk erledigt ist.
    pub fn record_warning(
        &mut self,
        course: Uuid,
        person: Uuid,
        half: u8,
        kind: DeadlineKind,
        done_on: Date,
        note: &str,
    ) -> Result<(), CoreError> {
        if kind == DeadlineKind::Rueckmeldung {
            return self.set_feedback_given(course, half, person, Some(done_on));
        }
        let id = Uuid::now_v7();
        let device = self.device_id()?;
        let tx = self.conn_mut().transaction()?;
        tx.execute(
            "DELETE FROM warning WHERE course = ?1 AND person = ?2 AND half = ?3 AND kind = ?4",
            params![course.to_string(), person.to_string(), half, kind.as_str()],
        )?;
        tx.execute(
            "INSERT INTO warning(id, course, person, half, kind, done_on, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id.to_string(), course.to_string(), person.to_string(), half, kind.as_str(), d(&done_on), note],
        )?;
        record(
            &tx,
            &device,
            "warning",
            &id,
            Some(&(course, person, half, kind.as_str(), d(&done_on))),
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_warning(
        &mut self,
        course: Uuid,
        person: Uuid,
        half: u8,
        kind: DeadlineKind,
    ) -> Result<(), CoreError> {
        if kind == DeadlineKind::Rueckmeldung {
            return self.set_feedback_given(course, half, person, None);
        }
        self.conn().execute(
            "DELETE FROM warning WHERE course = ?1 AND person = ?2 AND half = ?3 AND kind = ?4",
            params![course.to_string(), person.to_string(), half, kind.as_str()],
        )?;
        Ok(())
    }

    fn warning_done(
        &self,
        course: Uuid,
        person: Uuid,
        half: u8,
        kind: DeadlineKind,
    ) -> Result<Option<Date>, CoreError> {
        // Auch in der Lerngruppe, aus der die Person gewechselt ist: Die Eltern sind dann schon
        // benachrichtigt (Entscheidung 11.12.2026). Eigene Erledigung zuerst.
        let v: Option<String> = self
            .conn()
            .query_row(
                &format!(
                    "SELECT done_on FROM warning
                     WHERE person = ?2 AND half = ?3 AND kind = ?4
                       AND (course = ?1 OR course IN ({}))
                     ORDER BY course = ?1 DESC, done_on LIMIT 1",
                    crate::profile::SOURCE_COURSES
                ),
                params![course.to_string(), person.to_string(), half, kind.as_str()],
                |r| r.get(0),
            )
            .ok();
        v.map(|s| pd(&s)).transpose()
    }

    /// Alle Fristen des aktuellen Halbjahres (Sek I und EF).
    pub fn deadlines(
        &mut self,
        school_year: Uuid,
        today: Date,
    ) -> Result<Vec<DeadlineItem>, CoreError> {
        // Fristen beruhen auf Landesrecht: nur für geprüfte Länder (`laender::LEGAL_CHECKED`)
        let land = crate::laender::code(&self.school_year_land(school_year)?);
        if !crate::laender::legal_checked(&land) {
            return Ok(Vec::new());
        }
        // Sachsen: weder SchulG noch SOGYA noch die VwV Schuljahresablauf 2026/2027 kennen einen
        // Vermerk oder eine Mitteilung bei gefährdeter Versetzung; die Lehrkraft gibt den
        // Leistungsstand „auf Befragen“ an (§ 25 Abs. 3 SOGYA). Keine Quartalsrückmeldung.
        if land == "SN" {
            return Ok(Vec::new());
        }
        let ni = land == "NI";
        let by = land == "BY";
        let bw = land == "BW";
        let he = land == "HE";
        let rp = land == "RP";
        let sl = land == "SL";
        let sh = land == "SH";
        let th = land == "TH";
        let bb = land == "BB";
        // Berlin: kein Zeugnisvermerk und keine feste Frist; „rechtzeitige Information über …
        // eine Versetzungsgefährdung“ (§ 3 Nr. 8 Sek I-VO), in der Einführungsphase über eine
        // drohende Nichtversetzung (§ 18 Abs. 1 Satz 3 VO-GO); dazu schriftliche
        // Fördermaßnahmen (§ 31 Abs. 8 Sek I-VO). Also in beiden Halbjahren sofort fällig.
        let be = land == "BE";
        // Hamburg: in Jg. 1–10 keine Versetzung, sondern Aufrücken (§ 45 Abs. 1 HmbSG); bei
        // „mangelhaft“ oder schlechter besondere Förderung (§ 4 VO-BF) mit Lern- und
        // Fördervereinbarung, „in der Regel“ zu Beginn eines Schulhalbjahres (§ 6 Abs. 4 VO-BF).
        let hh = land == "HH";
        // Bremen (Gymnasium): Versetzung nur am Ende der Jahrgangsstufe 9 in die Einführungsphase
        // und am Ende der Einführungsphase in die Qualifikationsphase (§ 42 Abs. 1 BremSchulG).
        // Vor den Osterferien berät die Klassenkonferenz; ist die Versetzung „wegen mangelhafter
        // oder ungenügender Leistungen gefährdet“, begründet die Fachlehrkraft schriftlich, und
        // Schülerin oder Schüler und Erziehungsberechtigte „sind schriftlich zu informieren“
        // (§ 11 GymVO, § 17 GyO-VO). Kein Vermerk im Halbjahreszeugnis.
        let hb = land == "HB";
        // Mecklenburg-Vorpommern (Gymnasium Jg. 7–12): Versetzung in die Jahrgangsstufen 8 bis 11
        // (§ 9, § 10 Abs. 1 VersVO), Jg. 10 ist die Einführungsphase (§ 21 Abs. 1 SchulG M-V).
        // Erscheint die Versetzung gefährdet (Notendurchschnitt 4,5 oder schlechter), sind die
        // Erziehungsberechtigten schriftlich zu unterrichten, „ansonsten bis zum Ablauf des
        // 30. April“ (§ 3 Abs. 1, 2 VersVO). Kein Vermerk im Halbjahreszeugnis.
        let mv = land == "MV";
        // Sachsen-Anhalt (Gymnasium Jg. 5–12): Versetzung in den Schuljahrgängen 5 bis 9; die
        // VersetzVO gilt nicht für die gymnasiale Oberstufe (§ 1 Abs. 2), zu der die
        // Einführungsphase (Jg. 10) gehört (§ 2 Abs. 2 OberStV). Sek I: Hinweis im
        // Halbjahreszeugnis (§ 13 Abs. 1 VersetzVO), bei später auftretender Gefährdung
        // schriftliche Benachrichtigung „bis spätestens zehn Wochen vor Ausgabe der
        // Jahreszeugnisse“ (§ 13 Abs. 2). Einführungsphase: Hinweis im Halbjahreszeugnis
        // (RdErl. Zeugnisse Nr. 4.1.2), danach Information bei einer zu erwartenden nicht
        // ausreichenden Zeugnisnote ohne Frist (RdErl. Leistungsbewertung Nr. 2.3).
        let st = land == "ST";
        let courses = self.courses(school_year)?;
        let mut out = Vec::new();
        for c in courses {
            let periods = self.periods_for(c.id)?;
            let [(s1, e1), (s2, e2)] = periods.halves;
            let half = if today >= s2 && today <= e2 {
                2
            } else if today >= s1 && today <= e1 {
                1
            } else {
                continue;
            };
            let book = self.gradebook(c.id, half, 0, today)?;
            let key = self.grading_key(c.id)?;
            let stage = crate::laender::stage(&self.land_and_label(c.id)?.0, &c.label);
            // Mecklenburg-Vorpommern, Gymnasium bis Jahrgangsstufe 9 (§ 1 Abs. 1 Satz 2
            // LeistBewVO): „Zum 30. November sowie zum 30. April eines jeden Schuljahres werden
            // die Erziehungsberechtigten über die Leistungen der Schülerin oder des Schülers in
            // geeigneter Weise informiert“ (§ 2 Abs. 2 Satz 2 LeistBewVO). Erinnerung je Person,
            // drei Wochen vorher; erledigt wie die Quartalsrückmeldung.
            if mv {
                let grade: u8 = c
                    .label
                    .trim()
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit())
                    .collect::<String>()
                    .parse()
                    .unwrap_or(0);
                if (5..=9).contains(&grade) {
                    let (due, end) = if half == 1 {
                        (
                            Date::from_calendar_date(s1.year(), time::Month::November, 30),
                            e1,
                        )
                    } else {
                        (
                            Date::from_calendar_date(e2.year(), time::Month::April, 30),
                            e2,
                        )
                    };
                    if let Ok(due) = due {
                        if today + Duration::weeks(3) >= due && today <= end {
                            let given = self.feedback_given(c.id, half)?;
                            for r in &book.rows {
                                if !concerned(r, today) {
                                    continue;
                                }
                                out.push(DeadlineItem {
                                    course: c.id,
                                    course_label: c.label.clone(),
                                    person: r.person_id,
                                    last_name: r.last_name.clone(),
                                    first_name: r.first_name.clone(),
                                    kind: DeadlineKind::Rueckmeldung,
                                    half,
                                    current: r
                                        .proposal
                                        .as_ref()
                                        .map(|p| p.label.clone())
                                        .unwrap_or_default(),
                                    first_half: None,
                                    deadline: due,
                                    done_on: given.get(&r.person_id).copied(),
                                    norm: "§ 2 Abs. 2 LeistBewVO M-V".into(),
                                });
                            }
                        }
                    }
                }
            }
            // Rheinland-Pfalz: in der Einführungsphase (Halbjahr 11/1, Punkte) Vermerk, wenn die
            // Zulassung zur Jahrgangsstufe 12 gefährdet ist (§ 80 Abs. 5 ÜSchO)
            let rp_entry = rp && stage == crate::laender::Stage::Einfuehrung && half == 1;
            // Bremen: Einführungsphase mit Punkten (§ 21 Zeugnisverordnung), Versetzung in die
            // Qualifikationsphase (§ 17 GyO-VO)
            let hb_entry = hb && stage == crate::laender::Stage::Einfuehrung;
            if !rp_entry
                && !hb_entry
                && !matches!(
                    book.template,
                    Template::DeutschSek1 | Template::GeschichteSek1
                )
            {
                // Niedersachsen: keine Quartalsrückmeldung (VO-GO, EB-VO-GO), und in der
                // Einführungsphase gilt die EB-WeSchVO nicht (EB-VO-GO Nr. 9.1).
                // Bayern: Zwischenzeugnis und Information über das Notenbild nur in Jg. 5–11
                // (§ 40 GSO), keine Quartalsrückmeldung in der Qualifikationsphase.
                // Baden-Württemberg: Halbjahreszeugnisse in der Kursstufe (§ 8 Abs. 1 AGVO),
                // keine Rückmeldung zur Quartalsmitte, keine Benachrichtigungspflicht.
                // Hessen: § 23 VOGSV gilt in der gymnasialen Oberstufe nicht (§ 12 Abs. 6 OAVO
                // nennt ihn nicht), keine Quartalsrückmeldung in der OAVO.
                // Rheinland-Pfalz: in der Qualifikationsphase nur die Benachrichtigung über die
                // Gefahr für die Abiturzulassung (§ 80 Abs. 9 ÜSchO), ohne Frist und je Person.
                // Saarland: in der Hauptphase nur der Hinweis im Halbjahreszeugnis, wenn die
                // Zulassung zur Abiturprüfung gefährdet erscheint (§ 26 Abs. 4 GOS-VO).
                // Schleswig-Holstein: in der Oberstufe nur die regelmäßige Prüfung der
                // Abiturzulassung mit Beratung (§ 3 Abs. 3 OAPVO), ohne Frist.
                // Thüringen: in der Qualifikationsphase keine Versetzung (§ 81 Abs. 2 ThürSchulO).
                // Brandenburg: Vermerk und Benachrichtigung nur in den Jahrgangsstufen 3 bis 10
                // (VV-Leistungsbewertung Nr. 4 Abs. 3), keine Quartalsrückmeldung in der GOSTV.
                // Berlin: Versetzung nur bis zur Einführungsphase (§ 59 Abs. 1 SchulG), keine
                // Quartalsrückmeldung in der VO-GO.
                // Hamburg: besondere Förderung in der Studienstufe bei weniger als 5 Punkten
                // (§ 5 Abs. 2 VO-BF); daran erinnert NoKuS nicht, keine Quartalsrückmeldung.
                // Bremen: in der Qualifikationsphase keine Versetzung (§ 42 Abs. 1 BremSchulG).
                // Mecklenburg-Vorpommern: Versetzung nur bis in die Jahrgangsstufe 11 (§ 10 Abs. 1
                // VersVO), keine Quartalsrückmeldung in der APVO M-V.
                // Sachsen-Anhalt: in der Qualifikationsphase keine Versetzung (§ 12 ff. OberStV),
                // keine Quartalsrückmeldung.
                if ni || by || bw || he || rp || sl || sh || th || bb || be || hh || hb || mv || st
                {
                    continue;
                }
                // Qualifikationsphase: keine Mahnung, aber Quartalsrückmeldung (§ 13 Abs. 3 APO-GOSt)
                if let Some(split) = periods.quarter_split {
                    let mid = split[half as usize - 1];
                    let end = if half == 1 { e1 } else { e2 };
                    if today + Duration::weeks(1) >= mid && today <= end {
                        let given = self.feedback_given(c.id, half)?;
                        for r in &book.rows {
                            if !concerned(r, today) {
                                continue;
                            }
                            out.push(DeadlineItem {
                                course: c.id,
                                course_label: c.label.clone(),
                                person: r.person_id,
                                last_name: r.last_name.clone(),
                                first_name: r.first_name.clone(),
                                kind: DeadlineKind::Rueckmeldung,
                                half,
                                current: r
                                    .proposal
                                    .as_ref()
                                    .map(|p| p.label.clone())
                                    .unwrap_or_default(),
                                first_half: None,
                                deadline: mid + Duration::weeks(2),
                                done_on: given.get(&r.person_id).copied(),
                                norm: "§ 13 Abs. 3 APO-GOSt".into(),
                            });
                        }
                    }
                }
                continue;
            }
            if ((ni || he) && stage != crate::laender::Stage::SekI)
                || ((by || bw || rp || sl || th || bb || be || hh || hb || mv || st)
                    && stage == crate::laender::Stage::Qualifikation)
                || (rp && stage == crate::laender::Stage::Einfuehrung && half == 2)
            {
                continue;
            }
            let ef = stage == crate::laender::Stage::Einfuehrung;
            // Baden-Württemberg: keine Benachrichtigungspflicht bei Gefährdung der Versetzung
            // (SchG, NVO, GymVersV); nur der Hinweis in der Halbjahresinformation (§ 4 Abs. 2 NVO)
            if bw && half == 2 {
                continue;
            }
            // Schleswig-Holstein: nur der Hinweis im Halbjahreszeugnis (§ 7 Abs. 1 Nr. 3 ZVO),
            // keine Mitteilungsfrist im 2. Halbjahr; nur in Jahrgangsstufen mit Versetzung:
            // 6, 9, 10 (5 → 6 und 7 → 8 → 9 ohne Versetzung, § 8 Abs. 3, § 9 Abs. 1 GymVO) und
            // die Einführungsphase (Versetzung in die Qualifikationsphase, § 3 Abs. 2 OAPVO; die
            // ZVO gilt auch dort, Nr. 3 ist anders als Nr. 1 nicht auf die Sek I beschränkt).
            if sh && stage == crate::laender::Stage::Einfuehrung {
                if half == 2 {
                    continue;
                }
            } else if sh {
                let grade: String = c
                    .label
                    .trim()
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit())
                    .collect();
                if half == 2
                    || stage != crate::laender::Stage::SekI
                    || !matches!(grade.as_str(), "6" | "9" | "10")
                {
                    continue;
                }
            }
            // Rheinland-Pfalz: Klassenstufen 5 und 6 bilden die Orientierungsstufe; „Zwischen den
            // Klassenstufen findet keine Versetzung statt“ (§ 18 Satz 6 ÜSchO). In Klasse 5 gibt
            // es also keine Gefährdung der Versetzung (§ 77 ÜSchO).
            if rp {
                let grade: String = c
                    .label
                    .trim()
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit())
                    .collect();
                if grade == "5" {
                    continue;
                }
            }
            // Thüringen: Versetzung aus den Klassenstufen 6 bis 10 (§ 51 Abs. 1 ThürSchulO; aus 5
            // rückt man auf), Klasse 10 ist die Einführungsphase (§ 81 Abs. 1). Vermerk der
            // Gefährdung im Halbjahreszeugnis (§ 60 Abs. 5 Satz 3), danach nur die schriftliche
            // Unterrichtung „möglichst frühzeitig“ über ein auffallendes Absinken (§ 18 Abs. 1).
            if th {
                let grade: String = c
                    .label
                    .trim()
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit())
                    .collect();
                if !matches!(grade.as_str(), "6" | "7" | "8" | "9" | "10") {
                    continue;
                }
            }
            // Bremen: nur im 2. Halbjahr (vor den Osterferien) und nur in Jahrgangsstufe 9 und in
            // der Einführungsphase; aus 5 bis 8 rückt man ohne Versetzung auf
            if hb {
                let grade: String = c
                    .label
                    .trim()
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit())
                    .collect();
                if half == 1 || (!ef && grade != "9") {
                    continue;
                }
            }
            // Mecklenburg-Vorpommern: nur im 2. Halbjahr (bis 30. April; die Frist 30. November gilt
            // nur für epochalen Unterricht im 1. Halbjahr, den NoKuS nicht kennt) und nur in den
            // Jahrgangsstufen 7 bis 10 des Gymnasiums
            if mv {
                let grade: String = c
                    .label
                    .trim()
                    .chars()
                    .take_while(|ch| ch.is_ascii_digit())
                    .collect();
                if half == 1 || !matches!(grade.as_str(), "7" | "8" | "9" | "10") {
                    continue;
                }
            }
            let first = if half == 2 {
                Some(self.gradebook(c.id, 1, 0, today)?)
            } else {
                None
            };
            for r in &book.rows {
                if !concerned(r, today) {
                    continue;
                }
                let set_value = r
                    .set_grade
                    .as_deref()
                    .and_then(|g| grades::score_value(g, book.scale, &key));
                // Mecklenburg-Vorpommern: gefährdet, „wenn zu einem Stichtag der
                // Notendurchschnitt in einem oder mehreren Fächern 4,5 oder schlechter ist“
                // (§ 3 Abs. 1 Satz 2 VersVO); maßgeblich ist der Durchschnitt, nicht die
                // ganze Note (4,5 bis 4,66 wäre sonst noch eine 4)
                let v = if mv {
                    match r.evaluation.value.or(set_value) {
                        Some(avg) if avg >= 4.5 - 1e-9 => avg,
                        _ => continue,
                    }
                } else {
                    // Ohne gesetzte Note zählt der Vorschlag, wie er angezeigt wird: Ein
                    // Durchschnitt von 4,55 ergibt „5+“ und ist damit mangelhaft
                    let proposed = r
                        .proposal
                        .as_ref()
                        .and_then(|p| grades::score_value(&p.label, book.scale, &key));
                    let Some(v) = set_value.or(proposed).or(r.evaluation.value) else {
                        continue;
                    };
                    if !is_deficient(v) {
                        continue;
                    }
                    v
                };
                let current = r
                    .set_grade
                    .clone()
                    .unwrap_or_else(|| grades::tendency_label(v));
                let item =
                    |kind, first_half: Option<String>, deadline: Date, norm: &str| DeadlineItem {
                        course: c.id,
                        course_label: c.label.clone(),
                        person: r.person_id,
                        last_name: r.last_name.clone(),
                        first_name: r.first_name.clone(),
                        kind,
                        half,
                        current: current.clone(),
                        first_half,
                        deadline,
                        done_on: None,
                        norm: norm.to_string(),
                    };
                let mut it = if half == 2 {
                    // Mahnung nur, wenn die Note im letzten Zeugnis noch ausreichend war (oder fehlt)
                    let here1 = first
                        .as_ref()
                        .and_then(|b| b.rows.iter().find(|x| x.person_id == r.person_id));
                    // Wechsel zum Halbjahr: Halbjahreszeugnis aus der alten Lerngruppe
                    let elsewhere = match (&first, here1) {
                        (Some(_), None) => self.half1_elsewhere(c.id, r.person_id, today)?,
                        _ => None,
                    };
                    let fh = here1
                        .and_then(|x| x.set_grade.clone())
                        .or_else(|| elsewhere.as_ref().map(|(_, g, _)| g.clone()));
                    // Skala des 1. Halbjahres: in Punkte-Kursen ist „2“ mangelhaft, nicht „gut“
                    let first_scale = match &elsewhere {
                        Some((_, _, sc)) => *sc,
                        None => first.as_ref().map_or(book.scale, |b| b.scale),
                    };
                    let was_deficient = fh
                        .as_deref()
                        .and_then(|g| grades::score_value(g, first_scale, &key))
                        .is_some_and(is_deficient);
                    // Hessen: Benachrichtigung „in allen Fällen einer Versetzungsgefährdung“,
                    // unabhängig vom Vermerk im Halbjahreszeugnis (§ 23 Abs. 2 Satz 3 VOGSV)
                    // Bremen: Information vor den Osterferien ohne Rücksicht auf das
                    // Halbjahreszeugnis (§ 11 Abs. 2 GymVO, § 17 Abs. 2 GyO-VO)
                    // Mecklenburg-Vorpommern: maßgeblich ist der Notendurchschnitt zum Stichtag
                    // (§ 3 Abs. 1 Satz 2 VersVO), nicht das Halbjahreszeugnis
                    // Berlin: „rechtzeitige Information“ über die Gefährdung, ohne Bezug auf das
                    // Halbjahreszeugnis (§ 3 Nr. 8 Sek I-VO, § 18 Abs. 1 Satz 3 VO-GO)
                    // Sachsen-Anhalt, Einführungsphase: Information „im Falle einer zu
                    // erwartenden nicht ausreichenden Zeugnisnote“ (RdErl. Leistungsbewertung
                    // Nr. 2.3), unabhängig vom Halbjahreszeugnis (Nutzerentscheidung 09.12.2026)
                    if was_deficient && !he && !hb && !mv && !be && !(st && ef) {
                        continue;
                    }
                    if sl {
                        // Gefährdung „erst während des zweiten Schulhalbjahres festgestellt“:
                        // schriftliche Mitteilung spätestens zwei Monate vor dem letzten
                        // Unterrichtstag (§ 16 Abs. 2 GymZeugnO); Jahreszeugnis am letzten
                        // Unterrichtstag (§ 4 Abs. 1 GymZeugnO)
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            minus_months(report_day(&land, s2, e2), 2),
                            "§ 16 Abs. 2 GymZeugnO",
                        )
                    } else if rp {
                        // Gefährdung „erst während des zweiten Schulhalbjahres festgestellt“:
                        // Mitteilung bis spätestens zwei Monate vor dem letzten Unterrichtstag
                        // (§ 77 Abs. 3 ÜSchO); Jahreszeugnis am letzten Unterrichtstag (§ 58 Abs. 5)
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            minus_months(report_day(&land, s2, e2), 2),
                            "§ 77 Abs. 3 ÜSchO",
                        )
                    } else if he {
                        // spätestens acht Wochen vor dem Termin der Zeugnisausgabe, schriftlich,
                        // mit Beratungsangebot (§ 23 Abs. 2 Satz 3, 4 VOGSV)
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            report_day(&land, s2, e2) - Duration::weeks(8),
                            "§ 23 Abs. 2 VOGSV",
                        )
                    } else if bb {
                        // zeichnet sich die Gefährdung „erst im zweiten Schulhalbjahr“ ab:
                        // schriftliche Benachrichtigung mit Einladung zum Beratungsgespräch, „in
                        // der Regel zehn Wochen vor der Zeugnisausgabe“ (VV-Leistungsbewertung
                        // Nr. 4 Abs. 3 Satz 2, 3)
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            report_day(&land, s2, e2) - Duration::weeks(10),
                            "VV-Leistungsbewertung Nr. 4 Abs. 3",
                        )
                    } else if be {
                        item(DeadlineKind::Mahnung, fh, today, be_norm(ef))
                    } else if hb {
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            easter_start(&land, s2, e2),
                            if ef {
                                "§ 17 Abs. 2 GyO-VO"
                            } else {
                                "§ 11 Abs. 2 GymVO"
                            },
                        )
                    } else if st && ef {
                        // keine Frist: Information „im Falle einer zu erwartenden nicht
                        // ausreichenden Zeugnisnote“ (RdErl. Leistungsbewertung Nr. 2.3)
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            today,
                            "Nr. 2.3 RdErl. Leistungsbewertung",
                        )
                    } else if st {
                        // schriftlich, spätestens zehn Wochen vor Ausgabe der Jahreszeugnisse,
                        // mit Beratungsgespräch (§ 13 Abs. 2, 3 VersetzVO)
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            report_day(&land, s2, e2) - Duration::weeks(10),
                            "§ 13 Abs. 2 VersetzVO",
                        )
                    } else if mv {
                        // schriftlich auf der Grundlage der Notenübersicht, mit Beratung zur
                        // Förderung (§ 3 Abs. 1, 2 VersVO)
                        let april = Date::from_calendar_date(e2.year(), time::Month::April, 30)
                            .expect("festes Datum");
                        item(DeadlineKind::Mahnung, fh, april, "§ 3 Abs. 2 VersVO")
                    } else if hh {
                        // Lern- und Fördervereinbarung zu Beginn des nächsten Schulhalbjahres,
                        // also am ersten Schultag nach den Sommerferien; bei erheblicher
                        // Verschlechterung kann die Förderung auch im laufenden Halbjahr
                        // einsetzen (§ 6 Abs. 4 Satz 2 VO-BF)
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            next_year_start(&land, s2, e2),
                            "§ 4, § 6 Abs. 4 VO-BF",
                        )
                    } else if th {
                        // § 18 Abs. 1 ThürSchulO: „möglichst frühzeitig“ schriftlich, keine feste
                        // Frist; ein Versäumnis begründet kein Recht auf Versetzung (Satz 2)
                        // in der Einführungsphase gilt die Versetzungsregel über § 81 Abs. 1
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            today,
                            if ef {
                                "§ 18 Abs. 1, § 81 Abs. 1 ThürSchulO (möglichst frühzeitig)"
                            } else {
                                "§ 18 Abs. 1 ThürSchulO (möglichst frühzeitig)"
                            },
                        )
                    } else if by {
                        // Art. 75 Abs. 1 BayEUG: „möglichst frühzeitig“ in Textform – keine feste
                        // Frist, also sofort fällig, sobald das Absinken auffällt
                        item(
                            DeadlineKind::Mahnung,
                            fh,
                            today,
                            "Art. 75 Abs. 1 BayEUG (möglichst frühzeitig)",
                        )
                    } else if ni {
                        // EB-WeSchVO Nr. 2.7: Mitteilung bis zum 30. April; Nr. 2.8: tritt die
                        // Gefährdung erst danach ein, spätestens vier Wochen vor den Sommerferien
                        let april = Date::from_calendar_date(e2.year(), time::Month::April, 30)
                            .expect("festes Datum");
                        if today <= april {
                            item(DeadlineKind::Mahnung, fh, april, "EB-WeSchVO Nr. 2.7")
                        } else {
                            let summer = summer_start(&land, s2, e2);
                            item(
                                DeadlineKind::Mahnung,
                                fh,
                                summer - Duration::weeks(4),
                                "EB-WeSchVO Nr. 2.8",
                            )
                        }
                    } else {
                        let norm = if ef {
                            "§ 50 Abs. 4 SchulG, § 9 Abs. 7 APO-GOSt"
                        } else {
                            "§ 50 Abs. 4 SchulG, § 7 Abs. 4 APO-S I"
                        };
                        item(DeadlineKind::Mahnung, fh, e2 - Duration::weeks(10), norm)
                    }
                } else if be {
                    // kein Vermerk im Halbjahreszeugnis vorgeschrieben: Information schon im
                    // 1. Halbjahr, sobald die Gefährdung erkennbar ist
                    item(DeadlineKind::Mahnung, None, today, be_norm(ef))
                } else if hh {
                    // Lern- und Fördervereinbarung „in der Regel … zu Beginn eines
                    // Schulhalbjahres auf Anregung der Zeugniskonferenz“ (§ 6 Abs. 4 VO-BF)
                    item(DeadlineKind::Mahnung, None, s2, "§ 4, § 6 Abs. 4 VO-BF")
                } else if by {
                    item(DeadlineKind::Vermerk, None, e1, "§ 40 Abs. 3 GSO")
                } else if bw {
                    item(DeadlineKind::Vermerk, None, e1, "§ 4 Abs. 2 NVO")
                } else if sh && ef {
                    item(
                        DeadlineKind::Vermerk,
                        None,
                        e1,
                        "§ 7 Abs. 1 Nr. 3 ZVO, § 3 Abs. 2 OAPVO",
                    )
                } else if sh {
                    item(DeadlineKind::Vermerk, None, e1, "§ 7 Abs. 1 Nr. 3 ZVO")
                } else if bb {
                    // Vermerk im Zeugnis zum Schulhalbjahr in den Jahrgangsstufen 3 bis 10
                    // (VV-Leistungsbewertung Nr. 4 Abs. 3 Satz 1); Jg. 10 ist am Gymnasium
                    // Sek I und Einführungsphase zugleich (§ 44 Abs. 1 Sek I-V)
                    item(
                        DeadlineKind::Vermerk,
                        None,
                        e1,
                        "VV-Leistungsbewertung Nr. 4 Abs. 3",
                    )
                } else if th && ef {
                    item(
                        DeadlineKind::Vermerk,
                        None,
                        e1,
                        "§ 60 Abs. 5 Satz 3, § 81 Abs. 1 ThürSchulO",
                    )
                } else if th {
                    item(
                        DeadlineKind::Vermerk,
                        None,
                        e1,
                        "§ 60 Abs. 5 Satz 3 ThürSchulO",
                    )
                } else if st && ef {
                    item(
                        DeadlineKind::Vermerk,
                        None,
                        e1,
                        "Nr. 4.1.2 RdErl. Zeugnisse",
                    )
                } else if st {
                    item(DeadlineKind::Vermerk, None, e1, "§ 13 Abs. 1 VersetzVO")
                } else if he {
                    // abschließende Klasse der Mittelstufe (G9: Klasse 10): Vermerk nicht im
                    // Halbjahreszeugnis, sondern „auf einem besonderen Blatt“ (§ 23 Abs. 4 VOGSV)
                    let grade: String = c
                        .label
                        .trim()
                        .chars()
                        .take_while(|ch| ch.is_ascii_digit())
                        .collect();
                    if grade == "10" {
                        item(
                            DeadlineKind::Vermerk,
                            None,
                            e1,
                            "§ 23 Abs. 2, 4 VOGSV (besonderes Blatt)",
                        )
                    } else {
                        item(DeadlineKind::Vermerk, None, e1, "§ 23 Abs. 2 VOGSV")
                    }
                } else if sl {
                    // Vermerk „Versetzung gefährdet“ im Halbjahreszeugnis (§ 16 Abs. 1 GymZeugnO);
                    // die Einführungsphase richtet sich nach der Zeugnisordnung 5–10
                    // (§ 26 Abs. 1 GOS-VO)
                    item(DeadlineKind::Vermerk, None, e1, "§ 16 Abs. 1 GymZeugnO")
                } else if rp && ef {
                    item(DeadlineKind::Vermerk, None, e1, "§ 80 Abs. 5 ÜSchO")
                } else if rp {
                    // Gymnasium Klassenstufen 9 und 10: gesonderte schriftliche Mitteilung statt
                    // Vermerk im Halbjahreszeugnis (§ 77 Abs. 1 Satz 2 ÜSchO); die Norm sagt
                    // der App, dass es keine Zeile im Zeugnis ist
                    let grade: String = c
                        .label
                        .trim()
                        .chars()
                        .take_while(|ch| ch.is_ascii_digit())
                        .collect();
                    if matches!(grade.as_str(), "9" | "10") {
                        item(
                            DeadlineKind::Vermerk,
                            None,
                            e1,
                            "§ 77 Abs. 1 Satz 2 ÜSchO (gesonderte Mitteilung)",
                        )
                    } else {
                        item(DeadlineKind::Vermerk, None, e1, "§ 77 Abs. 1 ÜSchO")
                    }
                } else if ni {
                    item(DeadlineKind::Vermerk, None, e1, "EB-WeSchVO Nr. 2.7")
                } else {
                    item(DeadlineKind::Vermerk, None, e1, "§ 7 Abs. 3 APO-S I")
                };
                it.done_on = self.warning_done(c.id, r.person_id, half, it.kind)?;
                out.push(it);
            }
        }
        out.sort_by_key(|i| (i.done_on.is_some(), i.deadline, i.course_label.clone()));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grades::{NodeKind, Scale, ScoreStatus};
    use crate::setup::ImportPerson;
    use time::macros::date;

    #[test]
    fn mahnung_und_vermerk() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[1; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "9b Deutsch", "", "", "").unwrap();
        let q = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(
            c.id,
            &[p("Anna"), p("Ben"), p("Cem")],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        s.add_people(q.id, &[p("Dora")], date!(2026 - 09 - 01))
            .unwrap();
        let m = s.members(c.id, date!(2026 - 12 - 01)).unwrap();
        let id = |l: &str| m.iter().find(|x| x.last_name == l).unwrap().person_id;
        let (anna, ben, cem) = (id("Anna"), id("Ben"), id("Cem"));

        // 1. Halbjahr: Anna steht auf 5 → Vermerk prüfen
        let b1 = s.gradebook(c.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        let node = b1
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(node, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        s.set_score(ka, ben, "2", ScoreStatus::Value).unwrap();
        s.set_score(ka, cem, "5-", ScoreStatus::Value).unwrap();
        let d1 = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d1.len(), 2);
        assert!(d1
            .iter()
            .all(|i| i.kind == DeadlineKind::Vermerk && i.deadline == date!(2027 - 01 - 31)));

        // Halbjahresnoten: Anna 4 (also ausreichend), Ben 2, Cem 5
        s.set_grade(c.id, 1, anna, Some("4")).unwrap();
        s.set_grade(c.id, 1, ben, Some("2")).unwrap();
        s.set_grade(c.id, 1, cem, Some("5")).unwrap();

        // 2. Halbjahr: Anna und Cem stehen auf 5, Ben auf 3
        let b2 = s.gradebook(c.id, 2, 0, date!(2027 - 03 - 01)).unwrap();
        let node2 = b2
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let ka2 = s
            .add_assessment(node2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5+", ScoreStatus::Value).unwrap();
        s.set_score(ka2, ben, "3", ScoreStatus::Value).unwrap();
        s.set_score(ka2, cem, "5", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        // Nur Anna: Cem stand schon im Halbjahreszeugnis auf 5, Ben reicht aus, Q1 zählt nicht
        assert_eq!(d2.len(), 1);
        let it = &d2[0];
        assert_eq!((it.person, it.kind), (anna, DeadlineKind::Mahnung));
        assert_eq!(it.first_half.as_deref(), Some("4"));
        assert_eq!(it.deadline, date!(2027 - 07 - 31) - Duration::weeks(10));
        assert!(it.norm.contains("§ 7 Abs. 4 APO-S I"));

        // Mahnung vermerken
        s.record_warning(
            c.id,
            anna,
            2,
            DeadlineKind::Mahnung,
            date!(2027 - 03 - 10),
            "",
        )
        .unwrap();
        let d3 = s.deadlines(y.id, date!(2027 - 03 - 11)).unwrap();
        assert_eq!(d3[0].done_on, Some(date!(2027 - 03 - 10)));
        s.remove_warning(c.id, anna, 2, DeadlineKind::Mahnung)
            .unwrap();
        assert_eq!(
            s.deadlines(y.id, date!(2027 - 03 - 11)).unwrap()[0].done_on,
            None
        );

        // Ben: 3 und 6 → Durchschnitt 4,5, Vorschlag „5+“ → Mahnung wie beim Vorschlag
        let ka4 = s
            .add_assessment(node2, "KA 4", date!(2027 - 03 - 05), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka4, ben, "6", ScoreStatus::Value).unwrap();
        let d4 = s.deadlines(y.id, date!(2027 - 03 - 11)).unwrap();
        let b = d4
            .iter()
            .find(|i| i.person == ben)
            .expect("Mahnung für Ben");
        assert_eq!(b.kind, DeadlineKind::Mahnung);
        assert_eq!(b.current, "5+");

        // „nicht benotet“: keine Mahnung mehr für Ben
        s.set_grade_flag(c.id, 2, ben, crate::flags::GradeFlag::Ungraded, true)
            .unwrap();
        let d5 = s.deadlines(y.id, date!(2027 - 03 - 11)).unwrap();
        assert!(!d5.iter().any(|i| i.person == ben));
        // Ausgetreten: keine Mahnung mehr für Anna
        s.end_membership(c.id, anna, Some(date!(2027 - 03 - 05)))
            .unwrap();
        let d6 = s.deadlines(y.id, date!(2027 - 03 - 11)).unwrap();
        assert!(!d6.iter().any(|i| i.person == anna));
    }

    #[test]
    fn niedersachsen_mitteilung_bis_30_april() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[2; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NI",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "8a Deutsch", "", "", "").unwrap();
        let e = s.create_course(y.id, "11b Deutsch", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(c.id, &[p("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        s.add_people(e.id, &[p("Eva")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let eva = s.members(e.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;

        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        // 1. Halbjahr: Vermerk im Halbjahreszeugnis (EB-WeSchVO Nr. 2.7)
        let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
        let ka = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        // Einführungsphase (Jg. 11): EB-WeSchVO gilt nicht, auch mit schwacher Leistung nichts
        let ne = node(&mut s, e.id, 1, date!(2026 - 12 - 01));
        let ke = s
            .add_assessment(ne, "Klausur 1", date!(2026 - 11 - 20), Scale::Points)
            .unwrap();
        s.set_score(ke, eva, "2", ScoreStatus::Value).unwrap();
        let d1 = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d1.len(), 1);
        assert_eq!(
            (d1[0].person, d1[0].kind, d1[0].norm.as_str()),
            (anna, DeadlineKind::Vermerk, "EB-WeSchVO Nr. 2.7")
        );

        // 2. Halbjahr: Halbjahresnote 4, jetzt 5 → Mitteilung bis 30. April
        s.set_grade(c.id, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c.id, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(
            (d2[0].kind, d2[0].deadline, d2[0].norm.as_str()),
            (
                DeadlineKind::Mahnung,
                date!(2027 - 04 - 30),
                "EB-WeSchVO Nr. 2.7"
            )
        );
        // Nach dem 1. Mai: vier Wochen vor den Sommerferien (08.07.2027)
        let d3 = s.deadlines(y.id, date!(2027 - 05 - 10)).unwrap();
        assert_eq!(
            (d3[0].deadline, d3[0].norm.as_str()),
            (date!(2027 - 06 - 10), "EB-WeSchVO Nr. 2.8")
        );
    }

    #[test]
    fn bayern_zwischenzeugnis_und_fruehzeitig() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[8; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BY",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 15)).unwrap();
        let c = s.create_course(y.id, "11a Deutsch", "", "", "").unwrap();
        let q = s.create_course(y.id, "Q12 Deutsch", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(c.id, &[p("Anna")], date!(2026 - 09 - 15))
            .unwrap();
        s.add_people(q.id, &[p("Ben")], date!(2026 - 09 - 15))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        // Jg. 11 mit Noten: Hinweis im Zwischenzeugnis (§ 40 Abs. 3 GSO); Q12 ohne Frist
        let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
        let ka = s
            .add_assessment(n1, "SA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        // Ben in Q12 mit 2 Punkten: trotzdem keine Frist
        let ben = s.members(q.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let nq = node(&mut s, q.id, 1, date!(2026 - 12 - 01));
        let kq = s
            .add_assessment(nq, "Klausur 1", date!(2026 - 11 - 20), Scale::Points)
            .unwrap();
        s.set_score(kq, ben, "2", ScoreStatus::Value).unwrap();
        let d1 = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d1.len(), 1);
        assert_eq!(
            (
                d1[0].person,
                d1[0].kind,
                d1[0].deadline,
                d1[0].norm.as_str()
            ),
            (
                anna,
                DeadlineKind::Vermerk,
                date!(2027 - 02 - 14),
                "§ 40 Abs. 3 GSO"
            )
        );
        // 2. Halbjahr: Absinken nach ausreichendem Zwischenzeugnis → sofort fällig
        s.set_grade(c.id, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c.id, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "SA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "6", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(
            (d2[0].kind, d2[0].deadline),
            (DeadlineKind::Mahnung, date!(2027 - 03 - 01))
        );
        assert!(d2[0].norm.contains("Art. 75 Abs. 1 BayEUG"));
    }

    #[test]
    fn baden_wuerttemberg_nur_hinweis_in_der_halbjahresinformation() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[9; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BW",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "10a Deutsch", "", "", "").unwrap();
        let q = s.create_course(y.id, "J1 Deutsch", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(c.id, &[p("Anna")], date!(2026 - 09 - 15))
            .unwrap();
        s.add_people(q.id, &[p("Ben")], date!(2026 - 09 - 15))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let ben = s.members(q.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        // Klasse 10: Hinweis in der Halbjahresinformation (§ 4 Abs. 2 NVO); J1 ohne Frist
        let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
        let ka = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        let nq = node(&mut s, q.id, 1, date!(2026 - 12 - 01));
        let scale = s
            .gradebook(q.id, 1, 0, date!(2026 - 12 - 01))
            .unwrap()
            .scale;
        let kq = s
            .add_assessment(nq, "Klausur 1", date!(2026 - 11 - 20), scale)
            .unwrap();
        let low = if scale == Scale::Points { "2" } else { "5" };
        s.set_score(kq, ben, low, ScoreStatus::Value).unwrap();
        let d1 = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d1.len(), 1);
        assert_eq!(
            (d1[0].kind, d1[0].deadline, d1[0].norm.as_str()),
            (
                DeadlineKind::Vermerk,
                date!(2027 - 01 - 31),
                "§ 4 Abs. 2 NVO"
            )
        );
        // 2. Halbjahr: keine Benachrichtigungspflicht, also keine Mahnung
        s.set_grade(c.id, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c.id, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "6", ScoreStatus::Value).unwrap();
        assert!(s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap().is_empty());
    }

    #[test]
    fn hessen_acht_wochen_vor_der_zeugnisausgabe() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[10; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "HE",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "8a Deutsch", "", "", "").unwrap();
        let e = s.create_course(y.id, "E1 Deutsch", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(c.id, &[p("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        s.add_people(e.id, &[p("Eva")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let eva = s.members(e.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        // 1. Halbjahr: Vermerk im Halbjahreszeugnis; Einführungsphase ohne Frist (§ 12 Abs. 6 OAVO)
        let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
        let ka = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        let book_e = s.gradebook(e.id, 1, 0, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(book_e.scale, Scale::Points);
        let ne = node(&mut s, e.id, 1, date!(2026 - 12 - 01));
        let ke = s
            .add_assessment(ne, "Klausur 1", date!(2026 - 11 - 20), Scale::Points)
            .unwrap();
        s.set_score(ke, eva, "2", ScoreStatus::Value).unwrap();
        let d1 = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d1.len(), 1);
        assert_eq!(
            (d1[0].person, d1[0].kind, d1[0].norm.as_str()),
            (anna, DeadlineKind::Vermerk, "§ 23 Abs. 2 VOGSV")
        );
        // 2. Halbjahr: auch nach mangelhafter Halbjahresnote Benachrichtigung („in allen Fällen“),
        // spätestens acht Wochen vor der Zeugnisausgabe (Fr 25.06.2027, Ferien ab 28.06.)
        s.set_grade(c.id, 1, anna, Some("5")).unwrap();
        let n2 = node(&mut s, c.id, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(
            (d2[0].kind, d2[0].deadline, d2[0].norm.as_str()),
            (
                DeadlineKind::Mahnung,
                date!(2027 - 04 - 30),
                "§ 23 Abs. 2 VOGSV"
            )
        );
    }

    #[test]
    fn hessen_klasse_10_vermerk_auf_besonderem_blatt() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[10; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "HE",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "10a Deutsch", "", "", "").unwrap();
        let p = ImportPerson {
            last_name: "Anna".into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(c.id, &[p], date!(2026 - 09 - 01)).unwrap();
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let n1 = s
            .gradebook(c.id, 1, 0, date!(2026 - 12 - 01))
            .unwrap()
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        let d = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].norm, "§ 23 Abs. 2, 4 VOGSV (besonderes Blatt)");
        assert_eq!(
            vermerk_label(&d[0].norm),
            "Vermerk auf besonderem Blatt prüfen"
        );
    }

    #[test]
    fn rheinland_pfalz_zwei_monate_vor_dem_letzten_unterrichtstag() {
        assert_eq!(
            minus_months(date!(2027 - 06 - 25), 2),
            date!(2027 - 04 - 25)
        );
        assert_eq!(
            minus_months(date!(2027 - 04 - 30), 2),
            date!(2027 - 02 - 28)
        );
        assert_eq!(
            minus_months(date!(2027 - 01 - 15), 2),
            date!(2026 - 11 - 15)
        );
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[12; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "RP",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "9a Deutsch", "", "", "").unwrap();
        let e = s.create_course(y.id, "11 Deutsch GK", "", "", "").unwrap();
        let q = s.create_course(y.id, "12 Deutsch LK", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(c.id, &[p("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        s.add_people(e.id, &[p("Eva")], date!(2026 - 09 - 01))
            .unwrap();
        s.add_people(q.id, &[p("Ben")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let eva = s.members(e.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let ben = s.members(q.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        // 1. Halbjahr: Klasse 9 gesonderte Mitteilung (§ 77 Abs. 1), 11/1 Vermerk über die
        // gefährdete Zulassung (§ 80 Abs. 5, Punkte), Qualifikationsphase ohne Frist
        let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
        let ka = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        assert_eq!(
            s.gradebook(e.id, 1, 0, date!(2026 - 12 - 01))
                .unwrap()
                .scale,
            Scale::Points
        );
        let ne = node(&mut s, e.id, 1, date!(2026 - 12 - 01));
        let ke = s
            .add_assessment(ne, "Kursarbeit 1", date!(2026 - 11 - 20), Scale::Points)
            .unwrap();
        s.set_score(ke, eva, "2", ScoreStatus::Value).unwrap();
        let nq = node(&mut s, q.id, 1, date!(2026 - 12 - 01));
        let kq = s
            .add_assessment(nq, "Kursarbeit 1", date!(2026 - 11 - 20), Scale::Points)
            .unwrap();
        s.set_score(kq, ben, "2", ScoreStatus::Value).unwrap();
        let mut d1 = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        d1.sort_by_key(|d| d.norm.clone());
        assert_eq!(d1.len(), 2);
        assert_eq!(
            (d1[0].person, d1[0].kind, d1[0].norm.as_str()),
            (
                anna,
                DeadlineKind::Vermerk,
                "§ 77 Abs. 1 Satz 2 ÜSchO (gesonderte Mitteilung)"
            )
        );
        assert_eq!(
            (d1[1].person, d1[1].norm.as_str()),
            (eva, "§ 80 Abs. 5 ÜSchO")
        );
        // 2. Halbjahr: erst jetzt gefährdet → zwei Monate vor dem letzten Unterrichtstag
        // (Fr 25.06.2027, Ferien ab 28.06.); 11/2 und 12 ohne Frist
        s.set_grade(c.id, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c.id, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5", ScoreStatus::Value).unwrap();
        let ne2 = node(&mut s, e.id, 2, date!(2027 - 03 - 01));
        let ke2 = s
            .add_assessment(ne2, "Kursarbeit 2", date!(2027 - 02 - 26), Scale::Points)
            .unwrap();
        s.set_score(ke2, eva, "1", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(
            (d2[0].kind, d2[0].deadline, d2[0].norm.as_str()),
            (
                DeadlineKind::Mahnung,
                date!(2027 - 04 - 25),
                "§ 77 Abs. 3 ÜSchO"
            )
        );
        // schon im Halbjahreszeugnis mangelhaft: keine zweite Mitteilung
        s.set_grade(c.id, 1, anna, Some("5")).unwrap();
        assert!(s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap().is_empty());
    }

    #[test]
    fn saarland_vermerk_und_mitteilung_nach_gymzeugno() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[13; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "SL",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let c = s.create_course(y.id, "8a Deutsch", "", "", "").unwrap();
        let q = s.create_course(y.id, "12 Deutsch LK", "", "", "").unwrap();
        let p = |l: &str| ImportPerson {
            last_name: l.into(),
            first_name: "X".into(),
            gender: String::new(),
            source_ref: String::new(),
        };
        s.add_people(c.id, &[p("Anna")], date!(2026 - 09 - 01))
            .unwrap();
        s.add_people(q.id, &[p("Ben")], date!(2026 - 09 - 01))
            .unwrap();
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let ben = s.members(q.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        // 1. Halbjahr: Vermerk im Halbjahreszeugnis (§ 16 Abs. 1), Hauptphase ohne Frist
        let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
        let ka = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        let nq = node(&mut s, q.id, 1, date!(2026 - 12 - 01));
        let kq = s
            .add_assessment(nq, "Kursarbeit 1", date!(2026 - 11 - 20), Scale::Points)
            .unwrap();
        s.set_score(kq, ben, "2", ScoreStatus::Value).unwrap();
        let d1 = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d1.len(), 1);
        assert_eq!(
            (d1[0].person, d1[0].kind, d1[0].norm.as_str()),
            (anna, DeadlineKind::Vermerk, "§ 16 Abs. 1 GymZeugnO")
        );
        // 2. Halbjahr: erst jetzt gefährdet → zwei Monate vor dem letzten Unterrichtstag
        // (Fr 25.06.2027, Sommerferien Saarland ab 28.06.)
        s.set_grade(c.id, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c.id, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(
            (d2[0].kind, d2[0].deadline, d2[0].norm.as_str()),
            (
                DeadlineKind::Mahnung,
                date!(2027 - 04 - 25),
                "§ 16 Abs. 2 GymZeugnO"
            )
        );
        // schon im Halbjahreszeugnis mit Vermerk: keine zweite Mitteilung
        s.set_grade(c.id, 1, anna, Some("5")).unwrap();
        assert!(s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap().is_empty());
    }

    #[test]
    fn sachsen_ohne_fristen() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[14; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "SN",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 08)).unwrap();
        let c = s.create_course(y.id, "8a Deutsch", "", "", "").unwrap();
        s.add_people(
            c.id,
            &[ImportPerson {
                last_name: "Anna".into(),
                first_name: "X".into(),
                gender: String::new(),
                source_ref: String::new(),
            }],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
        let n1 = s
            .gradebook(c.id, 1, 0, date!(2026 - 12 - 01))
            .unwrap()
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Assessments)
            .unwrap()
            .id;
        let ka = s
            .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka, anna, "6", ScoreStatus::Value).unwrap();
        // kein Vermerk, keine Mitteilungsfrist (SOGYA, VwV Schuljahresablauf 2026/2027)
        assert!(s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap().is_empty());
    }

    #[test]
    fn schleswig_holstein_hinweis_nur_mit_versetzung() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[15; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "SH",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        for label in ["9a Deutsch", "8a Deutsch", "11 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let n1 = s
                .gradebook(c.id, 1, 0, date!(2026 - 12 - 01))
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id;
            let ka = s
                .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
                .unwrap();
            s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        }
        // 9a: Versetzung in die 10; 8 → 9 ohne Versetzung (§ 9 Abs. 1 GymVO);
        // Einführungsphase: Versetzung in die Qualifikationsphase (§ 3 Abs. 2 OAPVO)
        let mut d = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        d.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].course_label, "11 Deutsch");
        assert_eq!(d[0].norm, "§ 7 Abs. 1 Nr. 3 ZVO, § 3 Abs. 2 OAPVO");
        assert_eq!(d[1].course_label, "9a Deutsch");
        assert_eq!(d[1].kind, DeadlineKind::Vermerk);
        assert_eq!(d[1].norm, "§ 7 Abs. 1 Nr. 3 ZVO");
        // 2. Halbjahr: keine Mitteilungsfrist
        assert!(s.deadlines(y.id, date!(2027 - 04 - 01)).unwrap().is_empty());
    }

    #[test]
    fn thueringen_vermerk_6_bis_10_und_fruehzeitige_unterrichtung() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[16; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "TH",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        let mut eight = None;
        for label in ["5a Deutsch", "8a Deutsch", "10 Deutsch", "11 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
            let ka = s
                .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
                .unwrap();
            s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
            if label == "8a Deutsch" {
                eight = Some((c.id, anna));
            }
        }
        // 5 → 6 Aufrücken ohne Versetzung (§ 51 Abs. 1 Satz 1 ThürSchulO); 11 ist
        // Qualifikationsphase ohne Versetzung (§ 81 Abs. 2); 10 ist die Einführungsphase
        let mut d = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        d.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].course_label, "10 Deutsch");
        assert_eq!(d[0].norm, "§ 60 Abs. 5 Satz 3, § 81 Abs. 1 ThürSchulO");
        assert_eq!(d[1].course_label, "8a Deutsch");
        assert_eq!(d[1].kind, DeadlineKind::Vermerk);
        assert_eq!(d[1].norm, "§ 60 Abs. 5 Satz 3 ThürSchulO");
        // 2. Halbjahr: erst jetzt gefährdet → schriftlich „möglichst frühzeitig“ (§ 18 Abs. 1)
        let (c8, anna) = eight.unwrap();
        s.set_grade(c8, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c8, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(
            (d2[0].kind, d2[0].deadline, d2[0].norm.as_str()),
            (
                DeadlineKind::Mahnung,
                date!(2027 - 03 - 01),
                "§ 18 Abs. 1 ThürSchulO (möglichst frühzeitig)"
            )
        );
    }

    #[test]
    fn rheinland_pfalz_orientierungsstufe_klasse_5_ohne_versetzung() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("r.db"), &[18; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "RP",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        for label in ["5a Deutsch", "6a Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let n1 = s
                .gradebook(c.id, 1, 0, date!(2026 - 12 - 01))
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id;
            let ka = s
                .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
                .unwrap();
            s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
        }
        // „Zwischen den Klassenstufen findet keine Versetzung statt“ (§ 18 Satz 6 ÜSchO):
        // nur Klasse 6 bekommt die Erinnerung
        let d = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].course_label, "6a Deutsch");
    }

    #[test]
    fn brandenburg_vermerk_und_benachrichtigung_zehn_wochen_vorher() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("b.db"), &[17; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BB",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        let mut eight = None;
        for label in ["8a Deutsch", "10 Deutsch", "11 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
            let ka = s
                .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
                .unwrap();
            s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
            if label == "8a Deutsch" {
                eight = Some((c.id, anna));
            }
        }
        // Jg. 3–10 Vermerk im Halbjahreszeugnis; 11 ist Qualifikationsphase
        let mut d = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        d.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].course_label, "10 Deutsch");
        assert_eq!(d[1].course_label, "8a Deutsch");
        assert_eq!(d[1].kind, DeadlineKind::Vermerk);
        assert_eq!(d[1].norm, "VV-Leistungsbewertung Nr. 4 Abs. 3");
        // 2. Halbjahr: Sommerferien ab 01.07.2027, Zeugnisausgabe 30.06., zehn Wochen vorher
        let (c8, anna) = eight.unwrap();
        s.set_grade(c8, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c8, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(
            (d2[0].kind, d2[0].deadline),
            (DeadlineKind::Mahnung, date!(2027 - 04 - 21))
        );
    }

    #[test]
    fn berlin_rechtzeitige_information_ohne_feste_frist() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("be.db"), &[18; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "BE",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        let mut eight = None;
        for label in ["8a Deutsch", "10 Deutsch", "11 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
            let ka = s
                .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
                .unwrap();
            s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
            if label == "8a Deutsch" {
                eight = Some((c.id, anna));
            }
        }
        // 1. Halbjahr: kein Vermerk, sondern Information sofort; 11 ist Qualifikationsphase
        let mut d = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        d.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        assert_eq!(d.len(), 2);
        assert!(d.iter().all(|i| i.kind == DeadlineKind::Mahnung));
        assert!(d.iter().all(|i| i.deadline == date!(2026 - 12 - 01)));
        assert_eq!(
            d[0].norm,
            "§ 3 Nr. 8 Sek I-VO, § 18 Abs. 1 VO-GO (rechtzeitig)"
        );
        assert_eq!(d[1].norm, "§ 3 Nr. 8 Sek I-VO (rechtzeitig)");
        // 2. Halbjahr: neue Gefährdung nach ausreichendem Halbjahreszeugnis, sofort fällig
        let (c8, anna) = eight.unwrap();
        s.set_grade(c8, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c8, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        assert_eq!(
            (d2[0].kind, d2[0].deadline),
            (DeadlineKind::Mahnung, date!(2027 - 03 - 01))
        );
        // auch nach mangelhaftem Halbjahreszeugnis: Information bleibt fällig
        s.set_grade(c8, 1, anna, Some("5")).unwrap();
        let d3 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d3.len(), 1);
        assert_eq!(d3[0].kind, DeadlineKind::Mahnung);
    }

    #[test]
    fn bremen_information_vor_den_osterferien_nur_in_9_und_10() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("hb.db"), &[20; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "HB",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        for label in ["8a Deutsch", "9a Deutsch", "10 Deutsch", "11 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            // Ab der Einführungsphase Punkte (§ 21 Zeugnisverordnung): 2 Punkte = mangelhaft
            let (scale, low) = if label.starts_with("8") || label.starts_with("9") {
                (Scale::GradesTendency, "5")
            } else {
                (Scale::Points, "2")
            };
            for (half, day) in [(1, date!(2026 - 11 - 20)), (2, date!(2027 - 02 - 26))] {
                let n = node(&mut s, c.id, half, day);
                let a = s.add_assessment(n, "KA", day, scale).unwrap();
                s.set_score(a, anna, low, ScoreStatus::Value).unwrap();
            }
            // schon das Halbjahreszeugnis mangelhaft (§ 11 Abs. 2 GymVO, § 17 Abs. 2 GyO-VO)
            s.set_grade(c.id, 1, anna, Some(low)).unwrap();
        }
        // 1. Halbjahr: kein Vermerk im Halbjahreszeugnis
        assert!(s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap().is_empty());
        // 2. Halbjahr: Jg. 9 und Einführungsphase, auch wenn schon das Halbjahr mangelhaft
        // war; Frist ist der Beginn der Osterferien (Mo 22.03.2027); 8 und 11 ohne Frist
        let mut d = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        d.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        let got: Vec<(&str, DeadlineKind, Date, &str)> = d
            .iter()
            .map(|i| (i.course_label.as_str(), i.kind, i.deadline, i.norm.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "10 Deutsch",
                    DeadlineKind::Mahnung,
                    date!(2027 - 03 - 22),
                    "§ 17 Abs. 2 GyO-VO"
                ),
                (
                    "9a Deutsch",
                    DeadlineKind::Mahnung,
                    date!(2027 - 03 - 22),
                    "§ 11 Abs. 2 GymVO"
                ),
            ]
        );
    }

    #[test]
    fn mecklenburg_vorpommern_unterrichtung_bis_30_april() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("mv.db"), &[21; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "MV",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        for label in ["6a Deutsch", "7a Deutsch", "10 Deutsch", "11 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            // Einführungsphase mit Noten (§ 15 Abs. 1 APVO M-V), Qualifikationsphase mit Punkten
            let (scale, low) = if label.starts_with("11") {
                (Scale::Points, "2")
            } else {
                (Scale::GradesTendency, "5")
            };
            for (half, day) in [(1, date!(2026 - 11 - 20)), (2, date!(2027 - 02 - 26))] {
                let n = node(&mut s, c.id, half, day);
                let a = s.add_assessment(n, "KA", day, scale).unwrap();
                s.set_score(a, anna, low, ScoreStatus::Value).unwrap();
            }
            // schon im Halbjahreszeugnis mangelhaft: zählt trotzdem (Stichtag, § 3 Abs. 1 VersVO)
            s.set_grade(c.id, 1, anna, Some(low)).unwrap();
        }
        // 1. Halbjahr: kein Vermerk im Halbjahreszeugnis; nur die Information zum 30. November
        // (§ 2 Abs. 2 LeistBewVO), und die nur bis Jahrgangsstufe 9
        let mut d1 = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        d1.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        let got1: Vec<(&str, DeadlineKind, Date, &str)> = d1
            .iter()
            .map(|i| (i.course_label.as_str(), i.kind, i.deadline, i.norm.as_str()))
            .collect();
        assert_eq!(
            got1,
            vec![
                (
                    "6a Deutsch",
                    DeadlineKind::Rueckmeldung,
                    date!(2026 - 11 - 30),
                    "§ 2 Abs. 2 LeistBewVO M-V"
                ),
                (
                    "7a Deutsch",
                    DeadlineKind::Rueckmeldung,
                    date!(2026 - 11 - 30),
                    "§ 2 Abs. 2 LeistBewVO M-V"
                ),
            ]
        );
        // vor dem Fenster (drei Wochen vorher) noch nichts
        assert!(s.deadlines(y.id, date!(2026 - 11 - 08)).unwrap().is_empty());
        // erledigt wie die Quartalsrückmeldung
        let (ic, ip) = (d1[0].course, d1[0].person);
        s.record_warning(
            ic,
            ip,
            1,
            DeadlineKind::Rueckmeldung,
            date!(2026 - 11 - 28),
            "",
        )
        .unwrap();
        let again = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(again.iter().filter(|x| x.done_on.is_some()).count(), 1);
        // ab drei Wochen vor dem 30. April: Information für 6a und 7a
        let april = s.deadlines(y.id, date!(2027 - 04 - 15)).unwrap();
        assert_eq!(
            april
                .iter()
                .filter(
                    |x| x.kind == DeadlineKind::Rueckmeldung && x.deadline == date!(2027 - 04 - 30)
                )
                .count(),
            2
        );
        // 2. Halbjahr: Jg. 7 und Einführungsphase bis 30.04.; 6 (Orientierungsstufe) und 11 nicht
        let mut d = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        d.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        let got: Vec<(&str, DeadlineKind, Date, &str)> = d
            .iter()
            .map(|i| (i.course_label.as_str(), i.kind, i.deadline, i.norm.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "10 Deutsch",
                    DeadlineKind::Mahnung,
                    date!(2027 - 04 - 30),
                    "§ 3 Abs. 2 VersVO"
                ),
                (
                    "7a Deutsch",
                    DeadlineKind::Mahnung,
                    date!(2027 - 04 - 30),
                    "§ 3 Abs. 2 VersVO"
                ),
            ]
        );
    }

    #[test]
    fn mecklenburg_vorpommern_durchschnitt_genau_4_5() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("mv45.db"), &[22; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "MV",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let day = date!(2027 - 02 - 26);
        // 8a: 4 und 5 → Durchschnitt 4,5 (gefährdet); 9a: 4 und 4 → 4,0 (nicht gefährdet)
        for (label, second) in [("8a Deutsch", "5"), ("9a Deutsch", "4")] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let n = s
                .gradebook(c.id, 2, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id;
            for (i, g) in ["4", second].into_iter().enumerate() {
                let a = s
                    .add_assessment(n, &format!("KA {i}"), day, Scale::GradesTendency)
                    .unwrap();
                s.set_score(a, anna, g, ScoreStatus::Value).unwrap();
            }
        }
        let d = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        let labels: Vec<&str> = d.iter().map(|i| i.course_label.as_str()).collect();
        assert_eq!(labels, vec!["8a Deutsch"]);
    }

    #[test]
    fn sachsen_anhalt_hinweis_und_benachrichtigung_zehn_wochen_vorher() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("st.db"), &[23; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "ST",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        let mut ids = Vec::new();
        for label in ["5a Deutsch", "10 Deutsch", "11 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            // Einführungsphase mit Noten (§ 7 Abs. 3 OberStV), Qualifikationsphase mit Punkten
            let (scale, low) = if label.starts_with("11") {
                (Scale::Points, "2")
            } else {
                (Scale::GradesTendency, "5")
            };
            for (half, day) in [(1, date!(2026 - 11 - 20)), (2, date!(2027 - 02 - 26))] {
                let n = node(&mut s, c.id, half, day);
                let a = s.add_assessment(n, "KA", day, scale).unwrap();
                s.set_score(a, anna, low, ScoreStatus::Value).unwrap();
            }
            ids.push((c.id, anna));
        }
        // 1. Halbjahr: Hinweis im Halbjahreszeugnis in Jg. 5 und der Einführungsphase
        let mut d = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        d.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        let got: Vec<(&str, DeadlineKind, &str)> = d
            .iter()
            .map(|i| (i.course_label.as_str(), i.kind, i.norm.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "10 Deutsch",
                    DeadlineKind::Vermerk,
                    "Nr. 4.1.2 RdErl. Zeugnisse"
                ),
                ("5a Deutsch", DeadlineKind::Vermerk, "§ 13 Abs. 1 VersetzVO"),
            ]
        );
        // 2. Halbjahr, Halbjahreszeugnis noch ausreichend: Benachrichtigung zehn Wochen vor dem
        // Jahreszeugnis (Sommerferien ab Sa 10.07.2027, Zeugnis Fr 09.07., Frist Fr 30.04.);
        // in der Einführungsphase ohne Frist
        for (c, anna) in &ids {
            s.set_grade(*c, 1, *anna, Some("4")).unwrap();
        }
        let today = date!(2027 - 03 - 01);
        let mut d = s.deadlines(y.id, today).unwrap();
        d.sort_by(|a, b| a.course_label.cmp(&b.course_label));
        let got: Vec<(&str, DeadlineKind, Date, &str)> = d
            .iter()
            .map(|i| (i.course_label.as_str(), i.kind, i.deadline, i.norm.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "10 Deutsch",
                    DeadlineKind::Mahnung,
                    today,
                    "Nr. 2.3 RdErl. Leistungsbewertung"
                ),
                (
                    "5a Deutsch",
                    DeadlineKind::Mahnung,
                    date!(2027 - 04 - 30),
                    "§ 13 Abs. 2 VersetzVO"
                ),
            ]
        );
        // Halbjahreszeugnis mangelhaft: Sek I ohne zweite Benachrichtigung (§ 13 Abs. 2 nur bei
        // später auftretender Gefährdung), Einführungsphase trotzdem Information (Nr. 2.3)
        for (c, anna) in &ids {
            s.set_grade(*c, 1, *anna, Some("5")).unwrap();
        }
        let d = s.deadlines(y.id, today).unwrap();
        let labels: Vec<&str> = d.iter().map(|i| i.course_label.as_str()).collect();
        assert_eq!(labels, vec!["10 Deutsch"]);
    }

    #[test]
    fn hamburg_lern_und_foerdervereinbarung_zum_halbjahr() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("hh.db"), &[19; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "HH",
            )
            .unwrap();
        s.set_half_years(&y, date!(2027 - 02 - 01)).unwrap();
        let node = |s: &mut Store, course, half, day| {
            s.gradebook(course, half, 0, day)
                .unwrap()
                .nodes
                .iter()
                .find(|n| n.kind == NodeKind::Assessments)
                .unwrap()
                .id
        };
        let mut eight = None;
        for label in ["8a Deutsch", "10 Deutsch", "11 Deutsch"] {
            let c = s.create_course(y.id, label, "", "", "").unwrap();
            s.add_people(
                c.id,
                &[ImportPerson {
                    last_name: "Anna".into(),
                    first_name: "X".into(),
                    gender: String::new(),
                    source_ref: String::new(),
                }],
                date!(2026 - 09 - 01),
            )
            .unwrap();
            let anna = s.members(c.id, date!(2026 - 12 - 01)).unwrap()[0].person_id;
            let n1 = node(&mut s, c.id, 1, date!(2026 - 12 - 01));
            let ka = s
                .add_assessment(n1, "KA 1", date!(2026 - 11 - 20), Scale::GradesTendency)
                .unwrap();
            s.set_score(ka, anna, "5", ScoreStatus::Value).unwrap();
            if label == "8a Deutsch" {
                eight = Some((c.id, anna));
            }
        }
        // 1. Halbjahr: Vereinbarung zu Beginn des 2. Halbjahres; 11 ist Studienstufe
        let d = s.deadlines(y.id, date!(2026 - 12 - 01)).unwrap();
        assert_eq!(d.len(), 2);
        assert!(d.iter().all(|i| i.kind == DeadlineKind::Mahnung
            && i.deadline == date!(2027 - 02 - 01)
            && i.norm == "§ 4, § 6 Abs. 4 VO-BF"));
        // 2. Halbjahr: neu „mangelhaft“ nach ausreichendem Halbjahreszeugnis
        let (c8, anna) = eight.unwrap();
        s.set_grade(c8, 1, anna, Some("4")).unwrap();
        let n2 = node(&mut s, c8, 2, date!(2027 - 03 - 01));
        let ka2 = s
            .add_assessment(n2, "KA 3", date!(2027 - 02 - 26), Scale::GradesTendency)
            .unwrap();
        s.set_score(ka2, anna, "5", ScoreStatus::Value).unwrap();
        let d2 = s.deadlines(y.id, date!(2027 - 03 - 01)).unwrap();
        assert_eq!(d2.len(), 1);
        // erster Schultag nach den Sommerferien (01.07.–11.08.2027): Do 12.08.2027
        assert_eq!(d2[0].deadline, date!(2027 - 08 - 12));
    }
}

#[cfg(test)]
mod feedback {
    use super::*;
    use crate::setup::ImportPerson;
    use time::macros::date;

    #[test]
    fn quartalsrueckmeldung_q_phase() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(&dir.path().join("t.db"), &[6; 32]).unwrap();
        let y = s
            .create_school_year(
                "2026/27",
                date!(2026 - 08 - 01),
                date!(2027 - 07 - 31),
                "NRW",
            )
            .unwrap();
        s.set_periods(
            y.id,
            None,
            [
                (date!(2026 - 08 - 01), date!(2027 - 01 - 31)),
                (date!(2027 - 02 - 01), date!(2027 - 07 - 31)),
            ],
            Some([date!(2026 - 11 - 13), date!(2027 - 04 - 16)]),
        )
        .unwrap();
        let q = s.create_course(y.id, "Q1 Deutsch G3", "", "", "").unwrap();
        s.add_people(
            q.id,
            &[ImportPerson {
                last_name: "Muster".into(),
                first_name: "Anna".into(),
                gender: String::new(),
                source_ref: String::new(),
            }],
            date!(2026 - 09 - 01),
        )
        .unwrap();
        let anna = s.members(q.id, date!(2026 - 11 - 01)).unwrap()[0].person_id;
        // Zu früh: nichts
        assert!(s.deadlines(y.id, date!(2026 - 10 - 01)).unwrap().is_empty());
        // Ab einer Woche vor Quartalsende: Rückmeldung fällig bis zwei Wochen danach
        let d = s.deadlines(y.id, date!(2026 - 11 - 10)).unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!(
            (d[0].kind, d[0].deadline),
            (DeadlineKind::Rueckmeldung, date!(2026 - 11 - 27))
        );
        s.record_warning(
            q.id,
            anna,
            1,
            DeadlineKind::Rueckmeldung,
            date!(2026 - 11 - 18),
            "",
        )
        .unwrap();
        assert_eq!(
            s.deadlines(y.id, date!(2026 - 11 - 20)).unwrap()[0].done_on,
            Some(date!(2026 - 11 - 18))
        );
        s.remove_warning(q.id, anna, 1, DeadlineKind::Rueckmeldung)
            .unwrap();
        assert!(s.feedback_given(q.id, 1).unwrap().is_empty());
    }
}
