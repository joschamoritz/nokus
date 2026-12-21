// NoKuS Desktop – „Offen“ (20 Konzept/Offen.md) mit der Abschluss-Prüfliste
// (20 Konzept/Abschluss-Prüfliste.md). Abschnitte in fester Reihenfolge: Fristen · Wiedervorlage ·
// Halbjahresabschluss · Nachschreiben · Häkchen · Stunden ohne Eintrag · Kursbuch fehlt.
// Alles kommt aus dem Kern (open_overview / closing_check), hier wird nur angezeigt.
"use strict";

let openCountAt = 0;

/// Zahl neben „Offen“. „Offen“ steht immer da (wie am iPad): Dort liegt auch „Quartal oder
/// Halbjahr prüfen“. Gibt die Übersicht zurück.
/// `soft`: nur neu rechnen, wenn die letzte Rechnung über 30 s her ist (Sichtschutz gilt sofort).
async function refreshOpenCount(soft) {
  const btn = $("#openNav");
  if (!yearId() || !state.courses.length) {
    btn.classList.add("hidden");
    state.openOverview = null;
    return null;
  }
  if (soft && state.openOverview && Date.now() - openCountAt < 30000) {
    $("#openCount").textContent = state.privacy || !state.openOverview.open ? "" : String(state.openOverview.open);
    return state.openOverview;
  }
  try {
    openCountAt = Date.now();
    const o = await call("open_overview", { school_year_id: yearId(), today: isoToday() });
    state.openOverview = o;
    btn.classList.remove("hidden");
    // Sichtschutz verrät nichts: keine Anzahlen
    $("#openCount").textContent = state.privacy || !o.open ? "" : String(o.open);
    return o;
  } catch (e) {
    // Nie still „nichts offen“: Der Fehler erscheint unter „Offen“
    const o = { deadlines: [], follow_ups: [], checklists: [], quarters: [], closing: [], makeups: [], unrecorded: [], course_book: [],
      course_book_on: false, open: 1, errors: [`„Offen“ ließ sich nicht berechnen: ${e}`], setup_hints: [] };
    state.openOverview = o;
    btn.classList.remove("hidden");
    $("#openCount").textContent = state.privacy ? "" : "!";
    return o;
  }
}

function goOpen() {
  state.view = "open";
  state.lesson = null;
  render();
}

async function renderOpen() {
  $("#title").textContent = "Offen";
  if (state.privacy) {
    $("#view").replaceChildren(el("div", { class: "empty" }, el("p", {}, "Sichtschutz an – die offenen Punkte sind verborgen."),
      el("button", { class: "primary", onclick: () => setPrivacy(false) }, "Sichtschutz beenden")));
    return;
  }
  const o = await refreshOpenCount();
  const checkPeriod = el("button", { onclick: closingPeriodDialog }, "Quartal oder Halbjahr prüfen …");
  if (!o || !o.open) {
    $("#view").replaceChildren(el("div", { class: "empty" }, markSvg(56), el("p", {}, "Nichts offen."), o ? checkPeriod : null));
    return;
  }
  const again = () => render();
  // Fristen mit den erledigten (zum Zurücknehmen), solange eine offen ist
  const allDeadlines = o.deadlines.length ? await call("deadlines", { school_year_id: yearId(), today: isoToday() }) : [];
  $("#view").replaceChildren(el("div", { class: "list" },
    el("div", { class: "row end" }, checkPeriod),
    o.errors?.length ? [el("div", { class: "seclabel" }, "Nicht geprüft"),
      el("div", { class: "item" }, o.errors.map((m) => el("p", { class: "error" }, m)),
        el("p", { class: "muted small" }, "Die übrigen Abschnitte sind vollständig. Bitte melden, wenn das bleibt."))] : null,
    // Einrichtung, die noch fehlt (z. B. Sachsen 12: eigene Halbjahresgrenze)
    o.setup_hints?.length ? [el("div", { class: "seclabel" }, "Einrichten"),
      el("div", { class: "item" }, o.setup_hints.map((m) => el("p", {}, m)))] : null,
    allDeadlines.length ? [el("div", { class: "seclabel" }, "Fristen"), ...deadlineBlocks(allDeadlines, again)] : null,
    o.follow_ups.length ? [el("div", { class: "seclabel" }, "Wiedervorlage"), followUpBlock(o.follow_ups, again)] : null,
    o.quarters.length ? [el("div", { class: "seclabel" }, "Quartalsnoten"),
      ...o.quarters.map((c) => closingBlock(c, `${c.course_label} · ${periodLabel(c)}`))] : null,
    o.closing.length ? [el("div", { class: "seclabel" }, "Halbjahresabschluss"),
      ...o.closing.map((c) => closingBlock(c, `${c.course_label} · ${c.half}. Halbjahr`))] : null,
    o.makeups.length ? [el("div", { class: "seclabel" }, "Nachschreiben"), ...o.makeups.map(makeupBlock)] : null,
    o.checklists.length ? [el("div", { class: "seclabel" }, "Häkchen"), ...o.checklists.map((l) => checklistBlock(l, again))] : null,
    o.unrecorded.length ? [el("div", { class: "seclabel" }, "Stunden ohne Eintrag"),
      el("div", { class: "item" }, o.unrecorded.map((l) => lessonRow(l,
        el("button", { onclick: () => guarded(() => call("set_nothing_to_record", { lesson_id: l.lesson_id, on: true, today: isoToday() }), again) }, "Nichts einzutragen"))),
        el("p", { class: "muted small" }, "Stunden der letzten sieben Tage ohne Eindruck, Fehlen oder Vermerk. NoKuS speichert nur Abweichungen – war nichts Besonderes, hake die Stunde ab."))] : null,
    o.course_book.length ? [el("div", { class: "seclabel" }, "Kursbuch fehlt"),
      el("div", { class: "item" }, o.course_book.map((l) => lessonRow(l, [topicInput(l.lesson_id, "", again),
        el("button", { title: "Stunde ohne Thema abhaken, z. B. Klassenarbeit oder Vertretung", onclick: () => guarded(() => call("set_no_topic", { lesson_id: l.lesson_id, on: true, today: isoToday() }), again) }, "Leer lassen")])),
        el("p", { class: "muted small" }, "Stunden dieses Halbjahres ohne Thema. Themen aus deinen Stundenentwürfen werden beim Abgleich übernommen. „Leer lassen“ hakt eine Stunde ohne Thema ab."))] : null,
    el("p", { class: "note" }, "NoKuS prüft nur und setzt nichts selbst. Fehlende Quartalsnoten erscheinen zwei Wochen vor dem Quartalsende, der Halbjahresabschluss drei Wochen vor dem Notenschluss. Alles andere prüfst du jederzeit oben mit „Quartal oder Halbjahr prüfen“.")));
}

/// Beschriftung eines Vermerks wie `deadlines::vermerk_label` im Kern: RP Kl. 9/10 gesonderte
/// Mitteilung (§ 77 Abs. 1 Satz 2 ÜSchO), BW Hinweis in der Halbjahresinformation (§ 4 Abs. 2 NVO),
/// HE Kl. 10 Vermerk auf besonderem Blatt (§ 23 Abs. 4 VOGSV).
function vermerkLabel(i) {
  const n = i.norm ?? "";
  // MV: Information über die Leistungen zum 30.11./30.04. (§ 2 Abs. 2 LeistBewVO)
  if (i.kind === "rueckmeldung" && n.includes("LeistBewVO")) return "Information über die Leistungen";
  if (i.kind !== "vermerk") return null;
  if (n.includes("gesonderte Mitteilung")) return "Gesonderte Mitteilung prüfen";
  if (n.includes("besonderes Blatt")) return "Vermerk auf besonderem Blatt prüfen";
  if (n.includes("NVO")) return "Hinweis in der Halbjahresinformation prüfen";
  return null;
}

/// „N Tag(e)“ mit Einzahl.
const daysText = (n) => `${n} ${n === 1 ? "Tag" : "Tagen"}`;
/// Tage seit einem Datum (JJJJ-MM-TT), negativ = liegt in der Zukunft.
const daysSince = (iso) => Math.round((Date.parse(isoToday()) - Date.parse(iso)) / 86400000);

/// Dringlichkeit einer Frist als Pill (Text trägt die Bedeutung, Farbe nur leise dazu).
function deadlinePill(i) {
  if (i.done_on) return pill("erledigt", "pos");
  const d = i.days_left;
  if (d < 0) return pill(`seit ${daysText(-d)} überfällig`, "neg");
  const txt = d === 0 ? "heute fällig" : `noch ${d} ${d === 1 ? "Tag" : "Tage"}`;
  return pill(txt, d <= 14 ? "late" : "neutral");
}

/// Werte einer Frist: „Halbjahr 4− → jetzt 5“ (jetzt in neg), bei der Rückmeldung der Vorschlag.
function deadlineValues(i) {
  if (i.kind === "rueckmeldung") {
    return el("span", { class: "mono" }, `Vorschlag ≈ ${minus(i.current)}${/^\d+$/.test(i.current ?? "") ? " P" : ""}`);
  }
  return el("span", { class: "mono" },
    i.first_half ? [el("span", { class: "muted" }, "Halbjahr "), minus(i.first_half), el("span", { class: "ov-arrow", "aria-hidden": "true" }, "→")] : null,
    el("span", { class: "muted" }, "jetzt "), el("span", { class: "neg" }, minus(i.current)));
}

/// Fristen je Lerngruppe und Art; je Person Dringlichkeit, Werte, Zeitleiste und „erledigt“.
function deadlineBlocks(items, after) {
  const kind = { mahnung: "Mahnung", vermerk: "Zeugnisvermerk prüfen", rueckmeldung: "Quartalsrückmeldung" };
  const groups = new Map();
  for (const i of items) {
    const k = `${i.course_label}|${i.kind}`;
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(i);
  }
  return [...groups.values()].map((g) => {
    const first = g[0];
    const open = g.filter((i) => !i.done_on);
    return el("div", { class: "item" },
      el("div", { class: "ov-head" },
        el("span", {}, el("strong", {}, vermerkLabel(first) ?? kind[first.kind] ?? first.kind), el("span", { class: "muted" }, ` · ${first.course_label}`)),
        open.length === 0 ? pill("alle erledigt", "pos") : g.length > 1 ? pill(`${open.length} von ${g.length} offen`) : null),
      g.map((i) => {
        // Zeitleiste nur für offene, nicht überfällige Fristen in den letzten 28 Tagen
        const bar = !i.done_on && i.days_left >= 0 && i.days_left <= 28
          ? segBar([{ value: 28 - i.days_left, color: i.days_left <= 14 ? "var(--late)" : "var(--accent)" }, { value: i.days_left, color: "transparent" }], true) : null;
        return el("div", { class: `ov-dl${i.done_on ? " dim" : ""}` },
          el("div", { class: "ov-head" },
            el("strong", {}, `${i.last_name}, ${i.first_name}`),
            deadlinePill(i)),
          el("div", { class: "ov-head small" }, deadlineValues(i), el("span", { class: "muted mono" }, `Frist ${dateDe(i.deadline).slice(0, 6)}`)),
          bar,
          el("div", { class: "row end" },
            i.done_on
              ? el("button", { class: "ghost", onclick: () => guarded(() => call("remove_warning", { course_id: i.course_id, person_id: i.person_id, half: i.half, kind: i.kind }), after) }, `erledigt ${dateDe(i.done_on)} – zurücknehmen`)
              : el("button", { onclick: () => guarded(() => call("record_warning", { course_id: i.course_id, person_id: i.person_id, half: i.half, kind: i.kind, done_on: isoToday() }), after) }, "erledigt")));
      }),
      el("div", { class: "muted small" }, `${first.norm} · NoKuS vermerkt nur, dass du gehandelt hast – den Brief schreibst du selbst.`));
  });
}

/// Fällige Wiedervorlagen aus Gesprächsnotizen: Notiz lesen, Profil öffnen, erledigt.
function followUpBlock(items, after) {
  return el("div", { class: "item" },
    items.map((f) => el("div", { class: "row person followup" },
      el("span", {},
        el("strong", {}, `${f.last_name}, ${f.first_name}`),
        el("span", { class: "muted small" }, ` · ${f.course_label} · Notiz vom ${dateDe(f.date)}${f.follow_up < isoToday() ? ` · fällig seit ${dateDe(f.follow_up)}` : ""}`),
        el("div", { class: "small" }, f.text)),
      el("span", { class: "row", style: "margin-top: 0" },
        // Profil nur für Lerngruppen des gewählten Schuljahres (sonst steht die Notiz im alten Jahr)
        state.courses.some((c) => c.id === f.course_id)
          ? el("button", { class: "ghost", onclick: async () => { await openCourse(f.course_id, state.half || 1, "book"); openProfile(f.person_id); } }, "Profil")
          : null,
        el("button", { onclick: () => guarded(() => call("set_note_follow_up", { note_id: f.note_id, day: null }), after) }, "erledigt")))),
    el("p", { class: "muted small" }, "Gesprächsnotizen mit Wiedervorlage. „erledigt“ nimmt nur die Wiedervorlage weg, die Notiz bleibt im Profil."));
}

/// Häkchen-Liste nach ihrer Frist: wer fehlt, direkt abhaken.
function checklistBlock(l, after) {
  const late = daysSince(l.due);
  const n = l.missing.length;
  return el("div", { class: "item" },
    el("div", { class: "ov-head" },
      el("span", {}, el("strong", {}, l.label), el("span", { class: "muted" }, ` · ${l.course_label} · Frist ${dateDe(l.due)}`)),
      el("span", { class: "ov-pills" },
        late > 0 ? pill(`seit ${daysText(late)} überfällig`, "neg") : pill("heute fällig", "late"),
        pill(`${n} ${n === 1 ? "fehlt" : "fehlen"}`))),
    l.missing.map((p) => el("div", { class: "row person" },
      el("span", {}, `${p.last_name}, ${p.first_name}`),
      el("button", { onclick: () => guarded(() => call("set_check", { checklist_id: l.checklist_id, person_id: p.person_id, on: true, today: isoToday() }), after) }, "abhaken"))),
    el("div", { class: "muted small" }, "Häkchen-Liste der Lerngruppe (Kurs → Mehr → Häkchen-Listen). Ohne Frist erscheint eine Liste hier nicht."));
}

/// Eine Leistung mit offenem Nachschreiben.
function makeupBlock(m) {
  return el("div", { class: "item" },
    el("div", { class: "ov-head" },
      el("span", {}, el("strong", {}, m.assessment_label), el("span", { class: "muted" }, ` · ${m.course_label} · ${dateDe(m.date)}`)),
      pill(`${m.persons.length} offen`)),
    el("div", { class: "row person" },
      el("span", { class: "ov-chips" }, m.persons.map((p) => el("span", { class: "ov-chip" }, `${p.last_name}, ${p.first_name}`))),
      el("button", { class: "ghost", onclick: () => openCourse(m.course_id, m.half, "book") }, "Öffnen")));
}

/// Zeile einer Stunde: Datum, Stunden, Lerngruppe, rechts ein Bedienelement.
function lessonRow(l, control) {
  const d = parseIso(l.date);
  return el("div", { class: "row person" },
    el("span", {}, subjectDot(l.course_label), l.course_label,
      el("span", { class: "muted small" }, ` · ${WEEKDAYS_LONG[d.getDay()].slice(0, 2)} ${dateDe(l.date).slice(0, 6)} · ${periodsLabel(l.periods)} Std.`)),
    el("span", { class: "row" },
      el("button", { class: "ghost", onclick: () => openLesson(l) }, "Öffnen"),
      control));
}

/// Eingabefeld für das Thema (Kursbuch); Enter oder Verlassen sichert.
function topicInput(lessonId, value, after) {
  const inp = el("input", { type: "text", placeholder: "Thema", value: value ?? "", style: "width: 260px" });
  let saved = value ?? "";
  const save = () => {
    if (inp.value.trim() === saved.trim()) return;
    saved = inp.value;
    guarded(() => call("set_topic", { lesson_id: lessonId, topic: inp.value }), after);
  };
  inp.addEventListener("change", save);
  inp.addEventListener("keydown", (e) => { if (e.key === "Enter") inp.blur(); });
  return inp;
}

function openLesson(l) {
  state.view = "today";
  state.mode = "day";
  state.day = l.date;
  state.lesson = l.lesson_id;
  render();
}

/// Lerngruppe im Halbjahr öffnen, Reiter wählen.
async function openCourse(courseId, half, tab, part = 0) {
  if ($("#dlg").open) $("#dlg").close();
  const course = state.courses.find((x) => x.id === courseId);
  if (!course) return;
  state.course = course;
  state.view = "course";
  state.lesson = null;
  state.half = half;
  state.part = part;
  state.tab = tab;
  $("#halfSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", Number(x.dataset.half) === state.half));
  $("#partSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", Number(x.dataset.part) === state.part));
  await render();
}

/// „Mehr … → Abschluss prüfen …“ im Notenbuch: Prüfliste dieser Lerngruppe, jederzeit.
async function closingDialog() {
  const c = await guarded(() => call("closing_check", { course_id: state.course.id, half: state.half, today: isoToday() }));
  if (!c) return;
  openDialog(el("h3", {}, `Abschluss prüfen · ${c.course_label}, ${c.half}. Halbjahr`),
    closingBlock(c, null),
    el("div", { class: "row" }, el("button", { class: "primary", onclick: () => $("#dlg").close() }, "Fertig")));
}

/// „Offen“ → „Quartal oder Halbjahr prüfen …“: Prüfliste aller Lerngruppen, jederzeit.
async function closingPeriodDialog() {
  const periods = await call("school_periods", { school_year_id: yearId() }).catch(() => null);
  // [Titel, Halbjahr, Teil]; das 2. Quartal steckt im Halbjahr
  const all = [["Ende 1. Quartal", 1, 1], ["Ende 1. Halbjahr", 1, 0], ["Ende 3. Quartal", 2, 1], ["Ende Schuljahr", 2, 0]];
  // Vorgabe: der nächste Abschluss; ein Quartal bleibt es noch zwei Wochen nach seinem Ende
  const recent = (iso) => iso && daysSince(iso) <= 14;
  const start = recent(periods?.q1_end) ? 0 : !periods || isoToday() <= periods.half1_end ? 1 : recent(periods.q3_end) ? 2 : 3;
  const pick = el("select", { "aria-label": "Zeitraum" }, all.map(([t], i) => el("option", { value: String(i) }, t)));
  pick.value = String(start);
  const body = el("div", {});
  const load = async () => {
    const [, half, part] = all[Number(pick.value)];
    try {
      const list = await call("closing_for", { school_year_id: yearId(), half, part, today: isoToday() });
      const done = list.filter((c) => !c.items.length);
      body.replaceChildren(
        ...list.filter((c) => c.items.length).map((c) => closingBlock(c, `${c.course_label} · ${periodLabel(c)}`)),
        ...(done.length ? [el("p", { class: "small" }, `Nichts offen: ${done.map((c) => c.course_label).join(", ")}`)] : []));
    } catch (e) {
      body.replaceChildren(el("p", { class: "error" }, String(e)));
    }
  };
  pick.addEventListener("change", load);
  openDialog(el("h3", {}, "Was ist noch offen?"),
    el("label", {}, "Zeitraum", pick),
    el("p", { class: "muted small" }, "Im Quartal: Quartalsnoten der Oberstufe, fehlende Werte, Nachschreiben, Fehlstunden, wenige Eindrücke. Im Halbjahr und am Schuljahresende dazu Noten, Teilnoten, Vermerke und Jahresnote. NoKuS setzt nichts selbst."),
    body,
    el("div", { class: "row" }, el("button", { class: "primary", onclick: () => $("#dlg").close() }, "Fertig")));
  await load();
}

function periodLabel(c) {
  return c.part ? `${(c.half - 1) * 2 + c.part}. Quartal` : `${c.half}. Halbjahr`;
}

function closeLabel(c) {
  if (c.part) return `Quartalsende ${dateDe(c.grade_close)}`;
  return `Notenschluss ${dateDe(c.grade_close)}${c.grade_close_set ? "" : " (14 Tage vor Halbjahresende)"}`;
}

/// Eine Lerngruppe: „muss“-Punkte, darunter „prüfen“-Punkte zum Abhaken.
function closingBlock(c, title) {
  const must = c.items.filter((i) => !i.is_check);
  const check = c.items.filter((i) => i.is_check);
  const who = (i) => (i.person_id ? `${i.last_name}, ${i.first_name}` : "Lerngruppe");
  const row = (i) => el("div", { class: `row person${i.seen ? " dim" : ""}` },
    el("span", {}, who(i), el("span", { class: "muted small" }, ` · ${minus(i.detail)}`)),
    // Haken gelten für das Halbjahr; im Quartal ist es nur ein Hinweis
    i.is_check && c.part ? null : i.is_check
      ? el("label", { class: "check" }, (() => {
        const box = el("input", { type: "checkbox" });
        box.checked = i.seen;
        box.addEventListener("change", () => guarded(
          () => call("set_closing_seen", { course_id: c.course_id, half: c.half, person_id: i.person_id, kind: i.kind, seen: box.checked, today: isoToday() }),
          () => refreshOpenCount()));
        return box;
      })(), " gesehen")
      : el("button", { class: "ghost", onclick: () => closingGo(c, i) }, "Öffnen"));
  // Je Art eine aufklappbare Gruppe mit Anzahl; offen, solange darin etwas offen ist
  const groups = (list) => {
    const byKind = new Map();
    for (const i of list) {
      if (!byKind.has(i.kind)) byKind.set(i.kind, []);
      byKind.get(i.kind).push(i);
    }
    return [...byKind.entries()].map(([kind, g]) => {
      const open = g.filter((i) => !i.is_check || !i.seen).length;
      const d = el("details", { class: "ov-group" },
        el("summary", {}, el("span", {}, CLOSING_KIND[kind] ?? kind),
          open ? pill(String(open), g[0].is_check ? "neutral" : "late") : pill("erledigt", "pos")),
        g.map(row));
      d.open = open > 0;
      return d;
    });
  };
  const total = c.items.length;
  return el("div", { class: "item" },
    el("div", { class: "ov-head" }, el("strong", {}, title ?? closeLabel(c)),
      c.open ? pill(`${c.open} offen`, "late") : pill("alles erledigt", "pos")),
    title ? el("div", { class: "muted small" }, closeLabel(c)) : null,
    total && !c.part ? progress(total - c.open, total) : null,
    must.length ? groups(must) : el("p", { class: "small" }, c.part ? "Keine Lücken in diesem Quartal." : "Alles, was das Zeugnis braucht, ist erledigt."),
    check.length ? [el("div", { class: "seclabel" }, "Prüfen"), ...groups(check)] : null);
}

/// Arten der Abschluss-Prüfliste (`ClosingKind` im Kern) als Gruppentitel.
const CLOSING_KIND = {
  grade_missing: "Note fehlt",
  makeup_pending: "Nachschreiben offen",
  score_missing: "Wert fehlt",
  vermerk: "Zeugnisvermerk offen",
  absence_open: "Fehlstunden offen",
  noten42_not_filled: "Noten42 nicht gefüllt",
  noten42_changed: "Noten42 nach dem Füllen geändert",
  year_grade_missing: "Jahresnote fehlt",
  part_missing: "Teilnote fehlt",
  few_impressions: "Wenige Eindrücke",
  deviation: "Weicht vom Vorschlag ab",
  changed_after_close: "Nach dem Notenschluss geändert",
};

/// Führt zur Stelle, an der der Punkt erledigt wird.
async function closingGo(c, i) {
  if ($("#dlg").open) $("#dlg").close();
  if (i.kind === "vermerk") return goOpen(); // Fristen stehen unter „Offen“
  await openCourse(c.course_id, c.half, i.kind === "absence_open" ? "absences" : i.kind === "year_grade_missing" ? "year" : "book", c.part ?? 0);
  if (i.kind === "noten42_not_filled" || i.kind === "noten42_changed") noten42FillDialog();
}
