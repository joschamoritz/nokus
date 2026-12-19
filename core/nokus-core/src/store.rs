//! Verschlüsselter Speicher (SQLite + SQLCipher) mit Migrationen und Änderungsprotokoll.
//!
//! Grundsätze (siehe 20 Konzept/Architektur.md):
//! - Eine Datenbankdatei je Gerät, verschlüsselt mit einem 256-Bit-Datenschlüssel.
//! - Der Schlüssel kommt von der Plattform (Schlüsselbund bzw. DPAPI), nie aus dem Kern.
//! - Jede Schreiboperation wird ab v0.1 im Änderungsprotokoll `ops` festgehalten.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension};
use zeroize::Zeroizing;

use crate::syncmeta::{self, Hlc};
use crate::CoreError;

/// Länge des Datenschlüssels in Byte (256 Bit).
pub const KEY_LEN: usize = 32;

/// Migrationen in fester Reihenfolge. Index + 1 = Schema-Version.
/// Bestehende Einträge nie ändern, nur neue anhängen.
pub(crate) const MIGRATIONS: &[&str] = &[
    // 1: Änderungsprotokoll (Grundlage für Rückgängig, Papierkorb, Versionsverlauf, Sync ab v0.2)
    "CREATE TABLE ops (
        op_id      TEXT PRIMARY KEY,   -- UUIDv7
        hlc        TEXT NOT NULL,      -- hybride logische Uhr
        device_id  TEXT NOT NULL,
        entity     TEXT NOT NULL,
        entity_id  TEXT NOT NULL,
        field      TEXT NOT NULL,
        value      TEXT,               -- JSON, NULL = gelöscht
        created_at TEXT NOT NULL
     );
     CREATE INDEX ops_by_entity ON ops(entity, entity_id);
     CREATE INDEX ops_by_hlc ON ops(hlc);",
    // 2: Einrichtung – Schuljahr, Zeiträume, Kalender, Lerngruppen, Personen, Stundenplan, Stunden
    "CREATE TABLE school_year (
        id TEXT PRIMARY KEY, label TEXT NOT NULL, start TEXT NOT NULL, end TEXT NOT NULL,
        land TEXT NOT NULL
     );
     CREATE TABLE period (
        id TEXT PRIMARY KEY, school_year TEXT NOT NULL REFERENCES school_year(id),
        kind TEXT NOT NULL, idx INTEGER NOT NULL, start TEXT NOT NULL, end TEXT NOT NULL,
        parent TEXT REFERENCES period(id), course TEXT
     );
     CREATE TABLE calendar_exception (
        id TEXT PRIMARY KEY, school_year TEXT NOT NULL REFERENCES school_year(id),
        kind TEXT NOT NULL, start TEXT NOT NULL, end TEXT NOT NULL, label TEXT NOT NULL,
        course_ids TEXT NOT NULL DEFAULT '[]', source TEXT NOT NULL
     );
     CREATE TABLE course (
        id TEXT PRIMARY KEY, school_year TEXT NOT NULL REFERENCES school_year(id),
        label TEXT NOT NULL, subject TEXT NOT NULL DEFAULT '', level TEXT NOT NULL DEFAULT '',
        course_type TEXT NOT NULL DEFAULT '', exam_regime TEXT NOT NULL DEFAULT 'apo_s1',
        scale TEXT NOT NULL DEFAULT 'grades_tendency', code_prefix TEXT NOT NULL DEFAULT '',
        source_ref TEXT NOT NULL DEFAULT ''
     );
     CREATE TABLE person (
        id TEXT PRIMARY KEY, last_name TEXT NOT NULL, first_name TEXT NOT NULL,
        gender TEXT NOT NULL DEFAULT '', source_ref TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL
     );
     CREATE TABLE membership (
        id TEXT PRIMARY KEY, person TEXT NOT NULL REFERENCES person(id),
        course TEXT NOT NULL REFERENCES course(id), valid_from TEXT NOT NULL, valid_to TEXT,
        reason TEXT NOT NULL, permanent_code TEXT NOT NULL DEFAULT ''
     );
     CREATE INDEX membership_by_course ON membership(course);
     CREATE TABLE timetable_version (
        id TEXT PRIMARY KEY, school_year TEXT NOT NULL REFERENCES school_year(id),
        valid_from TEXT NOT NULL, source TEXT NOT NULL, imported_at TEXT NOT NULL
     );
     CREATE TABLE timetable_slot (
        id TEXT PRIMARY KEY, version TEXT NOT NULL REFERENCES timetable_version(id),
        course TEXT NOT NULL REFERENCES course(id), weekday INTEGER NOT NULL,
        start TEXT NOT NULL, end TEXT NOT NULL, periods TEXT NOT NULL, pattern TEXT NOT NULL,
        room TEXT NOT NULL DEFAULT ''
     );
     CREATE TABLE lesson (
        id TEXT PRIMARY KEY, course TEXT NOT NULL REFERENCES course(id), date TEXT NOT NULL,
        start TEXT NOT NULL, end TEXT NOT NULL, periods TEXT NOT NULL, slot TEXT,
        room TEXT NOT NULL DEFAULT '', status TEXT NOT NULL, status_note TEXT,
        topic TEXT NOT NULL DEFAULT '', topic_source TEXT NOT NULL DEFAULT '',
        manually_changed INTEGER NOT NULL DEFAULT 0
     );
     CREATE UNIQUE INDEX lesson_unique ON lesson(course, date, start);
     CREATE INDEX lesson_by_date ON lesson(date);",
    // 3: Unterricht – nur Abweichungen werden gespeichert (anwesend, kein Eindruck = kein Datensatz)
    "CREATE TABLE attendance (
        lesson TEXT NOT NULL REFERENCES lesson(id), person TEXT NOT NULL REFERENCES person(id),
        state TEXT NOT NULL, late_minutes INTEGER NOT NULL DEFAULT 0,
        excused TEXT NOT NULL DEFAULT 'open', periods_missed TEXT NOT NULL DEFAULT '[]',
        PRIMARY KEY (lesson, person)
     );
     CREATE TABLE impression (
        lesson TEXT NOT NULL REFERENCES lesson(id), person TEXT NOT NULL REFERENCES person(id),
        value TEXT NOT NULL, comment TEXT NOT NULL DEFAULT '', tags TEXT NOT NULL DEFAULT '[]',
        set_at TEXT NOT NULL,
        PRIMARY KEY (lesson, person)
     );
     CREATE TABLE quick_mark (
        lesson TEXT NOT NULL REFERENCES lesson(id), person TEXT NOT NULL REFERENCES person(id),
        kind TEXT NOT NULL,
        PRIMARY KEY (lesson, person, kind)
     );
     CREATE TABLE seat (
        course TEXT NOT NULL REFERENCES course(id), person TEXT NOT NULL REFERENCES person(id),
        col INTEGER NOT NULL, row INTEGER NOT NULL,
        PRIMARY KEY (course, person)
     );",
    // 4: WebUntis-Abgleich – Abweichungen, die die Lehrkraft ausgeblendet hat
    "CREATE TABLE sync_dismissed (
        key TEXT PRIMARY KEY, dismissed_at TEXT NOT NULL
     );",
    // 5: Notenbuch je Lerngruppe und Halbjahr – Baum, Leistungen, Werte, gesetzte Noten
    "CREATE TABLE grade_book (
        course TEXT NOT NULL REFERENCES course(id), half INTEGER NOT NULL,
        template TEXT NOT NULL, scale TEXT NOT NULL, curve TEXT NOT NULL,
        PRIMARY KEY (course, half)
     );
     CREATE TABLE grade_node (
        id TEXT PRIMARY KEY, course TEXT NOT NULL REFERENCES course(id), half INTEGER NOT NULL,
        parent TEXT, label TEXT NOT NULL, weight REAL NOT NULL, method TEXT NOT NULL,
        kind TEXT NOT NULL, locked INTEGER NOT NULL DEFAULT 0, position INTEGER NOT NULL
     );
     CREATE TABLE assessment (
        id TEXT PRIMARY KEY, node TEXT NOT NULL REFERENCES grade_node(id), label TEXT NOT NULL,
        date TEXT NOT NULL, scale TEXT NOT NULL, counts INTEGER NOT NULL DEFAULT 1,
        position INTEGER NOT NULL
     );
     CREATE TABLE score (
        assessment TEXT NOT NULL REFERENCES assessment(id), person TEXT NOT NULL REFERENCES person(id),
        raw TEXT NOT NULL, status TEXT NOT NULL,
        PRIMARY KEY (assessment, person)
     );
     CREATE TABLE set_grade (
        course TEXT NOT NULL REFERENCES course(id), half INTEGER NOT NULL,
        person TEXT NOT NULL REFERENCES person(id), value TEXT NOT NULL, set_at TEXT NOT NULL,
        PRIMARY KEY (course, half, person)
     );",
    // 6: Sitzplan-Raum je Lerngruppe (Rastergröße, Tafel, Pult)
    "CREATE TABLE seat_layout (
        course TEXT PRIMARY KEY REFERENCES course(id), cols INTEGER NOT NULL, rows INTEGER NOT NULL,
        board TEXT NOT NULL, desk TEXT NOT NULL
     );",
    // 7: Gesetzte Teilnoten (Oberstufe: SoMi 1./2. Quartal und SoMi Halbjahr für Noten42)
    "CREATE TABLE set_part_grade (
        course TEXT NOT NULL REFERENCES course(id), half INTEGER NOT NULL, part TEXT NOT NULL,
        person TEXT NOT NULL REFERENCES person(id), value TEXT NOT NULL, set_at TEXT NOT NULL,
        PRIMARY KEY (course, half, part, person)
     );",
    // 8: Name der Lerngruppe in Obsidian (für das Thema der Stunde aus den Stundenentwürfen)
    "ALTER TABLE course ADD COLUMN obsidian_name TEXT NOT NULL DEFAULT '';",
    // 9: Vermerkte Benachrichtigungen (Mahnung nach § 50 Abs. 4 SchulG, Zeugnisvermerk)
    "CREATE TABLE warning (
        id TEXT PRIMARY KEY, course TEXT NOT NULL REFERENCES course(id),
        person TEXT NOT NULL REFERENCES person(id), half INTEGER NOT NULL, kind TEXT NOT NULL,
        done_on TEXT NOT NULL, note TEXT NOT NULL DEFAULT ''
     );",
    // 10: Jahresnote (Sek I/EF: Anteil 2. Halbjahr, gesetzte Jahresnote), Quartalsrückmeldung (Q-Phase)
    "CREATE TABLE year_share (
        course TEXT PRIMARY KEY REFERENCES course(id), share REAL NOT NULL, set_on TEXT NOT NULL
     );
     CREATE TABLE year_grade (
        course TEXT NOT NULL REFERENCES course(id), person TEXT NOT NULL REFERENCES person(id),
        value TEXT NOT NULL, set_at TEXT NOT NULL,
        PRIMARY KEY (course, person)
     );
     CREATE TABLE feedback_given (
        course TEXT NOT NULL REFERENCES course(id), half INTEGER NOT NULL,
        person TEXT NOT NULL REFERENCES person(id), given_on TEXT NOT NULL,
        PRIMARY KEY (course, half, person)
     );",
    // 11: Sync-Grundlage – Zeilenversion (hlc, origin), Löschmarken, Trigger (SQL aus syncmeta.rs)
    "-- syncmeta",
    // 12: Abgleich – Stand je Partnergerät und Liste „Bitte entscheiden“ (beides nur lokal)
    "CREATE TABLE sync_peer (
        device TEXT PRIMARY KEY, sent_upto TEXT NOT NULL DEFAULT '',
        received_upto TEXT NOT NULL DEFAULT '', last_sync TEXT
     );
     CREATE TABLE sync_conflict (
        id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, tbl TEXT NOT NULL,
        pk TEXT NOT NULL, local TEXT, remote TEXT, local_hlc TEXT, remote_hlc TEXT,
        remote_origin TEXT, created TEXT NOT NULL, dismissed INTEGER NOT NULL DEFAULT 0,
        UNIQUE (kind, tbl, pk)
     );",
    // 13: Kopplung mit dem anderen Gerät (gemeinsamer Schlüssel) und angefangene Kopplung (QR)
    "CREATE TABLE sync_pairing (
        peer TEXT PRIMARY KEY, label TEXT NOT NULL, key BLOB NOT NULL, created TEXT NOT NULL
     );
     CREATE TABLE sync_pairing_pending (
        id INTEGER PRIMARY KEY CHECK (id = 1), secret BLOB NOT NULL, pair_secret BLOB NOT NULL,
        label TEXT NOT NULL, created TEXT NOT NULL
     );",
    // 14: Ordner-Weg – zuletzt geschriebenes und gelesenes Paket je Partner
    "ALTER TABLE sync_peer ADD COLUMN last_written TEXT NOT NULL DEFAULT '';
     ALTER TABLE sync_peer ADD COLUMN last_read TEXT NOT NULL DEFAULT '';",
    // 15: Fächerfarben und abgeglichene Einstellungen (SQL aus syncmeta.rs)
    "-- sync15",
    // 16: Löschfristen – Protokoll ohne Personendaten; Änderungsprotokoll ohne Inhalte
    "CREATE TABLE deletion_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT, done_on TEXT NOT NULL,
        persons INTEGER NOT NULL, courses INTEGER NOT NULL, school_years INTEGER NOT NULL
     );
     UPDATE ops SET value = '1' WHERE value IS NOT NULL;",
    // 17: Abschluss-Prüfliste – Haken „gesehen“, letztes Füllen von Noten42 (SQL aus syncmeta.rs)
    "-- sync17",
    // 18: „Offen“ – Merker an Stunden („nichts einzutragen“) (SQL aus syncmeta.rs)
    "-- sync18",
    // 19: Personenprofil – Gesprächsnotizen (SQL aus syncmeta.rs)
    "-- sync19",
    // 20: Papierkorb – gelöschte Leistungen und Notizen 30 Tage wiederherstellbar (nur lokal);
    //     Wiedervorlage an Gesprächsnotizen (erscheint ab dem Tag unter „Offen“)
    "CREATE TABLE trash (
        id TEXT PRIMARY KEY, kind TEXT NOT NULL, label TEXT NOT NULL,
        course TEXT NOT NULL DEFAULT '', deleted_on TEXT NOT NULL, payload TEXT NOT NULL
     );
     ALTER TABLE person_note ADD COLUMN follow_up TEXT NOT NULL DEFAULT '';",
    // 21: Häkchen-Listen je Lerngruppe (SQL aus syncmeta.rs)
    "-- sync21",
    // 22: Farben im Notenbuch – je Bereich (Vorgabe) und je Leistung (Index der Palette, -1 = keine)
    "ALTER TABLE grade_node ADD COLUMN color INTEGER NOT NULL DEFAULT -1;
     ALTER TABLE assessment ADD COLUMN color INTEGER NOT NULL DEFAULT -1;",
    // 23: Abgleich mit mehr als zwei Geräten – lokale Änderungsnummer (SQL aus syncmeta.rs)
    "-- sync23",
    // 24: ausgegraute Zeilen gelöschter Personen in alten Listen (SQL aus syncmeta.rs)
    "-- sync24",
    // 25: nicht benotet / mündlich je Person, Löschung zurückstellen, K1/K2 je Klausur
    "-- sync25",
    // 26: Gehen und Wiederkommen (Pausen in einer Mitgliedschaft)
    "-- sync26",
    // 27: Kopplung gilt erst nach bestätigtem Prüfcode (auch bestehende: einmal bestätigen);
    //     zuletzt übernommenes Paket je Partner (Schutz gegen wieder eingespielte alte Pakete)
    "ALTER TABLE sync_pairing ADD COLUMN confirmed INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE sync_peer ADD COLUMN recv_issued TEXT NOT NULL DEFAULT '';",
    // 28: Zeitpunkte im Standardformat RFC 3339 (Datenbankprüfung 19.12.2026, M6; siehe
    //     timestamp.rs). Jedes Gerät schreibt selbst um, verschickt wird nichts: `lseq` steht
    //     dabei kurz auf -lseq-1 und danach wieder auf dem alten Wert. Bei geänderter Nummer und
    //     gleicher Version löst keiner der Abgleich-Trigger aus, Version und Nummer bleiben gleich.
    "UPDATE person SET created_at = nokus_ts(created_at), lseq = -lseq - 1
      WHERE created_at IS NOT nokus_ts(created_at);
     UPDATE person SET lseq = -lseq - 1 WHERE lseq < 0;
     UPDATE timetable_version SET imported_at = nokus_ts(imported_at), lseq = -lseq - 1
      WHERE imported_at IS NOT nokus_ts(imported_at);
     UPDATE timetable_version SET lseq = -lseq - 1 WHERE lseq < 0;
     UPDATE impression SET set_at = nokus_ts(set_at), lseq = -lseq - 1
      WHERE set_at IS NOT nokus_ts(set_at);
     UPDATE impression SET lseq = -lseq - 1 WHERE lseq < 0;
     UPDATE sync_dismissed SET dismissed_at = nokus_ts(dismissed_at), lseq = -lseq - 1
      WHERE dismissed_at IS NOT nokus_ts(dismissed_at);
     UPDATE sync_dismissed SET lseq = -lseq - 1 WHERE lseq < 0;
     UPDATE set_grade SET set_at = nokus_ts(set_at), lseq = -lseq - 1
      WHERE set_at IS NOT nokus_ts(set_at);
     UPDATE set_grade SET lseq = -lseq - 1 WHERE lseq < 0;
     UPDATE set_part_grade SET set_at = nokus_ts(set_at), lseq = -lseq - 1
      WHERE set_at IS NOT nokus_ts(set_at);
     UPDATE set_part_grade SET lseq = -lseq - 1 WHERE lseq < 0;
     UPDATE year_grade SET set_at = nokus_ts(set_at), lseq = -lseq - 1
      WHERE set_at IS NOT nokus_ts(set_at);
     UPDATE year_grade SET lseq = -lseq - 1 WHERE lseq < 0;
     UPDATE closing_mark SET value = nokus_ts(value), lseq = -lseq - 1
      WHERE kind = 'noten42_filled' AND value IS NOT nokus_ts(value);
     UPDATE closing_mark SET lseq = -lseq - 1 WHERE lseq < 0;
     UPDATE sync_conflict SET created = nokus_ts(created);
     UPDATE sync_pairing SET created = nokus_ts(created);
     UPDATE sync_pairing_pending SET created = nokus_ts(created);
     UPDATE sync_peer SET last_sync = nokus_ts(last_sync) WHERE last_sync IS NOT NULL;
     -- Indizes für Abfragen je Person und je Notenbereich (Datenbankprüfung 19.12.2026, L3)
     CREATE INDEX IF NOT EXISTS impression_by_person ON impression(person);
     CREATE INDEX IF NOT EXISTS attendance_by_person ON attendance(person);
     CREATE INDEX IF NOT EXISTS score_by_person ON score(person);
     CREATE INDEX IF NOT EXISTS quick_mark_by_person ON quick_mark(person);
     CREATE INDEX IF NOT EXISTS membership_by_person ON membership(person);
     CREATE INDEX IF NOT EXISTS grade_node_by_course ON grade_node(course, half);
     CREATE INDEX IF NOT EXISTS assessment_by_node ON assessment(node);
     CREATE INDEX IF NOT EXISTS timetable_slot_by_version ON timetable_slot(version);",
];

/// Höchste Schema-Version, die dieser Kern kennt.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

/// Zustand des Speichers für Anzeige und Diagnose (ohne Personendaten).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreStatus {
    pub schema_version: u32,
    pub cipher_version: String,
    pub op_count: u64,
}

pub struct Store {
    conn: Connection,
    clock: Arc<Mutex<Hlc>>,
    /// Im Ordner abgelehnte Pakete je Partner (nur im Speicher): Datei-Prüfsumme, Prüfcode der
    /// Kopplung, Meldung. Dieselbe Datei wird bis zum nächsten Start nicht
    /// erneut entschlüsselt und geprüft, ihre Meldung erscheint aber weiter.
    pub(crate) rejected: HashMap<String, (String, String, String)>,
}

impl Store {
    /// Öffnet (oder erzeugt) die verschlüsselte Datenbank und bringt das Schema auf den aktuellen Stand.
    pub fn open(path: &Path, key: &[u8]) -> Result<Self, CoreError> {
        Self::open_with(path, key, true)
    }

    /// Wie `open`; `restamp = false` lässt unplausible Versionen stehen. Nur für das
    /// Wiederherstellen, das erst Zähler und Gerätestand in Ordnung bringt und dann selbst neu
    /// stempelt (sonst bekämen die Einträge Nummern, die Partner schon bestätigt haben).
    /// Legt außerdem keine Kopie vor dem Update an (Zwischendatei, L6).
    pub(crate) fn open_with(path: &Path, key: &[u8], restamp: bool) -> Result<Self, CoreError> {
        if key.len() != KEY_LEN {
            return Err(CoreError::InvalidKeyLength {
                expected: KEY_LEN,
                actual: key.len(),
            });
        }

        let conn = Connection::open(path)?;
        pin_cipher(&conn)?;
        // Rohschlüssel als Blob-Literal: SQLCipher überspringt dann die Schlüsselableitung (PBKDF2),
        // weil der Schlüssel bereits zufällig und 256 Bit lang ist.
        apply_key(&conn, key_literal(key).as_bytes())?;

        // Erst ein Lesezugriff zeigt, ob der Schlüssel passt.
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|_| CoreError::WrongKeyOrCorrupt)?;

        // `secure_delete`: Freigewordene Seiten werden überschrieben, Gelöschtes bleibt nicht als
        // Rest in der Datei stehen (Löschfristen, Papierkorb; Datenbankprüfung 19.12.2026, M2)
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON;")?;
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get::<_, String>(0))?;

        conn.execute_batch(META_SQL)?;
        let mut store = Store {
            conn,
            clock: Arc::new(Mutex::new(Hlc::default())),
            rejected: HashMap::new(),
        };
        // Uhr und Gerät als SQL-Funktionen, bevor Migration und Trigger sie brauchen
        let device = store.device_id()?;
        syncmeta::register(&store.conn, device, store.clock.clone())?;
        // Namen nach DIN 5007 sortieren (Ö, Ü, Ç nicht hinter Z)
        store.conn.create_scalar_function(
            "nokus_name_key",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| Ok(crate::names::sort_key(&ctx.get::<String>(0)?)),
        )?;
        // Vor jedem Update des Schemas eine vollständige Kopie daneben legen: Geht beim Umbau
        // trotz Transaktionen etwas schief, ist der Stand von vorher da.
        let current = store.schema_version()?;
        // Nicht bei Zwischendateien (`restamp = false`: Wiederherstellen, Rettung, Stand vor dem
        // Abgleich): Deren Ursprung bleibt ohnehin liegen, die Kopie wäre nur ein weiterer Rest mit
        // Personendaten (Datenbankprüfung 19.12.2026, L6).
        if restamp && current > 0 && current < SCHEMA_VERSION {
            copy_before_update(&store.conn, path, key, current)?;
        }
        store.migrate()?;
        // Papierkorb nach 30 Tagen leeren – bei jedem Start, nicht erst beim Öffnen der Liste
        store.purge_trash()?;
        // Löschmarken: alt genug und von jedem Partner bestätigt (M8), unabhängig vom Abgleichsweg
        store.purge_tombstones()?;
        // Das Änderungsprotokoll `ops` wird seit 19.12.2026 nicht mehr geschrieben (M4); Einträge
        // älterer Fassungen hier löschen (`secure_delete` überschreibt sie). Die leere Tabelle
        // bleibt für ältere Fassungen und das offene Format stehen.
        store.conn.execute("DELETE FROM ops", [])?;
        if let Some(h) = syncmeta::max_hlc(&store.conn)? {
            store.observe_hlc(&h);
        }
        // Stempel des zuletzt erstellten Pakets: Neue Pakete müssen neuer sein (Schutz gegen
        // wieder eingespielte alte Pakete beim Empfänger), auch wenn keine Zeile neuer ist
        let issued: Option<String> = store
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'last_issued'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(h) = issued {
            store.observe_hlc(&h);
        }
        if restamp {
            store.restamp_implausible()?;
        }
        Ok(store)
    }

    /// Unplausible Versionen neu stempeln (`syncmeta::restamp_implausible`), in einer Transaktion.
    pub(crate) fn restamp_implausible(&mut self) -> Result<usize, CoreError> {
        let tx = self.conn.transaction()?;
        // Stand einer eingespielten Sicherung (`restored_hlc`, geht als `old_hlc` mit jedem
        // Paket hinaus): unplausibel hielte er jede Zeile beim Partner für „alt“
        let restored: Option<String> = tx
            .query_row(
                "SELECT value FROM meta WHERE key = 'restored_hlc'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if restored.is_some_and(|h| !h.is_empty() && !syncmeta::plausible_hlc(&h)) {
            let max = syncmeta::max_hlc(&tx)?.unwrap_or_default();
            tx.execute(
                "UPDATE meta SET value = ?1 WHERE key = 'restored_hlc'",
                [max],
            )?;
        }
        let n = syncmeta::restamp_implausible(&tx)?;
        tx.commit()?;
        Ok(n)
    }

    fn schema_version(&self) -> Result<u32, CoreError> {
        let v: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.and_then(|s| s.parse().ok()).unwrap_or(0))
    }

    fn migrate(&mut self) -> Result<(), CoreError> {
        self.conn.execute_batch(META_SQL)?;
        let current = self.schema_version()?;
        if current > SCHEMA_VERSION {
            return Err(CoreError::SchemaTooNew {
                found: current,
                supported: SCHEMA_VERSION,
            });
        }
        run_migrations(&mut self.conn, current, SCHEMA_VERSION)
    }
}

/// Kopie der Datenbank vor einem Schema-Update, verschlüsselt mit demselben Schlüssel:
/// `<name>-zurückgelegt-<Unixzeit>-vor-update-<Fassung>.db` neben der Datenbank. Der Name folgt
/// den zur Seite gelegten Datenbanken; iPad und PC löschen sie nach 30 Tagen und bei „Alles
/// löschen“ mit. Scheitert die Kopie, wird nicht migriert (lieber nicht starten als ohne Netz).
pub(crate) fn copy_before_update(
    conn: &Connection,
    path: &Path,
    key: &[u8],
    from: u32,
) -> Result<std::path::PathBuf, CoreError> {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("nokus");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let target = path.with_file_name(format!("{stem}-zurückgelegt-{stamp}-vor-update-{from}.db"));
    // Erst in eine Zwischendatei, dann umbenennen: Eine halbe Kopie sieht nie wie eine fertige aus.
    let tmp = path.with_file_name(format!("{stem}-vor-update.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let fail = |e: String| {
        CoreError::Data(format!("Vor dem Update konnte keine Kopie der Daten angelegt werden ({e}). NoKuS ändert deshalb nichts; bitte Speicherplatz prüfen und neu starten."))
    };
    let tmp_str = tmp.to_str().ok_or_else(|| fail("Pfad".into()))?;
    let literal = key_literal(key);
    conn.execute(
        "ATTACH DATABASE ?1 AS vor_update KEY ?2",
        rusqlite::params![tmp_str, literal.as_str()],
    )?;
    let exported = conn
        .query_row("SELECT sqlcipher_export('vor_update')", [], |_| Ok(()))
        .map_err(|e| fail(e.to_string()));
    conn.execute_batch("DETACH DATABASE vor_update;")?;
    if let Err(e) = exported {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, &target).map_err(|e| fail(e.to_string()))?;
    Ok(target)
}

/// Anlegen der Tabelle `meta` (vor jeder Migration, auch in der Vergleichsdatenbank).
pub(crate) const META_SQL: &str =
    "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);";

/// Legt die Verschlüsselung auf SQLCipher 4 fest (Seitengröße 4096, HMAC-SHA512,
/// PBKDF2-HMAC-SHA512 mit 256 000 Runden), statt sich auf die Vorgaben der Bibliothek zu
/// verlassen: Ändert eine spätere SQLCipher-Fassung ihre Vorgaben, blieben Datenbank und
/// Sicherungen sonst unlesbar (Datenbankprüfung 19.12.2026, M1). Muss **vor** `PRAGMA key` bzw.
/// `ATTACH … KEY` stehen. `cipher_default_compatibility` gilt für jede danach angelegte
/// Verschlüsselung dieser Verbindung, auch für angehängte Dateien (Sicherung, Kopie vor dem
/// Update, Zwischendatei beim Wiederherstellen).
pub(crate) fn pin_cipher(conn: &Connection) -> Result<(), CoreError> {
    conn.execute_batch("PRAGMA cipher_default_compatibility = 4;")?;
    Ok(())
}

/// Der SQL-Text, den ein Eintrag aus `MIGRATIONS` ausführt. Die Einträge „-- syncNN“ stehen für
/// SQL, das `syncmeta` aus den Tabellenlisten erzeugt. Auch dieser erzeugte Text darf sich nie
/// mehr ändern; der Test `migrationen_bleiben_unveraendert` in `upgrade.rs` hält ihn fest
/// (Datenbankprüfung 19.12.2026, H2).
pub(crate) fn migration_text(sql: &str) -> String {
    match sql {
        "-- syncmeta" => syncmeta::migration_sql(),
        "-- sync15" => syncmeta::migration_15_sql(),
        "-- sync17" => syncmeta::migration_17_sql(),
        "-- sync18" => syncmeta::migration_18_sql(),
        "-- sync19" => syncmeta::migration_19_sql(),
        "-- sync21" => syncmeta::migration_21_sql(),
        "-- sync23" => syncmeta::migration_23_sql(),
        "-- sync24" => syncmeta::migration_24_sql(),
        "-- sync25" => syncmeta::migration_25_sql(),
        "-- sync26" => syncmeta::migration_26_sql(),
        other => other.to_string(),
    }
}

/// Führt die Migrationen `from + 1 ..= to` aus, jede in eigener Transaktion.
pub(crate) fn run_migrations(conn: &mut Connection, from: u32, to: u32) -> Result<(), CoreError> {
    // Migration 28 braucht `nokus_ts`, auch auf Verbindungen ohne `Store` (Wiederherstellen,
    // Schema einer Sicherung, Tests)
    crate::timestamp::register(conn)?;
    for (i, sql) in MIGRATIONS
        .iter()
        .enumerate()
        .take(to as usize)
        .skip(from as usize)
    {
        let version = (i + 1) as u32;
        let tx = conn.transaction()?;
        tx.execute_batch(&migration_text(sql))?;
        tx.execute(
            "INSERT INTO meta(key, value) VALUES ('schema_version', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [version.to_string()],
        )?;
        tx.commit()?;
    }
    Ok(())
}

/// Ein Eintrag aus `sqlite_master`: Art, Name, Tabelle und SQL (Leerraum vereinheitlicht).
pub(crate) type SchemaObject = (String, String, String, String);

/// Alle Tabellen, Indizes, Trigger und Sichten der Datenbank `schema` (z. B. `main`).
pub(crate) fn schema_objects(
    conn: &Connection,
    schema: &str,
) -> Result<BTreeSet<SchemaObject>, CoreError> {
    let mut st = conn.prepare(&format!(
        "SELECT type, name, tbl_name, coalesce(sql, '') FROM \"{}\".sqlite_master",
        schema.replace('"', "\"\"")
    ))?;
    let rows = st.query_map([], |r| {
        let sql: String = r.get(3)?;
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            sql.split_whitespace().collect::<Vec<_>>().join(" "),
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Schema, das NoKuS selbst für `version` anlegt: dieselben Migrationen in einer leeren
/// Datenbank im Speicher. Damit wird eine Sicherung verglichen, bevor sie übernommen wird.
pub(crate) fn expected_schema(version: u32) -> Result<BTreeSet<SchemaObject>, CoreError> {
    let mut conn = Connection::open_in_memory()?;
    conn.execute_batch(META_SQL)?;
    syncmeta::register(&conn, "schema".into(), Arc::new(Mutex::new(Hlc::default())))?;
    run_migrations(&mut conn, 0, version.min(SCHEMA_VERSION))?;
    schema_objects(&conn, "main")
}

impl Store {
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Fremde Zeitstempel in die eigene Uhr übernehmen (nach dem Zusammenführen).
    pub(crate) fn observe_hlc(&self, hlc: &str) {
        if let Ok(mut c) = self.clock.lock() {
            c.observe(hlc);
        }
    }

    /// Neuer Stempel für ein Paket (HLC dieses Geräts), wird als `last_issued` gemerkt.
    pub(crate) fn issue_stamp(&self) -> Result<String, CoreError> {
        let me = self.device_id()?;
        let stamp = self
            .clock
            .lock()
            .map_err(|_| CoreError::Data("Uhr gesperrt".into()))?
            .next(&me);
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES ('last_issued', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [&stamp],
        )?;
        Ok(stamp)
    }

    pub(crate) fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Mehrere Schreibschritte als Einheit: ganz oder gar nicht (Datenbankprüfung 19.12.2026,
    /// M5). Für Abläufe, die über andere Methoden schreiben und darum keine `Transaction` halten
    /// können. Ein Absturz mittendrin hinterlässt nichts Halbes, ein Fehler nimmt alles zurück.
    ///
    /// Als SAVEPOINT verschachtelbar; innen deshalb `savepoint()` statt `transaction()` nehmen
    /// (ein BEGIN innerhalb schlägt fehl).
    pub(crate) fn atomic<T>(
        &mut self,
        steps: impl FnOnce(&mut Store) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        self.conn.execute_batch("SAVEPOINT nokus_atomic")?;
        match steps(self) {
            Ok(v) => {
                self.conn.execute_batch("RELEASE nokus_atomic")?;
                Ok(v)
            }
            Err(e) => {
                // Zurücknehmen; scheitert das, bleibt der ursprüngliche Fehler der wichtigere
                let _ = self
                    .conn
                    .execute_batch("ROLLBACK TO nokus_atomic; RELEASE nokus_atomic");
                Err(e)
            }
        }
    }

    /// Geräte-ID für das Änderungsprotokoll (beim ersten Aufruf erzeugt).
    pub fn device_id(&self) -> Result<String, CoreError> {
        let id: Option<String> = self
            .conn
            .query_row("SELECT value FROM meta WHERE key = 'device_id'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(id) = id {
            return Ok(id);
        }
        let id = uuid::Uuid::now_v7().to_string();
        self.conn.execute(
            "INSERT INTO meta(key, value) VALUES ('device_id', ?1)",
            [&id],
        )?;
        Ok(id)
    }

    /// Zustand für die Diagnoseanzeige.
    pub fn status(&self) -> Result<StoreStatus, CoreError> {
        let cipher_version: String = self
            .conn
            .query_row("PRAGMA cipher_version", [], |r| r.get(0))
            .optional()?
            .unwrap_or_default();
        let op_count: i64 = self
            .conn
            .query_row("SELECT count(*) FROM ops", [], |r| r.get(0))?;
        Ok(StoreStatus {
            schema_version: self.schema_version()?,
            cipher_version,
            op_count: op_count as u64,
        })
    }
}

/// Rohschlüssel als SQLCipher-Blob-Literal `x'…'`, das beim Freigeben überschrieben wird. Die
/// Kapazität steht vorab fest: Wüchse der Text, bliebe eine ungelöschte Teilkopie zurück.
pub(crate) fn key_literal(key: &[u8]) -> Zeroizing<String> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = Zeroizing::new(String::with_capacity(key.len() * 2 + 3));
    s.push_str("x'");
    for b in key {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s.push('\'');
    s
}

/// Setzt den Schlüssel über `sqlite3_key` statt über `PRAGMA key`. So steht er nicht im SQL-Text,
/// im Parser oder in einer vorbereiteten Anweisung, die SQLite ungelöscht freigäbe.
/// SQLCipher kopiert ihn in einen eigenen Puffer und überschreibt diesen beim Schließen selbst
/// (Prüfung zeroize 19.12.2026, ZA-0001). Ein Blob-Literal `x'…'` gilt wie bei `PRAGMA key`
/// als Rohschlüssel, alles andere als Passwort.
pub(crate) fn apply_key(conn: &Connection, secret: &[u8]) -> Result<(), CoreError> {
    let len = std::os::raw::c_int::try_from(secret.len())
        .map_err(|_| CoreError::Data("Schlüssel zu lang.".into()))?;
    // SAFETY: `conn.handle()` ist die offene Verbindung `conn`, `secret` lebt über den Aufruf
    // hinaus. SQLCipher kopiert die Bytes und behält keinen Zeiger darauf.
    let rc = unsafe { rusqlite::ffi::sqlite3_key(conn.handle(), secret.as_ptr().cast(), len) };
    if rc != rusqlite::ffi::SQLITE_OK {
        return Err(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rc), None).into());
    }
    Ok(())
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> Vec<u8> {
        vec![byte; KEY_LEN]
    }

    /// M1 (Datenbankprüfung 19.12.2026): Datenbank und Sicherung nutzen fest die Einstellungen
    /// von SQLCipher 4, wie in `Datenformat.md` zugesagt.
    #[test]
    fn verschluesselung_ist_auf_sqlcipher_4_festgelegt() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("nokus.db"), &key(7)).unwrap();
        let get = |c: &Connection, p: &str| -> String {
            let v: rusqlite::types::Value = c
                .query_row(&format!("PRAGMA {p}"), [], |r| r.get(0))
                .unwrap();
            match v {
                rusqlite::types::Value::Integer(i) => i.to_string(),
                rusqlite::types::Value::Text(s) => s,
                other => format!("{other:?}"),
            }
        };
        assert_eq!(get(store.conn(), "cipher_page_size"), "4096");
        assert_eq!(get(store.conn(), "kdf_iter"), "256000");
        assert_eq!(get(store.conn(), "cipher_hmac_algorithm"), "HMAC_SHA512");
        assert_eq!(
            get(store.conn(), "cipher_kdf_algorithm"),
            "PBKDF2_HMAC_SHA512"
        );

        // Die Sicherung lässt sich mit ausdrücklich gesetzter Fassung 4 öffnen, wie es ein
        // fremdes Werkzeug („SQLCipher 4 defaults“) tut
        let file = dir.path().join("s.nokus-backup");
        store.export_backup(&file, "Ein langes Passwort").unwrap();
        let c = Connection::open(&file).unwrap();
        c.execute_batch("PRAGMA key = 'Ein langes Passwort'; PRAGMA cipher_compatibility = 4;")
            .unwrap();
        let v: String = c
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema_version'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION.to_string());
    }

    /// M4 (19.12.2026): Einträge älterer Fassungen im Änderungsprotokoll fallen beim Öffnen weg,
    /// die Tabelle selbst bleibt (offenes Format, ältere Fassungen).
    #[test]
    fn altes_aenderungsprotokoll_wird_beim_oeffnen_geloescht() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nokus.db");
        {
            let store = Store::open(&path, &key(7)).unwrap();
            store
                .conn()
                .execute(
                    "INSERT INTO ops(op_id, hlc, device_id, entity, entity_id, field, value, created_at)
                     VALUES ('a', 'h', 'd', 'person', 'p', '*', '1', 'jetzt')",
                    [],
                )
                .unwrap();
            assert_eq!(store.status().unwrap().op_count, 1);
        }
        let store = Store::open(&path, &key(7)).unwrap();
        assert_eq!(store.status().unwrap().op_count, 0);
        let table: i64 = store
            .conn()
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'ops'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(table, 1);
    }

    /// M5: `atomic` nimmt bei einem Fehler alle Schritte zurück, auch verschachtelte; bei Erfolg
    /// bleibt alles stehen.
    #[test]
    fn atomic_ganz_oder_gar_nicht() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(&dir.path().join("nokus.db"), &key(7)).unwrap();
        let get = |s: &Store, k: &str| s.setting(k).unwrap();
        let r: Result<(), CoreError> = store.atomic(|s| {
            s.set_setting("a", Some("1"))?;
            s.atomic(|s| s.set_setting("b", Some("2")))?;
            {
                let sp = s.conn_mut().savepoint()?;
                sp.execute("INSERT INTO app_setting(key, value) VALUES ('c', '3')", [])?;
                sp.commit()?;
            }
            Err(CoreError::Data("Abbruch".into()))
        });
        assert!(r.is_err());
        for k in ["a", "b", "c"] {
            assert_eq!(
                get(&store, k),
                None,
                "{k} hätte zurückgenommen werden müssen"
            );
        }
        store
            .atomic(|s| {
                s.set_setting("a", Some("1"))?;
                s.atomic(|s| s.set_setting("b", Some("2")))
            })
            .unwrap();
        assert_eq!(get(&store, "a").as_deref(), Some("1"));
        assert_eq!(get(&store, "b").as_deref(), Some("2"));
        // Danach normale Transaktionen wieder möglich (nichts offen geblieben)
        store.conn_mut().transaction().unwrap().commit().unwrap();
    }

    /// M8: Ohne Partner und ohne Abgleich verschwinden alte Löschmarken beim Öffnen, junge
    /// bleiben (Schutz, falls später ein Gerät mit altem Stand gekoppelt wird).
    #[test]
    fn alte_loeschmarken_verschwinden_beim_oeffnen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nokus.db");
        let ms = |days: i64| {
            let now = time::OffsetDateTime::now_utc().unix_timestamp();
            format!("{:013}-0000-geraet", (now - days * 86_400) * 1000)
        };
        {
            let store = Store::open(&path, &key(7)).unwrap();
            for (pk, days) in [("alt", crate::folder::TOMBSTONE_KEEP_DAYS + 1), ("jung", 3)] {
                store
                    .conn()
                    .execute(
                        "INSERT INTO tombstone(tbl, pk, hlc, origin, lseq)
                         VALUES ('person', ?1, ?2, 'geraet', 1)",
                        rusqlite::params![pk, ms(days)],
                    )
                    .unwrap();
            }
        }
        let store = Store::open(&path, &key(7)).unwrap();
        let left: Vec<String> = store
            .conn()
            .prepare("SELECT pk FROM tombstone")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(left, ["jung"]);
    }

    #[test]
    fn neue_datenbank_hat_aktuelles_schema_und_ist_verschluesselt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nokus.db");
        let store = Store::open(&path, &key(7)).unwrap();
        let status = store.status().unwrap();
        assert_eq!(status.schema_version, SCHEMA_VERSION);
        assert!(
            !status.cipher_version.is_empty(),
            "SQLCipher ist nicht aktiv"
        );
        assert_eq!(status.op_count, 0);
        drop(store);

        // Eine unverschlüsselte SQLite-Datei beginnt mit „SQLite format 3\0“.
        let header = std::fs::read(&path).unwrap();
        assert!(
            !header.starts_with(b"SQLite format 3"),
            "Datei liegt im Klartext vor"
        );
    }

    /// „Datei vor App“: Jede Tabelle ist in `core/Datenformat.md` beschrieben.
    #[test]
    fn jede_tabelle_steht_in_datenformat_md() {
        const DOC: &str = include_str!("../../Datenformat.md");
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("nokus.db"), &key(3)).unwrap();
        let mut stmt = store
            .conn()
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .unwrap();
        let tables: Vec<String> = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let missing: Vec<&String> = tables
            .iter()
            .filter(|t| !DOC.contains(&format!("#### `{t}`")))
            .collect();
        assert!(
            missing.is_empty(),
            "In core/Datenformat.md fehlen Tabellen: {missing:?}"
        );
    }

    /// „Datei vor App“: auch jede Spalte steht im Abschnitt ihrer Tabelle (Datenbankprüfung
    /// 19.12.2026, L1). `hlc`, `origin`, `lseq` sind unter „Allgemeines“ für alle beschrieben.
    #[test]
    fn jede_spalte_steht_in_datenformat_md() {
        const DOC: &str = include_str!("../../Datenformat.md");
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("nokus.db"), &key(3)).unwrap();
        let c = store.conn();
        let tables: Vec<String> = c
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut missing = Vec::new();
        for t in &tables {
            let head = format!("#### `{t}`");
            let Some(start) = DOC.find(&head) else {
                continue; // fehlt ganz: meldet `jede_tabelle_steht_in_datenformat_md`
            };
            let rest = &DOC[start + head.len()..];
            let section = &rest[..rest.find("\n#").unwrap_or(rest.len())];
            let cols: Vec<String> = c
                .prepare(&format!("SELECT name FROM pragma_table_info('{t}')"))
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            for col in cols {
                if ["hlc", "origin", "lseq"].contains(&col.as_str()) {
                    continue;
                }
                if !section.contains(&format!("`{col}`")) {
                    missing.push(format!("{t}.{col}"));
                }
            }
        }
        assert!(
            missing.is_empty(),
            "In core/Datenformat.md fehlen Spalten ({}): {missing:?}",
            missing.len()
        );
    }

    #[test]
    fn wiederoeffnen_mit_gleichem_schluessel_klappt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nokus.db");
        drop(Store::open(&path, &key(1)).unwrap());
        let store = Store::open(&path, &key(1)).unwrap();
        assert_eq!(store.status().unwrap().schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn falscher_schluessel_wird_abgelehnt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nokus.db");
        drop(Store::open(&path, &key(1)).unwrap());
        match Store::open(&path, &key(2)) {
            Err(CoreError::WrongKeyOrCorrupt) => {}
            other => panic!("erwartet WrongKeyOrCorrupt, erhalten: {:?}", other.err()),
        }
    }

    #[test]
    fn schluessel_falscher_laenge_wird_abgelehnt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nokus.db");
        assert!(matches!(
            Store::open(&path, &[0u8; 16]),
            Err(CoreError::InvalidKeyLength {
                expected: 32,
                actual: 16
            })
        ));
    }

    #[test]
    fn alte_datenbank_bekommt_zeilenversionen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("alt.db");
        {
            // Stand vor der Sync-Grundlage (Schema 10) mit einem Schuljahr
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", to_hex(&key(5))))
                .unwrap();
            conn.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);")
                .unwrap();
            for sql in &MIGRATIONS[..10] {
                conn.execute_batch(sql).unwrap();
            }
            conn.execute_batch(
                "INSERT INTO meta VALUES ('schema_version', '10');
                 INSERT INTO school_year(id, label, start, end, land)
                 VALUES ('y1', '2025/26', '2025-08-01', '2026-07-31', 'NW');",
            )
            .unwrap();
        }
        let store = Store::open(&path, &key(5)).unwrap();
        assert_eq!(store.status().unwrap().schema_version, SCHEMA_VERSION);
        let (hlc, origin): (String, String) = store
            .conn()
            .query_row(
                "SELECT hlc, origin FROM school_year WHERE id = 'y1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(!hlc.is_empty());
        assert_eq!(origin, store.device_id().unwrap());
        // Nachgezogenes Schema gleicht dem einer neuen Datenbank (Vergleich beim Wiederherstellen)
        assert_eq!(
            schema_objects(store.conn(), "main").unwrap(),
            expected_schema(SCHEMA_VERSION).unwrap()
        );
    }

    #[test]
    fn hex_kodierung() {
        assert_eq!(to_hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
    }
}
