# NoKuS-Datenformat

NoKuS folgt dem Grundsatz **„Datei vor App“** (File over App): Was die App speichert, muss sich auch ohne NoKuS öffnen und lesen lassen, in einem offenen, beschriebenen Format, ohne Konto und ohne Server. Diese Datei beschreibt das Format. Sie liegt beim Code und wird mit jeder Änderung am Schema nachgezogen; ein Test prüft, dass jede Tabelle hier vorkommt.

Grenze: Schülerdaten sind personenbezogen. Sie liegen nur verschlüsselt vor und müssen nach Ablauf der Löschfrist gelöscht werden (§ 9 Abs. 2 VO-DV I), auch in Kopien und Exporten.

## Die Dateien

| Datei | Format | Schlüssel |
|---|---|---|
| Datenbank auf dem Gerät (`nokus.db`) | SQLite mit SQLCipher 4 | zufälliger 256-Bit-Schlüssel im Schlüsselbund (iPad) bzw. per DPAPI an die Windows-Anmeldung gebunden (PC) |
| Sicherung (`*.nokus-backup`) | dieselbe Datenbank, SQLCipher 4 | **dein Sicherungspasswort**, Einstellungen von SQLCipher 4 (PBKDF2-HMAC-SHA512, 256 000 Runden, Seitengröße 4096). Seit 19.12.2026 im Code fest eingestellt, nicht mehr von den Vorgaben der Bibliothek abhängig |
| Export „Als Dateien exportieren“ (`*.zip`) | ZIP mit AES-256 (WinZip-AES), darin CSV und Markdown | **dein Exportpasswort**, mindestens 12 Zeichen. WinZip-AES leitet den Schlüssel nur mit PBKDF2-HMAC-SHA1 und 1000 Runden ab (vom ZIP-Format festgelegt): Das Passwort muss deshalb stark sein (z. B. ein Satz aus vier, fünf Wörtern), und die Datei gehört auf einen verschlüsselten Datenträger. |

Ohne NoKuS gibt es zwei Wege: die **Sicherung** (vollständige Datenbank, braucht ein SQLCipher-Werkzeug) und den **Export** (Tabellen und Text, braucht nur ein Packprogramm wie 7-Zip).

**Zur Seite gelegte Stände:** Neben `nokus.db` können Dateien `nokus-zurückgelegt-<Unixzeit>-….db` liegen, jeweils mit `-wal`/`-shm`, wenn vorhanden: vor einem Update (`…-vor-update-<Fassung>.db`), vor dem Wiederherstellen einer Sicherung (`…-vor-wiederherstellung.db`), vor dem Zurückholen des Stands vor dem Abgleich (`…-vor-zurückholen.db`), vor dem Übernehmen einer automatischen Kopie (`…-vor-rettung.db`), die automatischen Wochenkopien selbst (`…-wochenkopie.db`, seit 19.12.2026: nach der täglichen Prüfung `PRAGMA quick_check` einmal pro Woche, die letzten drei bleiben liegen) und nach „Neu beginnen“ (`nokus-zurückgelegt-<Unixzeit>.db`). Sie sind mit demselben Geräteschlüssel verschlüsselt wie `nokus.db`. NoKuS löscht sie nach 30 Tagen und bei „Alles löschen“. Gelöschte Daten (Löschfrist, Papierkorb) werden in `nokus.db` überschrieben (`secure_delete`), können aber bis dahin noch in einem zur Seite gelegten Stand stehen.

## Export als Dateien

Inhalt der ZIP-Datei:

- `LIESMICH.md` – was drin ist, Hinweis zur Löschfrist
- `Datenformat.md` – diese Beschreibung
- je Lerngruppe ein Ordner `<Schuljahr> <Lerngruppe>/`:
  - `Kursbuch.md` – alle Stunden mit Datum, Stunde, Zeit, Status und Thema, **ohne Namen**
  - `Notenbuch 1. Halbjahr.csv`, `Notenbuch 2. Halbjahr.csv` – je Person die Eindrücke, alle Leistungen, Vorschlag und gesetzte Note
  - `Fehlzeiten.csv`, `Eindrücke.csv` – je Eintrag eine Zeile
- `Rohdaten/` – jede Tabelle mit Unterrichtsdaten als CSV, Spalten wie unten beschrieben (ohne `hlc`/`origin`/`lseq`). Nicht enthalten sind die Tabellen für den Abgleich (`ops`, `tombstone`, `meta`, `sync_*`).

CSV: Trennzeichen Semikolon, UTF-8 mit BOM, Zeilenende CRLF – öffnet sich in Excel, Numbers und LibreOffice mit Umlauten. Felder mit Semikolon, Komma, Anführungszeichen oder Zeilenumbruch stehen in Anführungszeichen (RFC 4180). Beginnt ein Wert – oder ein Teil nach einem Komma oder Zeilenumbruch – nach etwaigem Leerraum, Steuer- oder Formatzeichen (z. B. U+FEFF) oder Anführungszeichen mit `=`, `+`, `-` oder `@`, steht ein Apostroph `'` davor, damit kein Tabellenprogramm ihn als Formel ausführt (Eindrücke `+`, `--` stehen also als `'+`, `'--`). Am Wertanfang steht der Apostroph ganz vorn (`'  =1`), nach Komma oder Zeilenumbruch direkt vor dem Formelzeichen (`a, '-2`). **Das gilt auch für `Rohdaten/`** (Entscheidung 14.12.2026): Auch diese Dateien öffnet man in Excel, der Schutz geht vor Wortgleichheit. Wer die Rohdaten maschinell einliest, entfernt einen Apostroph, der an diesen Stellen vor `=`, `+`, `-`, `@` steht; Zahlen wie `-1` stehen dort also als `'-1`. Die Dateinamen im ZIP sind nicht verschlüsselt; sie nennen Schuljahr und Lerngruppe, aber keine Personen.

Geprüft am 07.12.2026 mit einer unabhängigen AES-ZIP-Bibliothek (pyzipper) an einem Export mit erfundenen Daten.

## Sicherung ohne NoKuS öffnen

Geprüft am 07.12.2026 mit einer Test-Sicherung (erfundene Daten) und einer unabhängigen SQLCipher-Bibliothek (4.12): alle Tabellen lesbar.

**Mit einem Programm:** [DB Browser for SQLite](https://sqlitebrowser.org/) in der Ausgabe *mit SQLCipher* (Windows, macOS, Linux). Datei öffnen, als Verschlüsselung „SQLCipher 4 defaults“ wählen, Passwort eingeben. Danach lassen sich die Tabellen ansehen und als CSV exportieren.

**Mit der Kommandozeile** (`sqlcipher`):

```sql
PRAGMA key = 'dein Sicherungspasswort';
SELECT label FROM course;
-- unverschlüsselte Kopie, z. B. für andere SQLite-Werkzeuge:
ATTACH DATABASE 'klartext.db' AS klar KEY '';
SELECT sqlcipher_export('klar');
DETACH DATABASE klar;
```

Eine unverschlüsselte Kopie enthält Schülerdaten im Klartext: nur auf einem verschlüsselten Datenträger ablegen und nach Gebrauch löschen.

**Nur lesen.** Die Tabellen haben Trigger, die die NoKuS-Funktionen `nokus_hlc()` und `nokus_origin()` aufrufen. Außerhalb von NoKuS gibt es sie nicht; Schreibversuche brechen deshalb mit einem Fehler ab. Lesen und Exportieren gehen ohne Einschränkung.

## Allgemeines

- **Kennungen** (`id`, `person`, `course` usw.) sind UUIDs als Text.
- **Datum** als Text `JJJJ-MM-TT`, **Uhrzeit** als `HH:MM`, **Zeitpunkte** (`*_at`, `created`, `last_sync`, der Wert von `closing_mark` bei `noten42_filled`) in UTC nach RFC 3339 mit fester Länge, z. B. `2026-12-07T08:41:04.450Z` (seit Format 28). Bis Format 27 stand dort `2026-12-07 8:41:04.45 +00:00:00` (Stunde ohne führende Null, wechselnd viele Nachkommastellen); Format 28 hat alle Werte umgeschrieben.
- **Listen** (z. B. `periods`, `tags`, `course_ids`) als JSON-Text.
- **Halbjahr** (`half`): `1` oder `2`.
- Gespeichert wird nur, was abweicht: Wer anwesend ist und keinen Eindruck hat, hat keine Zeile in `attendance` oder `impression`.
- Spalten **`hlc`** und **`origin`** (fast alle Tabellen): Version der Zeile für den Abgleich, Format `<Millisekunden>-<Zähler>-<Gerät>`, und das Gerät, das zuletzt geändert hat. Für die Inhalte ohne Bedeutung.
- Spalte **`lseq`** (dieselben Tabellen und `tombstone`, seit Format 23): fortlaufende Änderungsnummer auf diesem Gerät, damit der Abgleich mit mehreren Geräten weiß, was ein Partner schon hat. Für die Inhalte ohne Bedeutung.

## Tabellen

### Einrichtung

#### `school_year`
Schuljahr (`id`). `label` (z. B. „2026/27“), `start`, `end`, `land` (Bundesland, z. B. `NRW`).

#### `period`
Halbjahre, Quartale und Notenschluss (`id`) eines Schuljahres (`school_year`). `kind`: `half`, `quarter` oder `grade_close` (Notenschluss vor der Zeugniskonferenz, `start` = `end` = Datum; fehlt er, gilt Halbjahresende − 14 Tage); `idx`: Nummer (Halbjahr 1–2, Quartal 1–4, beim Notenschluss das Halbjahr); `start`, `end`; `parent`: übergeordneter Zeitraum; `course`: gesetzt, wenn eine Lerngruppe eigene Zeiträume hat.

#### `calendar_exception`
Ferien und freie Tage (`id`) eines Schuljahres (`school_year`). `kind`: `holiday` (Ferien), `public_holiday` (Feiertag), `movable_day` (beweglicher Ferientag), `pedagogical_day` (pädagogischer Tag), `event` (Veranstaltung); `start`, `end`, `label`; `course_ids`: betroffene Lerngruppen (leer = alle); `source`: Herkunft (z. B. `nrw` für die amtlichen Ferien).

#### `course`
Lerngruppe (`id`) in einem Schuljahr (`school_year`). `label` (z. B. „9b Deutsch“), `subject`, `level`, `course_type`, `exam_regime` (Prüfungsordnung, z. B. `apo_s1`), `scale` (Notenskala, siehe unten), `code_prefix`, `source_ref` (Herkunft beim Einlesen), `obsidian_name` (Name in den Obsidian-Notizen für das Stundenthema).

#### `person`
Schülerin oder Schüler (`id`). `last_name`, `first_name`, `gender`, `source_ref`, `created_at`.

#### `membership`
Zugehörigkeit (`id`) einer Person (`person`) zu einer Lerngruppe (`course`). `valid_from`, `valid_to` (leer = noch in der Gruppe), `reason` (z. B. `import`; `continued` = aus der Lerngruppe des Vorjahres fortgeführt; `transfer` = im Schuljahr aus einer anderen Lerngruppe gewechselt, dieselbe Person), `permanent_code` (Dauerkürzel für Korrekturen, `K07`: „K“ und die Nummer mit mindestens zwei Ziffern, also auch `K104` oder `K1000`; leer = keins. Die Langform `<code_prefix>_K07` wird nicht gespeichert, sondern aus `course.code_prefix` gebildet).

#### `membership_pause`
Zeitraum (`id`), in dem eine Person zwischendurch nicht in der Lerngruppe war (gegangen und wiedergekommen, seit Stand 26). `course`, `person`, `start` und `end` (erster und letzter Tag der Pause). An diesen Tagen steht sie in keiner Anwesenheitsliste, Leistungen darin sind für sie nicht fällig. Die Mitgliedschaft selbst bleibt eine Zeile.

#### `timetable_version`
Stand des Stundenplans (`id`) eines Schuljahres (`school_year`) ab `valid_from`; `source` (Herkunft), `imported_at`.

#### `timetable_slot`
Eine Stunde im Wochenplan (`id`) eines Stundenplanstands (`version`) für eine Lerngruppe (`course`). `weekday` (0 = Montag bis 4 = Freitag), `start`, `end`, `periods` (Stunden als JSON, z. B. `[3,4]`), `pattern` (`all`, `odd` = ungerade Wochen, `even` = gerade Wochen), `room`.

#### `lesson`
Eine einzelne Stunde (`id`) einer Lerngruppe (`course`). `date`, `start`, `end`, `periods`, `slot` (Herkunft aus dem Plan), `room`, `status` (`planned`, `held`, `cancelled`, `moved`, `special`), `status_note`, `topic` (Thema), `topic_source` (`obsidian:<Pfad>` aus Obsidian, `manual` von Hand), `manually_changed` (1 = von Hand geändert).

### Unterricht

#### `attendance`
Abweichende Anwesenheit je Stunde (`lesson`) und Person (`person`). `state`: `absent` oder `late` (anwesend wird nicht gespeichert); `late_minutes`; `excused`: `open`, `yes`, `no`; `periods_missed`: versäumte Einzelstunden als JSON.

#### `impression`
Eindruck je Stunde (`lesson`) und Person (`person`). `value`: `++`, `+`, `o`, `-`, `--`; `comment`; `tags` (JSON); `set_at`.

#### `quick_mark`
Schnellmarkierung je Stunde (`lesson`) und Person (`person`). `kind`: `homework_missing` (Hausaufgabe fehlt), `material_missing` (Material fehlt).

#### `seat`
Sitzplatz einer Person (`person`) in einer Lerngruppe (`course`). `col`, `row` im Raster der Lerngruppe.

#### `seat_layout`
Raster des Raums je Lerngruppe (`course`). `cols`, `rows`, `board` (Lage der Tafel, z. B. `top`), `desk` (Lage des Pults, z. B. `right`).

### Noten

#### `grade_book`
Notenbuch je Lerngruppe (`course`) und Halbjahr (`half`). `template` (`deutsch_sek1`, `geschichte_sek1`, `oberstufe_schriftlich`, `oberstufe_muendlich`), `scale`, `curve` (Umrechnung der Eindrücke als JSON).

#### `grade_node`
Knoten im Notenbaum (`id`; z. B. „Schriftlich“, „SoMi“) einer Lerngruppe (`course`) und eines Halbjahres (`half`). `parent`, `label`, `weight` (Gewicht), `method` (`mean` = Mittelwert, `mean_drop_worst` = Mittelwert ohne schlechtesten Wert), `kind` (`group`, `impressions` = aus den Eindrücken, `assessments` = aus Leistungen), `locked`, `position`, `color` (Farbe als Vorgabe für die Spalten darin: Index der Palette 0–7, -1 = keine; nur Darstellung).

#### `assessment`
Leistung (`id`; Klassenarbeit, Test, Referat …). `node`, `label`, `date`, `scale`, `counts` (1 = zählt), `position`, `color` (eigene Spaltenfarbe, Index 0–7, -1 = die des Bereichs; nur Darstellung), `n42` (seit Format 25: Spalte im Noten42-Export, 0 = nach Datum, 1 = K1, 2 = K2, 3 = keine).

#### `score`
Ergebnis einer Person (`person`) in einer Leistung (`assessment`). `raw`: Eingabe in der Skala der Leistung; `status`: `value` (Wert gilt), `makeup_pending` (wird nachgeschrieben), `exempt` (befreit).

#### `set_grade`
Von der Lehrkraft gesetzte Halbjahresnote je Lerngruppe (`course`), Halbjahr (`half`) und Person (`person`). `value` in der Skala der Lerngruppe; `set_at`.

#### `set_part_grade`
Gesetzte Teilnote je Lerngruppe (`course`), Halbjahr (`half`) und Person (`person`). `part`: `somi_q1`, `somi_q2` (Sonstige Mitarbeit je Quartal), `somi` (Halbjahr), `klausur` (Klausurnote KG), alle Oberstufe mit `value` in Punkten; seit 21.12.2026 in der Sekundarstufe I `note_q1`, `note_q2` (Quartalsnote als Gesamtnote, `value` als Note mit Tendenz, geht in keine Rechnung ein); `set_at`. Seit 10.12.2026 rechnet der Vorschlag für die Kursnote mit der gesetzten Teilnote statt mit den Einzelwerten dieses Bereichs; seit 21.12.2026 im Halbjahr ohne `somi` mit dem Mittel aus `somi_q1` und `somi_q2`, wenn beide gesetzt sind.

#### `grade_flag`
Seit Format 25. Vermerk je Lerngruppe (`course`), Halbjahr (`half`) und Person (`person`): `kind` = `ungraded` (in diesem Halbjahr nicht benotet, z. B. Gast; fällt aus Prüfliste und Noten42-Export) oder `oral` (mündlich: Klausuren entfallen, der Vorschlag rechnet nur mit der Sonstigen Mitarbeit).

#### `year_share`
Anteil des 2. Halbjahres an der Jahresnote (Sek I, EF) je Lerngruppe (`course`), `share` zwischen 0,5 und 0,67; `set_on`.

#### `year_grade`
Gesetzte Jahresnote je Lerngruppe (`course`) und Person (`person`). `value`, `set_at`.

#### `warning`
Vermerkte Benachrichtigung (`id`) je Lerngruppe (`course`), Halbjahr (`half`) und Person (`person`). `kind`: `mahnung` (§ 50 Abs. 4 SchulG), `vermerk` (Zeugnisvermerk), `rueckmeldung` (Quartalsrückmeldung); `done_on`, `note`.

#### `feedback_given`
Quartalsrückmeldung je Lerngruppe (`course`), Halbjahr (`half`) und Person (`person`) gegeben am `given_on` (Q-Phase).

#### `closing_mark`
Merker der Abschluss-Prüfliste je `course` und `half`. `kind` `few_impressions` oder `deviation` mit `person`: dieser „prüfen“-Punkt wurde am `value` (Datum) als gesehen abgehakt. `kind` `noten42_filled` mit leerer `person`: Noten42 zuletzt gefüllt zum Zeitpunkt `value`.

#### `lesson_mark`
Merker an einer Stunde (`lesson`) für „Offen“. `kind` `nothing_to_record`: Die Stunde wurde am `value` (Datum) mit „nichts einzutragen“ abgehakt und steht nicht mehr unter „Stunden ohne Eintrag“. `kind` `no_topic`: Die Stunde wurde am `value` mit „leer lassen“ abgehakt und steht nicht mehr unter „Kursbuch fehlt“.

#### `person_note`
Gesprächsnotiz (`id`) zu einer Person (`person`) in einer Lerngruppe (`course`): `date` (Tag des Gesprächs), `text` (Freitext, z. B. „Elternsprechtag: …“). Personendaten wie Eindrücke: Teil der Auskunft je Person, gelöscht mit der Person bzw. der Lerngruppe. `follow_up`: Wiedervorlage (Datum oder leer); ab dem Tag steht die Notiz unter „Offen“.

#### `checklist`
Häkchen-Liste (`id`) einer Lerngruppe (`course`), z. B. „Einverständnis zurück“: `label`, `due` (Frist oder leer – danach stehen alle ohne Häkchen unter „Offen“), `position` (Reihenfolge). Keine Note, kein Einfluss auf Berechnungen.

#### `check_mark`
Häkchen einer Person (`person`) in einer Liste (`checklist`) mit dem Tag (`done_on`). Fehlt die Zeile, ist das Häkchen nicht gesetzt. Personendaten: Teil der Auskunft je Person, gelöscht mit der Person bzw. der Lerngruppe.

#### `retention_hold`
Seit Format 25. Löschung einer Person (`person`) nach der Frist zurückgestellt bis `until` (Datum), mit Grund (`reason`, Pflicht), z. B. Widerspruch gegen eine Note. Danach erscheint die Person wieder unter „Offen“. Gelöscht mit der Person.

#### `member_gap`
Seit Format 24. Ausgegraute Zeile in der Liste einer Lerngruppe (`course`) an der Stelle (`position`, ab 0), an der eine nach der Löschfrist gelöschte Person stand. Enthält nichts, das auf die Person zurückführt; `id` ist aus Lerngruppe und Stelle gebildet. Die Stelle zählt in der Liste zum Ende des Schuljahres (Personen nach Nachname, Vorname, dazwischen die ausgegrauten Zeilen). Gelöscht mit der Lerngruppe.

**Skalen** (`scale`, gilt für `course`, `grade_book`, `assessment`):
- `grades_tendency`: Noten mit Tendenz, `1+` bis `6` (z. B. `2-`, `3+`, `4`).
- `grades`: ganze Noten ohne Tendenz, `1` bis `6` (seit 22.12.2026). Im Notenbuch (`grade_book.scale`) umschaltbar zwischen `grades_tendency` und `grades`; der Vorschlag ist dann eine ganze Note. Leistungen behalten ihre eigene Skala, ältere Leistungen mit Tendenz bleiben also erhalten. Ältere App-Versionen lesen einen unbekannten Wert als `grades_tendency`.
- `points`: Punkte `0`–`15` (Oberstufe; 15 = 1+, 0 = 6).
- `percent`: Prozent `0`–`100`, die Note ergibt sich aus dem Notenschlüssel der Leistung.

### Einstellungen

#### `meta`
Nur auf diesem Gerät, als `key`/`value`: `schema_version` (Stand des Formats), `device_id`, `last_backup` (Tag der letzten abgelegten Sicherung), nach einer Wiederherstellung `restored_seq` und `restored_hlc` (Stand der Sicherung; gilt beim Koppeln als alt), `last_issued` (Stempel des zuletzt erstellten Abgleichpakets, Format wie `hlc`; neue Pakete sind immer neuer), `last_check` (Tag der letzten bestandenen Prüfung, als Tage seit 1970 in UTC).

#### `app_setting`
Einstellungen, die mit dem anderen Gerät abgeglichen werden, als `key`/`value`, z. B. `webuntis_link`, `course_book` = `on` (Kursbuch in NoKuS führen). `bell_schedule` = eigene Stundenzeiten der Schule als JSON-Liste `[{"number":1,"start":"07:55","end":"08:40"}]` (seit 21.12.2026; fehlt der Schlüssel, gilt die Vorlage). `beispiel` = `1` markiert die Datenbank von „Beispiel ansehen“ (erfundene Daten); dieser Schlüssel gilt nur auf dem Gerät und wird nie abgeglichen (ein Partner kann ihn weder senden noch setzen). `pseudonyms` = `on` schaltet das Modul „Pseudonyme für Korrekturen“ ein; `code_high:<Lerngruppe>` hält die höchste je vergebene Kürzelnummer (die nächste vergibt NoKuS darüber). `code_used:<Lerngruppe>:<Nummer>` = `1` für jede je vergebene Kürzelnummer (seit 14.12.2026; ein Schlüssel je Nummer, damit beim Abgleich keine verloren geht); eine solche Nummer wird nie neu vergeben, auch nicht nach dem Löschen der Person. `code_floor:<Lerngruppe>` = bis zu dieser Nummer gilt jede als vergeben – der Stand von `code_high`, als die Lerngruppe die ersten `code_used`-Einträge bekam (ältere Daten kennen nur `code_high`; Lücken darin lassen sich nicht von gelöschten Personen unterscheiden). Fehlt `code_floor`, gilt `code_high`. Nie vergebene Lücken darüber (z. B. nach einer übernommenen Liste mit K05, aber ohne K02) lassen sich beim Übernehmen einer Liste noch vergeben. `continued:<alte Lerngruppe>` = Kennung der Lerngruppe, in der sie im neuen Schuljahr fortgeführt wurde. `selfdoc_teacher`, `selfdoc_school`, `selfdoc_place`, `selfdoc_dpo` (Datenschutzbeauftragte/r der Schule, seit 20.12.2026), `device_owner:<Gerät>` (`privat`/`dienstlich`), `device_name:<Gerät>`: Angaben für die Selbstdokumentation.

#### `subject_color`
Fächerfarbe: `subject`, `palette` (Nummer der Farbe).

### Abgleich und Protokoll

Diese Tabellen enthalten keine Unterrichtsdaten, nur den Stand des Abgleichs.

#### `ops`
Früheres Änderungsprotokoll (wann welche Zeile geändert wurde, seit Format 16 ohne Inhalte): `op_id`, `device_id`, `entity` (Tabelle), `entity_id` (Zeile), `field`, `value`, `created_at`. **Seit 19.12.2026 leer:** NoKuS schreibt nichts mehr hinein und löscht beim Öffnen, was ältere Fassungen eingetragen haben. Die Tabelle bleibt für ältere Fassungen bestehen.

#### `tombstone`
Löschmarken: gelöschte Zeilen (`tbl`, `pk`), damit die Löschung auch auf dem anderen Gerät ankommt. Werden beim Öffnen entfernt, wenn sie älter als 90 Tage sind und jeder gekoppelte Partner sie bestätigt hat (ohne Kopplung allein nach dem Alter).

#### `sync_dismissed`
WebUntis-Abweichungen, die ausgeblendet wurden: `key` (Art, Tag, Uhrzeit und Termin der Abweichung, z. B. `extra:2026-12-07T08:00:…`), `dismissed_at`.

#### `sync_peer`
Stand des Abgleichs je Partnergerät (`device`). `last_sync`: Zeitpunkt des letzten Abgleichs; `last_written`, `last_read`: Kennzeichen des zuletzt geschriebenen und gelesenen Pakets im Ordner (nur, um Unverändertes nicht erneut zu verarbeiten). `sent_upto`, `received_upto`: Stand bis Format 22, seitdem unbenutzt. Seit Format 23 über die Änderungsnummer: `sent_seq` (bis hier hat der Partner die Änderungen dieses Geräts), `recv_seq` (bis hier sind die Änderungen des Partners angekommen). Seit Format 27 `recv_issued`: Stempel des zuletzt übernommenen Pakets dieses Partners; ältere oder gleiche Pakete werden nicht noch einmal übernommen.

#### `sync_counter`
Zähler der Änderungsnummer `lseq`: eine Zeile (`id` = 1), `n` = zuletzt vergebene Nummer.

#### `sync_conflict`
Liste „Bitte entscheiden“ nach einem Abgleich (`id`). `kind`: `grade` (Note auf beiden Geräten verschieden gesetzt), `changed_here_deleted_there`, `deleted_here_changed_there`, `orphan` (übergeordneter Eintrag dort gelöscht), `duplicate` (gleicher Eintrag mit anderer Kennung), `timetable` (Stundenplan ab demselben Tag verschieden eingelesen); `tbl` und `pk`: betroffene Zeile; `local` und `remote`: beide Fassungen als JSON, `local_hlc`, `remote_hlc`, `remote_origin`: ihre Versionen; `created`; `dismissed` (1 = erledigt).

#### `sync_pairing`
Kopplung mit einem anderen Gerät (`peer`, Anzeige `label`): gemeinsamer Schlüssel `key` (32 Byte), `created`. Seit Format 27 `confirmed` (`1` = die Lehrkraft hat hier bestätigt, dass auf beiden Geräten derselbe Prüfcode steht; `0` = noch nicht, dann wird nicht abgeglichen). Kopplungen aus älteren Formaten stehen nach dem Update auf `0` und werden einmal bestätigt.

#### `sync_pairing_pending`
Angefangene Kopplung (QR-Code), höchstens eine (`id` = 1): `secret` und `pair_secret` (Geheimnisse aus dem QR-Code), `label`, `created`.

#### `trash`
Papierkorb, nur auf diesem Gerät: gelöschte Leistungen (mit ihren Werten) und Gesprächsnotizen, 30 Tage wiederherstellbar. `id`, `kind` (`assessment`, `person_note`), `label` (Anzeige), `course`, `deleted_on`, `payload` (die gelöschten Zeilen als JSON: `[{"table": …, "rows": [{Spalte: Wert}]}]`). Einträge verschwinden nach 30 Tagen, beim endgültigen Löschen und mit der Löschfrist der Personen bzw. Lerngruppe.

#### `deletion_log`
Protokoll der Löschungen nach Löschfrist (`id`), ohne Personendaten: Datum (`done_on`) und Anzahl gelöschter Personen (`persons`), Lerngruppen (`courses`) und Schuljahre (`school_years`).

## Formatstände

`meta.schema_version` nennt den Stand. Neue Stände kommen nur hinzu, bestehende werden nie geändert (`core/nokus-core/src/store.rs`, `MIGRATIONS`). Eine neuere App liest ältere Sicherungen und bringt sie auf den aktuellen Stand.
