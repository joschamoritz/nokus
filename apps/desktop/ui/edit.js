// NoKuS Desktop – Bearbeiten am PC (Sync.md, S6b): Einrichtung, Unterrichtstag, Fehlzeiten,
// Fristen, Gewichte, Zeiträume. Alle Anwendungsfälle laufen über `call` – dieselbe Logik wie am iPad.
"use strict";

const call = (name, args = {}) => invoke("call", { name, args });
const WEEKDAYS = ["Mo", "Di", "Mi", "Do", "Fr", "Sa", "So"];
const KIND_DE = { holiday: "Ferien", public_holiday: "Feiertag", movable_day: "beweglicher Ferientag", pedagogical_day: "pädagogischer Tag", event: "Termin" };
const yearId = () => state.overview?.school_year_id;

function section(title, ...children) {
  return el("div", { class: "item" }, el("div", { class: "h" }, title), ...children);
}

async function guarded(fn, after) {
  try {
    const r = await fn();
    if (after) await after(r);
    return r;
  } catch (e) {
    showError("#error", e);
    return null;
  }
}

// ------------------------------------------------------------ Einrichtung (Unterseiten der Einstellungen)

/// Schuljahr anlegen. Mit `next` (Vorschlag aus dem bisherigen Jahr) als Schuljahreswechsel:
/// Das neue Jahr wird danach geöffnet, weiter geht es mit „Lerngruppen und Namen“ (Fortführen).
function yearForm(next = null) {
  const now = new Date();
  const y0 = now.getMonth() >= 6 ? now.getFullYear() : now.getFullYear() - 1;
  // Auswahl statt freier Eingabe: laufendes bzw. nächstes Schuljahr und die folgenden
  const label = el("select", { required: true });
  let options = [];
  const optionNote = el("p", { class: "muted small" });
  const start = el("input", { type: "date", value: next?.start ?? `${y0}-08-01`, required: true });
  const end = el("input", { type: "date", value: next?.end ?? `${y0 + 1}-07-31`, required: true });
  const second = el("input", { type: "date", value: next?.second_half_start ?? `${y0 + 1}-02-01`, required: true });
  const land = landSelect(next?.land ?? "NW");
  const last = (state.overview?.school_years ?? []).at(-1);
  // Schultage aus den Sommerferien des gewählten Landes vorbelegen
  const applyOption = () => {
    const s = options.find((o) => o.label === label.value);
    if (!s) return;
    start.value = s.start;
    end.value = s.end;
    second.value = s.second_half_start;
    optionNote.textContent = s.holidays_known
      ? "Erster und letzter Schultag kommen aus dem Ferienplan des Landes; Ferien und Feiertage trägt NoKuS beim Anlegen ein."
      : "Für dieses Schuljahr sind keine Ferien hinterlegt. Prüf den ersten und letzten Schultag und trag die Ferien danach selbst ein.";
  };
  const suggest = async () => {
    const list = await call("school_year_options", { land: land.value, today: isoToday() }).catch((e) => { showError("#error", e); return null; });
    if (!list) return;
    const chosen = label.value;
    options = list;
    label.replaceChildren(...list.map((o) => el("option", { value: o.label }, o.label)));
    label.value = list.some((o) => o.label === chosen) ? chosen : list[0]?.label ?? "";
    applyOption();
  };
  land.addEventListener("change", suggest);
  label.addEventListener("change", applyOption);
  suggest();
  const form = el("form", {},
    el("label", {}, "Bundesland", land),
    el("label", {}, "Schuljahr", label),
    optionNote,
    el("label", {}, "Beginn", start),
    el("label", {}, "Ende", end),
    el("label", {}, "Beginn 2. Halbjahr", second),
    el("button", { type: "submit", class: "primary" }, "Schuljahr anlegen"));
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    if (next && last && start.value <= last.end) {
      showError("#error", `Das neue Schuljahr muss nach dem letzten Tag von ${last.label} beginnen.`);
      return;
    }
    guarded(async () => {
      const sy = await call("create_school_year", { label: label.value, start: start.value, end: end.value, second_half_start: second.value, land: land.value });
      const c = await call("load_official_calendar", { school_year_id: sy.id });
      if (next) apply(await invoke("select_school_year", { id: sy.id }));
      toast(land.value === "XX" ? "Schuljahr ohne Bundesland angelegt. Ferien und Feiertage trägst du unter „Ferien und freie Tage“ selbst ein." : c.holidays_available ? `Schuljahr angelegt: ${c.holidays} Ferienabschnitte, ${c.public_holidays} Feiertage.` : `Schuljahr angelegt, ${c.public_holidays} Feiertage. Ferien für dieses Jahr sind nicht hinterlegt.`);
    }, async () => {
      await refresh();
      // Schuljahreswechsel: gleich zum Fortführen der Lerngruppen
      if (next) state.settingsPage = "courses";
      render();
    });
  });
  if (next) {
    return section("Neues Schuljahr",
      el("p", { class: "small" }, `Wähl das neue Schuljahr aus. Das alte Schuljahr bleibt mit allen Einträgen erhalten und lässt sich unter „Schuljahr“ wieder öffnen, bis seine Löschfrist erreicht ist. Danach führst du unter „Lerngruppen und Namen“ die Lerngruppen fort und liest den Stundenplan ein.`),
      form);
  }
  return section("Schuljahr anlegen",
    el("p", { class: "small" }, "Am einfachsten koppelst du den PC mit dem iPad und holst die Einrichtung von dort. Hier legst du ein Schuljahr neu an, wenn du am PC beginnst."),
    form);
}

/// Schuljahr wählen: laufendes, abgeschlossene zum Nachsehen, kommende zum Vorbereiten.
function yearGroup() {
  const o = state.overview;
  const today = isoToday();
  const name = (y) => `${y.label} · ${y.id === o.running_year_id ? "laufend" : y.end < today ? "abgeschlossen" : "kommend"}`;
  const pick = el("select", { "aria-label": "Geöffnetes Schuljahr" },
    ...[...o.school_years].reverse().map((y) => el("option", { value: y.id, selected: y.id === o.school_year_id }, name(y))));
  pick.addEventListener("change", () => guarded(async () => {
    apply(await invoke("select_school_year", { id: pick.value }));
    render();
  }));
  const other = o.school_year_id && o.school_year_id !== o.running_year_id;
  return el("div", { class: "setgroup" }, el("h4", {}, "Schuljahr"),
    el("label", { class: "setrow" }, el("span", {}, "Geöffnet"), pick),
    o.demo ? null : settingsRow("Neues Schuljahr …", "", "newyear"),
    other ? el("p", { class: "muted small" }, "Du siehst nicht das laufende Schuljahr. Einträge hier gehören zu diesem Jahr.") : null);
}

/// Halbjahre und Quartale – schulweit (`course` = null) oder für eine Lerngruppe.
async function periodsBlock(course) {
  const p = course ? await call("periods", { course_id: course.id }) : await call("school_periods", { school_year_id: yearId() });
  const scope = { school_year_id: yearId(), course_id: course ? course.id : null };
  const close1 = await call("grade_close_entry", { ...scope, half: 1 });
  const close2 = await call("grade_close_entry", { ...scope, half: 2 });
  // Schulweit: Lerngruppen, die eine eigene Grenze brauchen (z. B. Sachsen 12)
  const hints = course ? [] : await call("period_hints", { school_year_id: yearId() });
  const f = {};
  const inp = (k, v) => (f[k] = el("input", { type: "date", value: v ?? "" }));
  // kleine Zeitleiste über den Feldern, läuft beim Ändern der Daten mit (nur Anzeige)
  const tl = el("div", {});
  const drawTl = () => tl.replaceChildren(periodsTimeline(Object.fromEntries(Object.entries(f).map(([k, x]) => [k, x.value]))) ?? "");
  const form = el("form", {},
    ...hints.map((h) => el("p", { class: "note" }, h)),
    tl,
    el("div", { class: "grid2" },
      el("label", {}, "1. Halbjahr von", inp("h1s", p.half1_start)), el("label", {}, "bis", inp("h1e", p.half1_end)),
      el("label", {}, "2. Halbjahr von", inp("h2s", p.half2_start)), el("label", {}, "bis", inp("h2e", p.half2_end)),
      el("label", {}, "Ende 1. Quartal (optional)", inp("q1", p.q1_end)), el("label", {}, "Ende 3. Quartal (optional)", inp("q3", p.q3_end)),
      el("label", {}, "Notenschluss 1. Halbjahr (optional)", inp("c1", close1)), el("label", {}, "Notenschluss 2. Halbjahr (optional)", inp("c2", close2))),
    el("p", { class: "muted small" }, "Notenschluss: letzter Tag der Noteneingabe vor der Zeugniskonferenz. Ohne Eintrag gilt das Halbjahresende minus 14 Tage. Drei Wochen vorher erscheint die Abschluss-Prüfliste unter „Offen“."),
    el("div", { class: "row" },
      el("button", { type: "submit", class: "primary" }, "Speichern"),
      course && p.course_specific && el("button", { type: "button", onclick: () => guarded(() => call("clear_course_periods", { course_id: course.id }), () => { $("#dlg").close(); render(); }) }, "Wieder wie die Schule")));
  drawTl();
  form.addEventListener("input", drawTl);
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    guarded(async () => {
      await call("set_periods", {
        ...scope,
        half1_start: f.h1s.value, half1_end: f.h1e.value, half2_start: f.h2s.value, half2_end: f.h2e.value,
        q1_end: f.q1.value || null, q3_end: f.q3.value || null,
      });
      await call("set_grade_close", { ...scope, half: 1, date_value: f.c1.value || null });
      await call("set_grade_close", { ...scope, half: 2, date_value: f.c2.value || null });
    }, () => { toast("Zeiträume gespeichert."); if (course) $("#dlg").close(); render(); });
  });
  return section(course ? `Zeiträume · ${course.label}${p.course_specific ? "" : " (wie die Schule)"}` : "Halbjahre und Quartale", form);
}

/// Zeitleiste der Zeiträume (13.12.2026): Balken 1./2. Halbjahr in Abstufungen von --accent,
/// Striche für Quartals- und Halbjahresende (obere Zeile) und Notenschluss (untere Zeile).
/// v = { h1s, h1e, h2s, h2e, q1, q3, c1, c2 } als JJJJ-MM-TT; ohne Anfang/Ende nichts.
function periodsTimeline(v) {
  const t0 = Date.parse(v.h1s), t1 = Date.parse(v.h2e);
  if (!(t1 > t0)) return null;
  const mid = Date.parse(v.h2s);
  const split = mid > t0 && mid < t1 ? mid : (Date.parse(v.h1e) > t0 && Date.parse(v.h1e) < t1 ? Date.parse(v.h1e) : null);
  const bar = split
    ? segBar([{ value: split - t0, tone: 0.42, label: "1. Halbjahr" }, { value: t1 - split, tone: 1, label: "2. Halbjahr" }])
    : segBar([{ value: 1, tone: 0.42, label: "Schuljahr" }]);
  const pos = (iso) => { const t = Date.parse(iso); return t >= t0 && t <= t1 ? (t - t0) / (t1 - t0) * 100 : null; };
  const marks = [
    [v.q1, "Ende Q1", 0], [v.h1e, "Ende 1. Hj.", 0], [v.q3, "Ende Q3", 0],
    [v.c1, "Notenschluss", 1], [v.c2, "Notenschluss", 1],
  ];
  const ticks = [];
  for (const [iso, label, rowNo] of marks) {
    const p = iso ? pos(iso) : null;
    if (p === null) continue;
    const align = p < 8 ? "start" : p > 92 ? "end" : "mid";
    ticks.push(el("span", { class: `ov-tick${rowNo ? " low" : ""}`, style: `left:${p}%` }),
      el("span", { class: `ov-tlabel r${rowNo} ${align}`, style: `left:${p}%`, title: dateDe(iso) }, label));
  }
  return el("div", { class: "ov-periods" },
    el("div", { class: "ov-tl" }, bar, ...ticks),
    el("div", { class: "ov-cap mono" }, el("span", {}, dateDe(v.h1s)), el("span", {}, dateDe(v.h2e))));
}

async function calendarBlock(y) {
  const entries = await call("calendar_entries", { school_year_id: y });
  const sugg = await call("movable_day_suggestions", { school_year_id: y });
  const day = el("input", { type: "date", required: true });
  const label = el("input", { placeholder: "z. B. Kollegiumstag", required: true });
  const ped = el("input", { type: "checkbox" });
  const form = el("form", { class: "row" }, day, label, el("label", { class: "check" }, ped, " pädagogischer Tag"),
    el("button", { type: "submit" }, "Freien Tag eintragen"));
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    guarded(() => call("add_free_day", { school_year_id: y, day: day.value, label: label.value, pedagogical: ped.checked }), render);
  });
  // Ferien und Feiertage von Hand (ohne Bundesland oder wenn die Ferienordnung fehlt)
  const rs = el("input", { type: "date", required: true });
  const re = el("input", { type: "date", required: true });
  const rl = el("input", { placeholder: "z. B. Herbstferien" });
  const rp = el("input", { type: "checkbox" });
  const range = el("form", { class: "row" }, rs, re, rl, el("label", { class: "check" }, rp, " Feiertag"),
    el("button", { type: "submit" }, "Ferien/Feiertag eintragen"));
  range.addEventListener("submit", (ev) => {
    ev.preventDefault();
    guarded(() => call("add_holiday_range", { school_year_id: y, start: rs.value, end: re.value || rs.value, label: rl.value, public_holiday: rp.checked }), render);
  });
  // Zeitraum für einzelne Lerngruppen sperren (Fahrt, Praktikum, Exkursion) – wie am iPad
  const es = el("input", { type: "date", required: true });
  const ee = el("input", { type: "date", required: true });
  const el_ = el("input", { placeholder: "z. B. Klassenfahrt, Praktikum" });
  const picks = (state.courses ?? []).map((c) => ({ c, box: el("input", { type: "checkbox" }) }));
  const block = el("form", {},
    el("div", { class: "row" }, es, ee, el_),
    el("div", { class: "row" }, picks.map(({ c, box }) => el("label", { class: "check" }, box, ` ${c.label}`))),
    el("button", { type: "submit" }, "Zeitraum für diese Lerngruppen sperren"));
  block.addEventListener("submit", (ev) => {
    ev.preventDefault();
    const ids = picks.filter((p) => p.box.checked).map((p) => p.c.id);
    if (!ids.length) return toast("Mindestens eine Lerngruppe wählen.");
    guarded(() => call("add_course_event", { school_year_id: y, course_ids: ids, start: es.value, end: ee.value || es.value, label: el_.value.trim() || "Ereignis" }),
      () => { toast("Gesperrt: Die Stunden in diesem Zeitraum entfallen."); render(); });
  });
  return section("Ferien und freie Tage",
    el("table", { class: "plain" }, el("tbody", {}, entries.map((e) => el("tr", {},
      el("td", {}, e.start === e.end ? dateDe(e.start) : `${dateDe(e.start)} – ${dateDe(e.end)}`),
      el("td", {}, e.label), el("td", { class: "muted small" }, KIND_DE[e.kind] ?? e.kind),
      el("td", {}, el("button", { class: "ghost", onclick: () => guarded(() => call("remove_calendar_entry", { school_year_id: y, entry_id: e.id }), render) }, "Entfernen")))))),
    sugg.length ? el("p", { class: "small" }, "Vorschläge für bewegliche Ferientage: ",
      sugg.map((s) => el("button", { onclick: () => guarded(() => call("add_free_day", { school_year_id: y, day: s.day, label: s.label, pedagogical: false }), render) }, `${dateDe(s.day)} ${s.label}`))) : null,
    form,
    range,
    el("h4", {}, "Zeitraum für einzelne Lerngruppen sperren"),
    el("p", { class: "muted small" }, "Fahrt, Praktikum, Exkursion: Die Stunden der gewählten Lerngruppen entfallen in diesem Zeitraum."),
    block,
    el("button", { onclick: () => guarded(() => call("load_official_calendar", { school_year_id: y }), (c) => { toast(`${c.holidays} Ferienabschnitte, ${c.public_holidays} Feiertage geladen.`); render(); }) }, "Ferien und Feiertage neu laden"));
}

/// Eigener Notenschlüssel für Leistungen in Prozent (je Zeile „ab Prozent Note“).
async function gradingKeyBlock() {
  const sy = (await call("school_years").catch(() => [])).find((x) => x.id === yearId());
  const k = await call("grading_key", { land: sy?.land ?? "NW" });
  const area = el("textarea", { rows: 18, style: "font-variant-numeric: tabular-nums; width: 14em" });
  area.value = k.text;
  // Band und Tabelle laufen beim Tippen mit (nur Anzeige, gespeichert wird erst mit dem Knopf)
  // Stufen liest der Kern (`grading_key_steps`), der JS-Parser nur als Ersatz; späte Antworten verwerfen
  const view = el("div", { class: "ov-keyside" });
  let seq = 0;
  const drawKey = async () => {
    const n = ++seq;
    const steps = await keyStepsOf(area.value);
    if (n === seq) view.replaceChildren(gradingKeyView(steps));
  };
  area.addEventListener("input", drawKey);
  drawKey();
  return section(k.custom ? "Eigener Schlüssel" : `Vorgabe: ${k.label}`,
    el("p", { class: "small" }, "Je Zeile die Prozentzahl, ab der eine Note gilt, und die Note, z. B. „45 4−“. Von oben nach unten absteigend, die letzte Zeile beginnt bei 0. Der Schlüssel gilt für alle Leistungen in Prozent der Sek I, auch bereits eingetragene, und wird mit dem iPad abgeglichen. Oberstufenkurse (EF, Q1, Q2) rechnen immer mit dem Abiturschlüssel: 5 Punkte ab 45 %, 4 ab 40 %, 15 ab 95 %."),
    el("div", { class: "ov-keyedit" }, area, view),
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: () => guarded(() => call("set_grading_key", { text: area.value }), () => { toast("Notenschlüssel gespeichert."); render(); }) }, "Als eigenen Schlüssel speichern"),
      k.custom ? el("button", { class: "ghost", onclick: () => guarded(() => call("set_grading_key", { text: null }), () => { toast("Vorgabe wiederhergestellt."); render(); }) }, "Vorgabe wiederherstellen") : null));
}

/// Auswahl des Bundeslandes; Länder ohne geprüfte Rechtsregeln sind gekennzeichnet.
function landSelect(value) {
  const s = el("select", {}, (state.laender ?? []).map((l) => el("option", { value: l.code }, l.legal_checked || l.code === "XX" ? l.name : `${l.name} (Fristen noch nicht geprüft)`)));
  s.value = value === "NRW" ? "NW" : value;
  return s;
}

/// Hinweis zum Stand eines Landes: Ferienjahre, Rechtsregeln.
function landNote(code) {
  const l = (state.laender ?? []).find((x) => x.code === (code === "NRW" ? "NW" : code));
  if (!l) return "";
  if (l.code === "XX") return "NoKuS gibt nichts vor: keine Ferien, keine Feiertage, keine Fristen und keine Rechtstexte. Ferien und Feiertage trägst du unter „Ferien und freie Tage“ selbst ein oder liest eine .ics-Datei ein; die Gewichtungen sind frei. Welche Regeln gelten, klärst du mit deiner Schulleitung.";
  const ferien = l.holiday_years.length ? `Ferien hinterlegt für ${l.holiday_years.join(", ")}.` : "Für dieses Land sind noch keine Ferien hinterlegt – Ferien als .ics-Datei einlesen oder von Hand eintragen.";
  const recht = l.legal_checked ? "Fristen und Rechtsgrundlagen sind geprüft hinterlegt." : "Fristen (Mahnung, Zeugnisvermerk) und Rechtsgrundlagen sind für dieses Land noch nicht geprüft; NoKuS zeigt dafür keine Fristen an.";
  return `Gesetzliche Feiertage rechnet NoKuS selbst. ${ferien} ${recht}`;
}

async function coursesBlock(y) {
  const courses = await call("courses", { school_year_id: y });
  courses.sort((a, b) => (sortKey(a.label) < sortKey(b.label) ? -1 : 1));
  return section("Lerngruppen und Namen",
    courses.length ? el("div", { class: "row" }, courses.map((c) => el("button", { onclick: () => membersDialog(c) }, c.label))) : el("p", { class: "small" }, "Lerngruppen entstehen mit dem Stundenplan."),
    el("p", { class: "muted small" }, "Lerngruppe anklicken: Namen einfügen, umbenennen, Austritt eintragen."),
    await continuationBlock(y));
}

/// Lerngruppen des Vorjahres fortführen (9b → 10b): Personen und Dauerkürzel wandern mit.
async function continuationBlock(y) {
  const cands = await call("continuation_candidates", { school_year_id: y }).catch(() => []);
  if (!cands.length) return null;
  const sy = (await call("school_years")).find((x) => x.id === y);
  const rows = cands.map((c) => {
    const name = el("input", { value: c.continued_to || c.suggestion, style: "margin: 0" });
    const take = el("input", { type: "checkbox" });
    take.checked = false; // nichts vorauswählen: Fortführen nimmt die Personen mit und verlängert ihre Löschfrist
    return { c, name, take, row: el("tr", {},
      el("td", {}, take),
      el("td", {}, c.label, el("div", { class: "muted small" }, `${c.members} Personen`)),
      el("td", {}, "→"),
      el("td", {}, name),
      el("td", { class: "muted small" }, c.continued_to ? "schon fortgeführt" : "")) };
  });
  const btn = el("button", { class: "primary", onclick: async () => {
    const chosen = rows.filter((r) => r.take.checked);
    if (!chosen.length) return;
    let n = 0;
    for (const r of chosen) {
      const res = await guarded(() => call("continue_course", { course_id: r.c.course_id, school_year_id: y, label: r.name.value, valid_from: sy?.start ?? isoToday() }));
      if (!res) return;
      n += res.added;
    }
    toast(`${chosen.length} Lerngruppen fortgeführt, ${n} Personen übernommen.`);
    await refresh();
    render();
  } }, "Ausgewählte fortführen");
  return el("div", {},
    el("h4", {}, `Aus dem Schuljahr ${cands[0].school_year_label} fortführen`),
    el("table", { class: "plain" }, el("tbody", {}, rows.map((r) => r.row))),
    el("div", { class: "row" }, btn),
    el("p", { class: "muted small" }, "Übernommen werden Fach, Notenskala, das Kürzel-Präfix und alle Personen, die am Ende des Schuljahres dabei waren – mit ihren Dauerkürzeln. Noten, Stunden und Fehlzeiten bleiben im alten Schuljahr. Heißt die Lerngruppe schon so (z. B. aus dem Stundenplan), werden die Personen dort ergänzt. Wer neu dazukommt oder gegangen ist, trägst du danach unter der Lerngruppe ein."));
}

function sortKey(label) {
  const f = label.split(" ")[0].toUpperCase();
  if (f === "EF") return "1" + label; if (f === "Q1") return "2" + label; if (f === "Q2") return "3" + label;
  const n = parseInt(f, 10);
  return isNaN(n) ? "4" + label : "0" + String(n).padStart(2, "0") + label;
}

// Lerngruppe umbenennen; löschen nur, solange nichts eingetragen ist
function courseActions(c, errP) {
  return el("div", { class: "row" },
    el("button", { class: "ghost", onclick: async () => {
      const label = prompt("Neuer Name der Lerngruppe:", c.label);
      if (!label || label.trim() === c.label) return;
      // B8: Stufe und Notenschlüssel hängen am Namen – vorher sagen, was sich ändert
      try {
        const fx = await call("rename_effects", { course_id: c.id, label });
        if (fx.length && !confirm(`Durch den neuen Namen ändert sich die Rechnung:\n\n${fx.join("\n")}\n\nTrotzdem umbenennen?`)) return;
      } catch (e) { errP.textContent = String(e); return; }
      try { await call("rename_course", { course_id: c.id, label }); await refresh(); if (state.course?.id === c.id) state.course = state.courses.find((x) => x.id === c.id) ?? state.course; $("#dlg").close(); render(); toast("Umbenannt."); } catch (e) { errP.textContent = String(e); }
    } }, "Umbenennen …"),
    el("button", { class: "ghost danger", onclick: async () => {
      try {
        const n = await call("course_entry_count", { course_id: c.id });
        if (n > 0) { errP.textContent = `In ${c.label} ist schon etwas eingetragen (${n} Einträge). Gelöscht werden kann nur eine leere Lerngruppe; umbenennen geht immer.`; return; }
        if (!confirm(`${c.label} löschen? Stunden, Stundenplan-Termine und Namensliste dieser Lerngruppe werden entfernt.`)) return;
        await call("delete_course", { course_id: c.id });
        $("#dlg").close();
        if (state.course?.id === c.id) { state.course = null; state.view = "today"; }
        await refresh(); render(); toast("Lerngruppe gelöscht.");
      } catch (e) { errP.textContent = String(e); }
    } }, "Lerngruppe löschen …"));
}

async function membersDialog(c) {
  const list = await guarded(() => call("memberships", { course_id: c.id }));
  if (!list) return;
  const errP = el("p", { class: "error" });
  let count = 0;
  const rows = list.map((m) => {
    const last = el("input", { value: m.last_name });
    const first = el("input", { value: m.first_name });
    return el("tr", {},
      el("td", { class: "nr" }, m.valid_to ? "" : `${++count}`),
      el("td", {}, last), el("td", {}, first),
      el("td", { class: "muted small" }, m.valid_to ? `bis ${dateDe(m.valid_to)}` : el("label", { title: "Erster Tag in der Lerngruppe – korrigierbar" }, "seit ",
        el("input", { type: "date", value: m.valid_from, onchange: async (e) => {
          try { await call("start_membership", { course_id: c.id, person_id: m.person_id, first_day: e.target.value }); toast("Erster Tag gespeichert."); } catch (x) { errP.textContent = String(x); e.target.value = m.valid_from; }
        } })),
        // Pausen (gegangen und wiedergekommen); × hebt eine falsch eingetragene auf
        (m.pauses ?? []).map((p) => el("div", { title: "In dieser Zeit nicht in der Lerngruppe: keine Anwesenheit, Leistungen nicht fällig" },
          `Pause ${dateDe(p.start)} – ${dateDe(p.end)} `,
          el("button", { class: "ghost", title: "Pause aufheben", onclick: async () => {
            if (!confirm(`Pause ${dateDe(p.start)} – ${dateDe(p.end)} aufheben? ${m.first_name} gilt dann auch in dieser Zeit als Mitglied.`)) return;
            try { await call("delete_pause", { course_id: c.id, person_id: m.person_id, start: p.start }); $("#dlg").close(); membersDialog(c); } catch (x) { errP.textContent = String(x); }
          } }, "×")))),
      el("td", {},
        el("button", { class: "ghost", onclick: async () => { try { await call("rename_person", { person_id: m.person_id, last_name: last.value, first_name: first.value }); toast("Gespeichert."); } catch (e) { errP.textContent = String(e); } } }, "Speichern"),
        !m.valid_to && el("button", { class: "ghost", onclick: async () => {
          const day = await askDate(`Austritt · ${m.first_name} ${m.last_name}`, "Letzter Tag in der Lerngruppe:", isoToday());
          if (!day) return;
          try { await call("end_membership", { course_id: c.id, person_id: m.person_id, last_day: day }); $("#dlg").close(); membersDialog(c); } catch (e) { errP.textContent = String(e); }
        } }, "Austritt …"),
        // Gegangen: wieder eintragen (die Zeit dazwischen wird eine Pause) oder den Austritt zurücknehmen
        m.valid_to && el("button", { class: "ghost", onclick: async () => {
          const day = await askDate(`Wieder eintragen · ${m.first_name} ${m.last_name}`, `Erster Tag nach der Rückkehr. Die Zeit seit dem Austritt am ${dateDe(m.valid_to)} wird eine Pause.`, isoToday());
          if (!day) return;
          try { await call("rejoin_membership", { course_id: c.id, person_id: m.person_id, first_day: day }); $("#dlg").close(); membersDialog(c); toast("Wieder eingetragen."); } catch (e) { errP.textContent = String(e); }
        } }, "Wieder eintragen …"),
        m.valid_to && el("button", { class: "ghost", title: "Der Austritt war ein Versehen: gilt durchgehend als Mitglied", onclick: async () => {
          if (!confirm(`Austritt von ${m.first_name} ${m.last_name} zurücknehmen? Die Person gilt dann durchgehend als Mitglied, auch seit dem ${dateDe(m.valid_to)}.`)) return;
          try { await call("end_membership", { course_id: c.id, person_id: m.person_id, last_day: null }); $("#dlg").close(); membersDialog(c); } catch (e) { errP.textContent = String(e); }
        } }, "Austritt zurücknehmen"),
        // Löschen nur ohne Einträge (z. B. falsch eingelesener Name); sonst bleibt „Austritt …“
        el("button", { class: "ghost", title: "Löschen (nur ohne Einträge)", onclick: async () => {
          try {
            const n = await call("person_entry_count", { course_id: c.id, person_id: m.person_id });
            if (n > 0) { errP.textContent = `${m.first_name} ${m.last_name} hat schon ${n} Einträge – bitte „Austritt …“ nutzen, dann bleiben sie erhalten.`; return; }
            if (!confirm(`${m.first_name} ${m.last_name} aus ${c.label} löschen?`)) return;
            await call("delete_person", { course_id: c.id, person_id: m.person_id });
            $("#dlg").close(); membersDialog(c);
          } catch (e) { errP.textContent = String(e); }
        } }, "Löschen")));
  });
  const names = el("textarea", { rows: 6, placeholder: "Namen einfügen, eine Person je Zeile (z. B. aus der Klassenliste)" });
  const lastFirst = el("input", { type: "checkbox" });
  lastFirst.checked = true;
  const from = el("input", { type: "date", value: yearFrom() });
  openDialog(
    el("h3", {}, `${c.label} · Namen`),
    courseActions(c, errP),
    el("div", { class: "scroll" }, el("table", { class: "plain" }, el("tbody", {}, rows))),
    transferSection(c, list, errP),
    el("h4", {}, "Personen hinzufügen"),
    el("div", { class: "row" }, el("button", { onclick: () => noten42ImportDialog(c) }, "Aus Noten42-Datei …")),
    names,
    el("label", { class: "check" }, lastFirst, " Nachname zuerst („Muster, Mia“ oder „Muster Mia“)"),
    el("label", {}, "Mitglied ab", from),
    errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: async () => {
        try {
          const proposals = await call("preview_names", { text: names.value, last_name_first: lastFirst.checked });
          if (!proposals.length) { errP.textContent = "Keine Namen erkannt."; return; }
          const hints = proposals.filter((p) => p.notes.length).map((p) => `Zeile ${p.line}: ${p.notes.join(", ")}`);
          if (!confirm(`${proposals.length} Personen übernehmen?\n${proposals.map((p) => `${p.last_name}, ${p.first_name}`).join("\n")}${hints.length ? "\n\nHinweise:\n" + hints.join("\n") : ""}`)) return;
          const n = await call("add_members", { course_id: c.id, names: proposals, valid_from: from.value });
          toast(`${n} Personen hinzugefügt.`);
          $("#dlg").close();
          await refresh();
          membersDialog(c);
        } catch (e) { errP.textContent = String(e); }
      } }, "Hinzufügen"),
      el("button", { onclick: () => $("#dlg").close() }, "Schließen")));
}

// Kurswechsel, Teilung, Zusammenlegung: ausgewählte Personen wechseln in eine andere Lerngruppe
// desselben Schuljahres. Es bleibt dieselbe Person; die Noten bleiben hier und stehen im neuen
// Notenbuch unter „vorher“.
function transferSection(c, list, errP) {
  const targets = (state.courses ?? []).filter((x) => x.id !== c.id);
  const active = list.filter((m) => !m.valid_to);
  if (!targets.length || !active.length) return null;
  const to = el("select", {}, targets.map((x) => el("option", { value: x.id }, x.label)));
  const day = el("input", { type: "date", value: isoToday() });
  const picks = active.map((m) => ({ m, box: el("input", { type: "checkbox" }) }));
  const all = el("input", { type: "checkbox", onchange: () => picks.forEach((p) => { p.box.checked = all.checked; }) });
  return el("details", {},
    el("summary", {}, "In andere Lerngruppe wechseln …"),
    el("p", { class: "muted small" }, "Für Kurswechsel, Teilung und Zusammenlegung (zusammenlegen: aus jeder alten Lerngruppe alle in die neue). Es bleibt dieselbe Person mit Notizen und Vermerken. Ihre Noten bleiben hier und stehen im neuen Notenbuch unter „vorher“; verrechnet wird nichts. Eine neue Lerngruppe legst du vorher an."),
    el("label", { class: "check" }, all, " alle"),
    el("div", { class: "scroll" }, picks.map((p) => el("label", { class: "check" }, p.box, ` ${p.m.last_name}, ${p.m.first_name}`))),
    el("div", { class: "row" },
      el("label", {}, "nach ", to),
      el("label", {}, "ab ", day),
      el("button", { onclick: async () => {
        const ids = picks.filter((p) => p.box.checked).map((p) => p.m.person_id);
        if (!ids.length) { errP.textContent = "Bitte Personen auswählen."; return; }
        const label = to.selectedOptions[0]?.textContent ?? "";
        if (!confirm(`${ids.length} Personen ab ${dateDe(day.value)} nach ${label} wechseln? In ${c.label} ist ihr letzter Tag der ${dateDe(addDays(day.value, -1))}.`)) return;
        try {
          const n = await call("transfer_members", { from_course_id: c.id, to_course_id: to.value, person_ids: ids, first_day: day.value });
          toast(`${n} Personen nach ${label} gewechselt.`);
          $("#dlg").close(); membersDialog(c);
        } catch (e) { errP.textContent = String(e); }
      } }, "Wechseln")));
}

// ------------------------------------------------------------ Stunde (Anwesenheit, Eindrücke, Vermerke)

async function rosterView(lessonId) {
  const [r0, courseBookOn, earlier] = await Promise.all([call("roster", { lesson_id: lessonId }), call("course_book_on", {}),
    call("absent_earlier_today", { lesson_id: lessonId }).catch(() => [])]);
  const r = { ...r0, course_book_on: courseBookOn };
  const l = r.lesson;
  state.lessonCourse = { lesson: l.id, course: l.course_id };
  const refreshRoster = () => render();
  // Rückgängig gilt für die geöffnete Stunde (wie am iPad)
  if (state.undoLesson !== l.id) { state.undo = []; state.undoLesson = l.id; }
  const att = { present: "da", absent: "fehlt", late: "verspätet" };
  // Tastatur (UX-Konzept 3C): gewählte Person bleibt über das Neuzeichnen erhalten
  if (state.rosterSel?.lesson !== l.id || !r.entries.some((e) => e.person_id === state.rosterSel.person)) {
    state.rosterSel = { lesson: l.id, person: nextRosterPerson(r.entries, null) ?? r.entries[0]?.person_id ?? null };
  }
  state.rosterCtx = l.status === "cancelled" ? null : { lesson: l.id, entries: r.entries };
  const rows = r.entries.map((e) => el("tr", {
    class: e.person_id === state.rosterSel.person ? "sel" : "", "data-person": e.person_id,
  },
    el("td", { class: "name", onclick: () => selectRosterPerson(e.person_id) }, `${e.last_name}, ${e.first_name}`,
      e.comment ? el("div", { class: "muted small" }, e.comment) : null),
    el("td", {}, el("button", { class: `att ${e.attendance}`, title: "Klick: da → fehlt → verspätet · Rechtsklick: Verspätung in Minuten",
      onclick: () => guarded(() => rememberUndo(`Anwesenheit ${e.first_name}`, call("cycle_attendance", { lesson_id: l.id, person_id: e.person_id, late_minutes: 5 })), refreshRoster),
      // Rechtsklick: Minuten setzen oder ändern (macht die Person zu „verspätet“)
      oncontextmenu: (ev) => {
        ev.preventDefault();
        const v = prompt(`Verspätung von ${e.first_name} ${e.last_name} in Minuten:`, e.attendance === "late" && e.late_minutes ? String(e.late_minutes) : "5");
        if (v === null) return;
        const m = parseInt(v, 10);
        if (!(m >= 1 && m <= 240)) { toast("Bitte 1 bis 240 Minuten angeben."); return; }
        guarded(() => rememberUndo(`Verspätung ${e.first_name}`, call("set_late_minutes", { lesson_id: l.id, person_id: e.person_id, minutes: m })), refreshRoster);
      } },
      att[e.attendance] ?? e.attendance, e.attendance === "late" && e.late_minutes ? ` ${e.late_minutes}′` : "")),
    el("td", { class: "imp" }, ["++", "+", "o", "-", "--"].map((v) => el("button", {
      class: e.impression === v ? "on" : "", disabled: e.attendance === "absent",
      onclick: () => {
        const value = e.impression === v ? null : v;
        guarded(() => rememberUndo(`Eindruck ${e.first_name}`, call("set_impression", { lesson_id: l.id, person_id: e.person_id, value, comment: null })),
          async () => { await refreshRoster(); impressionToast(l.id, e, value); });
      },
    }, minus(v)))),
    el("td", {}, [["homework_missing", "HA"], ["material_missing", "Mat."]].map(([k, t]) => el("button", {
      class: e.marks.includes(k) ? "on" : "",
      onclick: () => guarded(() => rememberUndo(`${t} ${e.first_name}`, call("toggle_mark", { lesson_id: l.id, person_id: e.person_id, kind: k })), refreshRoster),
    }, t))),
    el("td", { class: "muted small" }, e.history.slice(-5).map(minus).join(" "))));
  return section(`${l.course_label} · ${dateDe(l.date)} ${l.start}–${l.end}`,
    lessonClock(l),
    l.status === "cancelled" || state.privacy || state.earlierDismissed === l.id ? null : earlierHint(l.id, earlier, refreshRoster),
    el("div", { class: "row" },
      l.status === "cancelled"
        ? el("button", { onclick: () => guarded(() => call("set_lesson_status", { lesson_id: l.id, status: "planned", note: null }), refreshRoster) }, "Entfall zurücknehmen")
        : el("button", { onclick: () => guarded(() => call("set_lesson_status", { lesson_id: l.id, status: "cancelled", note: prompt("Grund (optional):") || null }), refreshRoster) }, "Stunde entfällt"),
      // Kursbuch in NoKuS: Thema von Hand, sonst nur Anzeige
      r.course_book_on ? topicInput(l.id, l.topic, refreshRoster)
        : l.topic ? el("span", { class: "small" }, `Thema: ${l.topic}`) : null,
      l.status === "cancelled" ? null : el("button", {
        class: "ghost", disabled: !state.undo.length, onclick: undoLast,
        title: state.undo.length ? `${state.undo.at(-1).label} zurücknehmen (Strg+Z)` : "Noch nichts zurückzunehmen",
      }, "Rückgängig")),
    l.status === "cancelled" ? null : lessonCounters(r.entries),
    l.status === "cancelled" ? el("p", { class: "muted" }, `Entfällt${l.status_note ? ": " + l.status_note : ""}.`) :
      el("table", {}, el("thead", {}, el("tr", {}, el("th", { class: "name" }, "Name"), el("th", {}, "Anwesenheit"), el("th", {}, "Eindruck"), el("th", {}, "Vermerke"), el("th", {}, "zuletzt"))),
        el("tbody", {}, rows)),
    el("p", { class: "muted small" }, "Anwesenheit anklicken: da → fehlt → verspätet; Rechtsklick setzt die Minuten. Eindruck erneut anklicken entfernt ihn."),
    l.status === "cancelled" ? null : el("p", { class: "muted small" },
      "Tastatur: ↑ ↓ wählt die Person, 1–5 setzt ++ bis −− und springt zur nächsten Person ohne Eintrag, 0 entfernt den Eindruck, A schaltet die Anwesenheit weiter, Enter öffnet den Kommentar, Strg+Z nimmt den letzten Eintrag zurück."));
}

/// Restzeit der Stunde (heute): „beginnt in 3′“ bis 15 Minuten vorher, „noch 12′“ während der
/// Stunde, in den letzten 5 Minuten fett. Ohne Farbe und Bewegung; läuft über `tickLessonClocks`.
function lessonClock(l) {
  if (l.status === "cancelled") return null;
  const span = el("p", { class: "lesson-clock muted small mono", "data-date": l.date, "data-start": l.start, "data-end": l.end });
  updateLessonClock(span);
  return span;
}

function updateLessonClock(span) {
  const now = new Date();
  const p = (n) => String(n).padStart(2, "0");
  const today = `${now.getFullYear()}-${p(now.getMonth() + 1)}-${p(now.getDate())}`;
  const min = (hm) => { const [h, m] = hm.split(":").map(Number); return h * 60 + m; };
  const n = now.getHours() * 60 + now.getMinutes();
  const s = min(span.dataset.start), e = min(span.dataset.end);
  let text = "";
  if (span.dataset.date === today) {
    if (n < s && s - n <= 15) text = `beginnt in ${s - n}′`;
    else if (n >= s && n < e) text = `noch ${e - n}′`;
  }
  span.textContent = text;
  span.classList.toggle("soon", text.startsWith("noch") && e - n <= 5);
  span.hidden = !text;
}

setInterval(() => document.querySelectorAll(".lesson-clock").forEach(updateLessonClock), 20000);

/// „Ben L. fehlte heute schon in der 1./2. Stunde (9b Mathe). Hier auch?“ – nur ein Vorschlag.
function earlierHint(lessonId, list, refresh) {
  if (!list?.length) return null;
  const short = (a) => `${a.first_name} ${a.last_name.slice(0, 1)}.`;
  const when = (a) => `in der ${a.periods.join("./")}. Stunde${a.courses.length ? ` (${a.courses.join(", ")})` : ""}`;
  const mark = async (ids) => {
    let n = 0;
    for (const id of ids) {
      const a = list.find((x) => x.person_id === id);
      const ok = await guarded(() => rememberUndo(`fehlt ${a.first_name}`, call("cycle_attendance", { lesson_id: lessonId, person_id: id, late_minutes: 0 })));
      if (ok) n += 1;
    }
    if (n > 1) toast(`${n} als fehlend eingetragen.`);
    return refresh();
  };
  const text = list.length === 1
    ? `${short(list[0])} fehlte heute schon ${when(list[0])}. Hier auch?`
    : `${list.length} fehlten heute schon in früheren Stunden (${list.map(short).join(", ")}). Hier auch?`;
  return el("div", { class: "hint-line" },
    el("span", {}, text),
    list.length > 1 ? el("select", { "aria-label": "Einzeln eintragen", onchange: (ev) => ev.target.value && mark([ev.target.value]) },
      el("option", { value: "" }, "Einzeln …"),
      list.map((a) => el("option", { value: a.person_id }, `${a.first_name} ${a.last_name} · ${when(a)}`))) : null,
    el("button", { class: "primary", onclick: () => mark(list.map((a) => a.person_id)) }, list.length === 1 ? "Fehlt eintragen" : "Alle eintragen"),
    el("button", { class: "ghost", onclick: () => { state.earlierDismissed = lessonId; return refresh(); } }, "Nein"));
}

/// Nach einem Eindruck: Hinweis mit den ersten drei Textbausteinen; ein Klick hängt den Baustein
/// als Kommentar an (dritter, freiwilliger Klick). Im Sichtschutz ohne Namen.
async function impressionToast(lessonId, e, value) {
  if (!value) return;
  const list = (await refreshSnippetList()).slice(0, 3);
  toast(state.privacy ? "Eindruck gespeichert" : `${minus(value)} für ${e.first_name}`);
  if (!list.length) return;
  const t = $("#toast");
  t.append(" ", ...list.map((s) => el("button", { type: "button", class: "chip", onclick: () => guarded(async () => {
    const r = await call("roster", { lesson_id: lessonId });
    const cur = r.entries.find((x) => x.person_id === e.person_id);
    if (cur?.impression !== value) return;
    const old = (cur.comment || "").trim();
    await rememberUndo(`Kommentar ${e.first_name}`, call("set_impression", { lesson_id: lessonId, person_id: e.person_id, value, comment: old ? `${old}; ${s}` : s }));
  }, () => { toast(`Kommentar „${s}“ angehängt.`); return render(); }) }, s)));
}

/// Stundenkopf (13.12.2026): vier kleine Zähler statt „x da · y fehlt · …“. fehlt in neg und
/// verspätet in late nur, wenn > 0; Eindrücke „5 von 14“ (von allen, die da sind) mit kleiner Leiste.
function lessonCounters(entries) {
  const n = (a) => entries.filter((e) => e.attendance === a).length;
  const there = entries.filter((e) => e.attendance !== "absent");
  const imp = there.filter((e) => e.impression).length;
  const absent = n("absent"), late = n("late");
  const counter = (value, label, cls = "") => el("div", { class: `ov-counter${cls ? " " + cls : ""}` },
    el("span", { class: "mono ov-cnum" }, value), el("span", { class: "ov-clabel" }, label));
  const share = there.length ? Math.round(imp / there.length * 100) : 0;
  return el("div", { class: "ov-counters" },
    counter(String(n("present")), "da"),
    counter(String(absent), "fehlt", absent ? "neg" : ""),
    counter(String(late), "verspätet", late ? "late" : ""),
    el("div", { class: "ov-counter" },
      el("span", { class: "mono ov-cnum" }, `${imp}`, el("span", { class: "ov-cof" }, ` von ${there.length}`)),
      el("span", { class: "ov-clabel" }, "Eindrücke"),
      el("span", { class: "ov-track ov-ctrack" }, el("span", { class: "ov-fill", style: `width:${share}%` }))));
}

/// Rückgabe des Kerns (Rückgängig-Kennung) für diese Stunde merken; höchstens 20 Schritte.
async function rememberUndo(label, pending) {
  const token = await pending;
  if (typeof token === "string" && token) state.undo = [...(state.undo ?? []).slice(-19), { token, label }];
  return token;
}

async function undoLast() {
  const u = state.undo?.pop();
  if (!u) return toast("Nichts zurückzunehmen.");
  await guarded(() => call("undo", { token: u.token }), () => { toast(`Zurückgenommen: ${u.label}`); return render(); });
}

document.addEventListener("keydown", (k) => {
  if (!(k.ctrlKey || k.metaKey) || k.key.toLowerCase() !== "z" || k.shiftKey) return;
  if (!state.rosterCtx || state.privacy || $("#dlg").open) return;
  if (k.target.closest?.("input, textarea, select, [contenteditable]")) return;
  k.preventDefault();
  undoLast();
});

/// Datum abfragen (eigener kleiner Dialog über dem offenen; statt Freitext „JJJJ-MM-TT“).
/// Gibt „JJJJ-MM-TT“ oder null zurück.
function askDate(title, text, value) {
  return new Promise((resolve) => {
    const d = document.createElement("dialog");
    const input = el("input", { type: "date", value, required: true });
    const done = (v) => { d.close(); d.remove(); resolve(v); };
    const form = el("form", {},
      el("h3", {}, title), el("label", {}, text, input),
      el("div", { class: "row" },
        el("button", { type: "submit", class: "primary" }, "Übernehmen"),
        el("button", { type: "button", onclick: () => done(null) }, "Abbrechen")));
    form.addEventListener("submit", (ev) => { ev.preventDefault(); done(input.value || null); });
    d.addEventListener("cancel", (ev) => { ev.preventDefault(); done(null); });
    d.append(form);
    document.body.append(d);
    d.showModal();
    input.focus();
  });
}

/// Nächste anwesende Person ohne Eindruck nach `after` (wie `teaching::next_person`, Listenreihenfolge).
function nextRosterPerson(entries, after) {
  const i = entries.findIndex((e) => e.person_id === after);
  const n = entries.length;
  for (let k = 0; k < n; k++) {
    const e = entries[(i + 1 + k) % n];
    if (e.attendance !== "absent" && !e.impression && e.person_id !== after) return e.person_id;
  }
  return null;
}

function selectRosterPerson(personId) {
  if (!state.rosterSel) return;
  state.rosterSel.person = personId;
  for (const tr of document.querySelectorAll("#view tr[data-person]")) {
    tr.classList.toggle("sel", tr.dataset.person === personId);
    if (tr.dataset.person === personId) tr.scrollIntoView({ block: "nearest" });
  }
}

const KEY_VALUES = { 1: "++", 2: "+", 3: "o", 4: "-", 5: "--" };

/// Tastenkürzel in der Stunde. Greift nicht, solange ein Eingabefeld oder Dialog offen ist.
document.addEventListener("keydown", (k) => {
  const ctx = state.rosterCtx;
  if (!ctx || state.privacy || $("#dlg").open || k.ctrlKey || k.altKey || k.metaKey) return;
  if (!document.querySelector("#view tr[data-person]")) return;
  if (k.target.closest?.("input, textarea, select, [contenteditable]")) return;
  const list = ctx.entries;
  const cur = list.findIndex((e) => e.person_id === state.rosterSel?.person);
  const e = list[cur];
  if (k.key === "ArrowDown" || k.key === "ArrowUp") {
    k.preventDefault();
    const step = k.key === "ArrowDown" ? 1 : -1;
    const i = cur < 0 ? 0 : Math.min(list.length - 1, Math.max(0, cur + step));
    if (list[i]) selectRosterPerson(list[i].person_id);
    return;
  }
  if (!e) return;
  const value = KEY_VALUES[k.key] ?? (k.key === "0" || k.key === "Delete" || k.key === "Backspace" ? null : undefined);
  if (value !== undefined) {
    k.preventDefault();
    if (value && e.attendance === "absent") return toast("Wer fehlt, bekommt keinen Eindruck.");
    if (!value && !e.impression) return;
    const next = value ? nextRosterPerson(list.map((x) => (x === e ? { ...x, impression: value } : x)), e.person_id) : null;
    guarded(() => rememberUndo(`Eindruck ${e.first_name}`, call("set_impression", { lesson_id: ctx.lesson, person_id: e.person_id, value, comment: null })), async () => {
      if (next) state.rosterSel.person = next;
      await render();
      impressionToast(ctx.lesson, e, value);
    });
    return;
  }
  if (k.key === "a" || k.key === "A") {
    k.preventDefault();
    guarded(() => rememberUndo(`Anwesenheit ${e.first_name}`, call("cycle_attendance", { lesson_id: ctx.lesson, person_id: e.person_id, late_minutes: 5 })), render);
    return;
  }
  if (k.key === "Enter") {
    k.preventDefault();
    if (!e.impression) return toast("Ein Kommentar gehört zu einem Eindruck – erst einen Wert setzen (1–5).");
    rosterCommentDialog(ctx.lesson, e);
  }
});

async function rosterCommentDialog(lessonId, e) {
  const input = el("input", { type: "text", value: e.comment, placeholder: "Kommentar", style: "width: 100%" });
  const save = () => guarded(() => call("set_impression", { lesson_id: lessonId, person_id: e.person_id, value: e.impression, comment: input.value.trim() }),
    () => { $("#dlg").close(); return render(); });
  input.addEventListener("keydown", (k) => { if (k.key === "Enter") { k.preventDefault(); save(); } });
  const chips = await snippetChips(input);
  openDialog(
    el("h3", {}, `${e.first_name} ${e.last_name} · ${minus(e.impression)}`),
    input,
    chips,
    el("p", { class: "muted small" }, "Enter speichert, Esc schließt ohne Änderung. Leeres Feld löscht den Kommentar. Textbausteine hängen sich an; ändern in den Einstellungen."),
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: save }, "Speichern"),
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")));
  input.focus();
}

// ------------------------------------------------------------ Fehlzeiten entschuldigen

async function absenceDetail(row) {
  const p = await call("periods", { course_id: state.course.id });
  const [start, end] = state.half === 1 ? [p.half1_start, p.half1_end] : [p.half2_start, p.half2_end];
  const entries = await call("absence_entries", { course_id: state.course.id, person_id: row.person, start, end });
  const d = $("#detail");
  d.classList.remove("hidden");
  const opts = [["open", "offen"], ["yes", "entschuldigt"], ["no", "unentschuldigt"]];
  // Zusammenfassung wie im Schülerprofil: Balken, Legende ohne Nullen, Summe
  // aus den Einträgen gezählt, damit die Summe nach dem Umstellen gleich stimmt
  const sum = (k) => entries.filter((e) => e.excused === k).reduce((s, e) => s + (e.periods ?? 0), 0);
  const t = { excused: sum("yes"), unexcused: sum("no"), open: sum("open") };
  t.total = t.excused + t.unexcused + t.open;
  const parts = absenceParts(t);
  const summary = t.total ? el("div", { class: "ov-abs" },
    segBar(parts.map((x) => ({ value: x.value, color: x.color, label: x.text }))),
    el("div", { class: "ov-cap" }, legend(parts), el("span", { class: "mono" }, `${t.total} Std.`))) : null;
  d.replaceChildren(
    el("h3", {}, `${row.first_name} ${row.last_name}`),
    el("p", { class: "muted small" }, `Fehlzeiten ${state.half}. Halbjahr`),
    summary,
    entries.length ? el("table", { class: "plain" }, el("tbody", {}, entries.map((e) => {
      const sel = el("select", {}, opts.map(([v, t]) => el("option", { value: v }, t)));
      sel.value = e.excused;
      sel.addEventListener("change", () => guarded(() => call("set_excused", { lesson_id: e.lesson_id, person_id: row.person, excused: sel.value }), () => renderAbsences().then(() => absenceDetail(row))));
      return el("tr", {}, el("td", {}, `${dateDe(e.date)} ${e.start}`), el("td", { class: "muted small" }, `${e.periods} Std.`), el("td", {}, sel));
    }))) : el("p", {}, "Keine Fehlzeiten."),
    el("p", { class: "note" }, "Gründe und Atteste speichert NoKuS nicht."),
    el("button", { class: "ghost", onclick: closeDetail }, "Schließen"));
}

// ------------------------------------------------------------ Fristen: Hinweiszeile unter „Stunden“

/// Fristen stehen unter „Offen“ (20 Konzept/Offen.md); hier nur eine Zeile dorthin.
async function deadlinesLine() {
  if (!yearId()) return null;
  const items = await call("deadlines", { school_year_id: yearId(), today: isoToday() });
  const openItems = items.filter((i) => !i.done_on);
  const open = openItems.length;
  if (!open) return null;
  const over = openItems.filter((i) => i.days_left < 0).length;
  const soon = openItems.filter((i) => i.days_left >= 0 && i.days_left <= 14).length;
  return el("div", { class: "item" }, el("div", { class: "h" }, "Fristen"),
    el("div", { class: "ov-head" },
      el("button", { class: "linkrow", onclick: goOpen }, `${open} ${open === 1 ? "Frist" : "Fristen"} offen ›`),
      el("span", { class: "ov-pills" },
        over ? pill(`${over} überfällig`, "neg") : null,
        soon ? pill(`${soon} in 14 Tagen`, "late") : null)));
}

// ------------------------------------------------------------ Gewichte und Vorlage des Notenbuchs

/// Kennlinie (13.12.2026): fünf Spalten, oben das Zeichen (++/+ pos, o text2, −/−− neg, echte
/// Minuszeichen), darunter die Note aus dem Kern (`curve_values`).
function curveRow(steps) {
  const cls = (s) => (s.startsWith("+") ? "pos" : s.startsWith("-") ? "neg" : "muted");
  return el("div", { class: "ov-curve", role: "table", "aria-label": "Kennlinie" },
    ...steps.map((s) => el("div", { class: "ov-curvecol", role: "row" },
      el("span", { class: `mono ov-cursym ${cls(s.symbol)}`, role: "cell" }, minus(s.symbol)),
      el("span", { class: "mono ov-curgrade", role: "cell" }, minus(s.grade)))));
}

async function weightsDialog() {
  const b = await guarded(() => call("gradebook", { course_id: state.course.id, half: state.half, part: 0, today: isoToday() }));
  if (!b) return;
  const errP = el("p", { class: "error" });
  const kids = (p) => b.nodes.filter((n) => (n.parent ?? null) === p).sort((a, c) => a.position - c.position);
  const rows = [];
  // Live-Anzeige: Summe je Ebene und Anteil an der Note (Produkt aus Gewicht / Summe der
  // Geschwister entlang des Pfads), gerechnet aus den Eingabefeldern; gespeichert wird wie bisher.
  const inputs = new Map();
  const shareCells = new Map();
  const sumCells = [];
  const wOf = (n) => { const v = Number(inputs.get(n.id)?.value ?? n.weight); return Number.isFinite(v) && v > 0 ? v : 0; };
  const sumOf = (p) => kids(p).reduce((s, c) => s + wOf(c), 0);
  const shareOf = (n) => {
    let s = 1;
    for (let x = n, g = 0; x && g < 8; x = b.nodes.find((y) => y.id === x.parent), g++) {
      const sum = sumOf(x.parent ?? null);
      s *= sum ? wOf(x) / sum : 0;
    }
    return s;
  };
  const leaves = b.nodes.filter((n) => !kids(n.id).length);
  const barBox = el("div", { class: "ov-weights" });
  const refresh = () => {
    for (const [id, cell] of shareCells) cell.textContent = `${Math.round(shareOf(b.nodes.find((n) => n.id === id)) * 100)} %`;
    for (const [p, cell] of sumCells) {
      const sum = Math.round(sumOf(p) * 10) / 10;
      cell.replaceChildren(Math.abs(sum - 100) < 0.05
        ? pill("ergibt 100 %", "pos")
        : el("span", {}, pill(`ergibt ${String(sum).replace(".", ",")} %`, "late"), el("span", { class: "muted small" }, " wird anteilig auf 100 % hochgerechnet")));
    }
    const shown = leaves.filter((n) => shareOf(n) > 0);
    barBox.replaceChildren(shown.length > 1 ? el("div", {},
      segBar(shown.map((n, i) => ({ value: shareOf(n), tone: OV_TONES[i % OV_TONES.length], label: n.label }))),
      el("div", { class: "ov-cap" }, legend(shown.map((n, i) => ({ text: `${n.label} ${Math.round(shareOf(n) * 100)} %`, tone: OV_TONES[i % OV_TONES.length] })))),
      el("p", { class: "muted small" }, "So viel zählt jeder Teil an der Note")) : "");
  };
  const walk = (p, depth) => {
    const sib = kids(p);
    sib.forEach((n) => {
      const w = el("input", { type: "number", step: "0.05", min: "0", value: n.weight, disabled: n.locked, style: "width: 6em" });
      inputs.set(n.id, w);
      w.addEventListener("input", refresh);
      w.addEventListener("change", () => guarded(() => call("set_node_weight", { node_id: n.id, weight: Number(w.value) })));
      const m = el("select", { disabled: n.kind !== "assessments" }, el("option", { value: "mean" }, "Mittelwert"), el("option", { value: "mean_drop_worst" }, "Mittelwert ohne schlechtesten"));
      m.value = n.method;
      m.addEventListener("change", () => guarded(() => call("set_node_method", { node_id: n.id, method: m.value })));
      const share = el("span", { class: "mono muted" });
      shareCells.set(n.id, share);
      rows.push(el("tr", {}, el("td", { style: `padding-left: ${8 + depth * 18}px` }, depth === 0 ? el("strong", {}, n.label) : n.label, n.locked ? el("span", { class: "muted small" }, " (Vorschrift)") : null),
        el("td", {}, w, el("span", { class: "muted" }, " %")), el("td", { class: "ov-share" }, share), el("td", {}, m)));
      walk(n.id, depth + 1);
    });
    if (sib.length) {
      const cell = el("td", { colspan: "3" });
      sumCells.push([p, cell]);
      rows.push(el("tr", { class: "ov-sumrow" }, el("td", { class: "muted small", style: `padding-left: ${8 + depth * 18}px` }, p === null ? "Summe oberste Ebene" : `Summe in ${b.nodes.find((n) => n.id === p)?.label ?? ""}`), cell));
    }
  };
  walk(null, 0);
  refresh();
  // Eindrücke: Kennlinie, Ausreißer, Entwicklung, Schwelle „unsicher“ (B30, wie am iPad)
  const cv = b.curve;
  const kind = el("select", {}, el("option", { value: "linear" }, "linear (++ = 1 … −− = 5)"), el("option", { value: "teachertool" }, "wie TeacherTool"));
  kind.value = cv.kind === "teachertool" ? "teachertool" : "linear";
  const dampen = el("input", { type: "checkbox", checked: cv.dampen_outliers });
  const develop = el("input", { type: "checkbox", checked: cv.develop });
  const minCount = el("input", { type: "number", min: "1", max: "12", step: "1", value: cv.min_count, style: "width: 5em" });
  const saveCurve = () => guarded(() => call("set_curve", {
    course_id: state.course.id, half: state.half, kind: kind.value,
    dampen_outliers: dampen.checked, develop: develop.checked,
    min_count: Math.min(12, Math.max(1, Math.round(Number(minCount.value) || 1))),
  }));
  [kind, dampen, develop, minCount].forEach((x) => x.addEventListener("change", saveCurve));
  // Kennlinie als Reihe aus fünf Spalten (Zeichen über Note), läuft mit der Auswahl mit
  const curveBox = el("div", {});
  const drawCurve = async () => {
    const steps = await call("curve_values", { kind: kind.value }).catch(() => null);
    curveBox.replaceChildren(steps ? curveRow(steps) : "");
  };
  kind.addEventListener("change", drawCurve);
  drawCurve();
  // Ganze Noten ohne Tendenz (nur bei Noten, nicht bei Punkten), wie am iPad
  const whole = el("input", { type: "checkbox", checked: b.scale === "grades" });
  whole.addEventListener("change", async () => {
    try { await call("set_whole_grades", { course_id: state.course.id, half: state.half, whole: whole.checked }); }
    catch (e) { errP.textContent = String(e); whole.checked = !whole.checked; }
  });
  const tpl = el("select", {}, [["deutsch_sek1", "Deutsch Sek I"], ["geschichte_sek1", "Geschichte Sek I"], ["oberstufe_schriftlich", "Oberstufe schriftlich"], ["oberstufe_muendlich", "Oberstufe mündlich"]].map(([v, t]) => el("option", { value: v }, t)));
  tpl.value = b.template;
  // Hinweis zu den Gewichten, z. B. Berlin: Klausuranteil nach Zahl der Klausuren
  const hint = await call("weights_hint", { course_id: state.course.id, half: state.half }).catch(() => null);
  openDialog(
    el("h3", {}, `Notenbuch · ${state.course.label}, ${state.half}. Halbjahr`),
    barBox,
    el("table", { class: "plain weights" },
      el("thead", {}, el("tr", {}, el("th", { class: "left" }, "Bereich"), el("th", {}, "Gewicht"), el("th", { title: "Anteil an der Note: Gewicht im Verhältnis zur Summe der Ebene, entlang des Pfads" }, "an der Note"), el("th", { class: "left" }, "Rechenart"))),
      el("tbody", {}, rows)),
    hint ? el("p", { class: "muted small" }, hint) : null,
    el("h4", {}, "Eindrücke"),
    el("label", {}, "Kennlinie", kind),
    curveBox,
    el("label", { class: "check" }, dampen, " Ausreißer abfedern (ab 8 Eindrücken)"),
    el("label", { class: "check" }, develop, " Entwicklung berücksichtigen"),
    el("label", {}, "Unsicher unter … Eindrücken", minCount),
    el("p", { class: "muted small" }, "Ausreißer abfedern: Der beste und der schlechteste Eindruck zählen nicht. Entwicklung: spätere Eindrücke zählen stärker."),
    el("h4", {}, "Notenbaum"),
    b.scale !== "points" ? el("label", { class: "check" }, whole, " Ganze Noten ohne Tendenz (1 bis 6)") : null,
    b.scale !== "points" ? el("p", { class: "muted small" }, "Vorschlag und neue Leistungen dann ohne + und −. Eingetragene Leistungen behalten ihre Werte.") : null,
    el("label", {}, "Vorlage", tpl),
    el("p", { class: "muted small" }, "Eine andere Vorlage ersetzt die Bereiche und Gewichte dieses Halbjahres. Eingetragene Leistungen bleiben nur, wenn ihr Bereich erhalten bleibt."),
    errP,
    el("div", { class: "row" },
      el("button", { onclick: async () => {
        if (tpl.value === b.template) return;
        if (!confirm("Vorlage wirklich wechseln?")) return;
        try { await call("apply_template", { course_id: state.course.id, half: state.half, template: tpl.value }); } catch (e) { errP.textContent = String(e); return; }
        $("#dlg").close(); render();
      } }, "Vorlage übernehmen"),
      el("button", { class: "primary", onclick: () => { $("#dlg").close(); render(); } }, "Fertig")));
}

async function periodsDialog() {
  const block = await guarded(() => periodsBlock(state.course));
  if (block) openDialog(block, el("div", { class: "row" }, el("button", { onclick: () => $("#dlg").close() }, "Schließen")));
}

async function yearShareDialog(current, minShare = 0.5) {
  const min = Math.round(minShare * 100);
  const share = el("input", { type: "number", min: String(min), max: "67", step: "1", value: current ? Math.round(current * 100) : min, style: "width: 6em" });
  const errP = el("p", { class: "error" });
  openDialog(el("h3", {}, `Anteil 2. Halbjahr · ${state.course.label}`),
    el("label", {}, "Anteil in Prozent", share),
    el("p", { class: "muted small" }, "Die Jahresnote berücksichtigt die Leistungen des ganzen Schuljahres; den Anteil legst du vorab fest."),
    errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: async () => {
        try { await call("set_year_share", { course_id: state.course.id, share: Number(share.value) / 100, today: isoToday() }); $("#dlg").close(); render(); } catch (e) { errP.textContent = String(e); }
      } }, "Festlegen"),
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")));
}

// ------------------------------------------------------------ Einstellungen (wie am iPad)

const SETTINGS_PAGES = {
  setup: "Schuljahr einrichten",
  newyear: "Neues Schuljahr",
  calendar: "Ferien und freie Tage",
  periods: "Halbjahre und Quartale",
  timetable: "Stundenplan",
  courses: "Lerngruppen und Namen",
  colors: "Fächerfarben",
  gradingkey: "Notenschlüssel für Prozente",
  webuntis: "WebUntis-Kalender",
  selfdoc: "Selbstdokumentation für die Genehmigung",
  retention: "Löschfristen",
  notes: "Thema und Kursbuch",
  legal: "Rechtsgrundlagen",
  sync: "Abgleich mit iPad und iPhone",
  trash: "Papierkorb",
  snippets: "Textbausteine",
};
/// Unterseiten von „Schuljahr einrichten“ führen dorthin zurück
const SETTINGS_PARENT = { calendar: "setup", periods: "setup", webuntis: "setup", colors: "setup" };

function backBar() {
  const parent = SETTINGS_PARENT[state.settingsPage] ?? null;
  return el("div", { class: "backbar" },
    el("button", { class: "ghost", onclick: () => { state.settingsPage = parent; render(); } },
      parent ? `‹ ${SETTINGS_PAGES[parent]}` : "‹ Einstellungen"));
}

/// App-Sperre mit Windows Hello (S5): Leerlaufzeit, gilt nur für diesen PC.
async function lockRow() {
  const ls = await invoke("lock_state").catch(() => null);
  if (!ls) return null;
  if (!ls.available) {
    return el("div", { class: "setrow static" }, el("span", {}, "App-Sperre"),
      el("span", { class: "muted small" }, "Windows Hello ist nicht eingerichtet, NoKuS sperrt deshalb nicht. Einrichten unter Windows-Einstellungen › Konten › Anmeldeoptionen."));
  }
  const pick = el("select", { style: "width: auto; margin: 0" },
    [[0, "aus"], [1, "nach 1 Minute"], [5, "nach 5 Minuten"], [15, "nach 15 Minuten"], [30, "nach 30 Minuten"]]
      .map(([v, t]) => el("option", { value: String(v) }, t)));
  pick.value = String(ls.minutes);
  pick.addEventListener("change", () => guarded(async () => {
    const minutes = Number(pick.value);
    await invoke("set_lock_minutes", { minutes });
    watchIdle(minutes);
  }));
  return el("label", { class: "setrow static", title: "Sperrt beim Start und ohne Eingabe nach der gewählten Zeit; entsperrt wird mit Windows Hello (Gesicht, Fingerabdruck oder PIN)." },
    el("span", {}, "App-Sperre mit Windows Hello"), pick);
}

function settingsRow(label, value, page) {
  return el("button", { class: "setrow", onclick: () => { state.settingsPage = page; render(); } },
    el("span", {}, label), el("span", { class: "muted" }, value ?? "", " ›"));
}

function actionRow(label, onclick, value = "") {
  return el("button", { class: "setrow", onclick }, el("span", {}, label), el("span", { class: "muted small" }, value));
}

/// Letzte Sicherung dieses Geräts als Text; `due`: älter als 30 Tage oder noch nie.
async function backupState() {
  const last = await call("last_backup").catch(() => null);
  const days = last ? Math.round((new Date(isoToday()) - new Date(last)) / 86400000) : null;
  return { last, due: days === null || days > 30, text: last ? `zuletzt ${dateDe(last)}` : "noch keine" };
}

/// Einstellungen, geordnet nach Häufigkeit im Schulalltag (wie am iPad).
async function renderSettings() {
  if (!state.laender) state.laender = await call("laender");
  const page = state.settingsPage;
  const y = yearId();
  $("#title").textContent = page ? SETTINGS_PAGES[page] : "Einstellungen";
  // Seiten mit Namen (Löschfristen, Papierkorb, „Bitte entscheiden“, Übernahme ins neue Jahr)
  if (state.privacy && ["sync", "retention", "trash", "newyear"].includes(page)) {
    $("#view").replaceChildren(el("div", { class: "empty" }, el("p", {}, "Sichtschutz an – diese Seite zeigt Namen und ist verborgen."),
      el("button", { class: "primary", onclick: () => setPrivacy(false) }, "Sichtschutz beenden")));
    return;
  }
  if (page === "sync") return renderSync();
  if (page === "selfdoc") return renderSelfDoc();
  if (page === "retention") return renderRetention();
  if (page === "setup") return renderSchoolSetup();
  if (page === "notes") return renderNotes();
  if (page === "legal") return renderLegal();
  if (page === "trash") return renderTrash();
  if (page === "snippets") return renderSnippets();
  if (page === "newyear") {
    const last = state.overview.school_years.at(-1);
    const next = last ? await call("next_school_year_suggestion", { school_year_id: last.id }).catch(() => null) : null;
    $("#view").replaceChildren(backBar(), el("div", { class: "list" }, yearForm(next ?? {})));
    return;
  }
  if (page) {
    const block = page === "calendar" ? await calendarBlock(y)
      : page === "periods" ? await periodsBlock(null)
      : page === "timetable" ? await timetableBlock(y)
      : page === "colors" ? await colorsBlock()
      : page === "webuntis" ? await webuntisBlock()
      : page === "gradingkey" ? await gradingKeyBlock()
      : await coursesBlock(y);
    $("#view").replaceChildren(backBar(), el("div", { class: "list" }, block));
    return;
  }
  const o = state.overview;
  const groups = [];
  if (o.demo) {
    groups.push(el("div", { class: "setgroup" }, el("h4", {}, "Beispiel"),
      actionRow("Beispiel beenden", endDemo),
      el("p", { class: "muted small" }, "Im Beispiel sind Abgleich, Sicherung und das Einlesen der Notizen gesperrt. Deine echten Daten bleiben unberührt; „Beispiel beenden“ führt zu ihnen zurück.")));
  }
  if (!y) groups.push(yearForm());
  else groups.push(yearGroup());

  // 1. Am häufigsten: Abgleich mit Kurzstatus
  const mode = { off: "aus", folder: "Cloud-Ordner", wlan: "WLAN" }[o.settings.mode] ?? "";
  if (!o.demo) {
    groups.push(el("div", { class: "setgroup" },
      settingsRow("Abgleich mit iPad und iPhone", o.pairings.length ? `${mode}${o.conflicts ? ` · ${o.conflicts} offen` : ""}` : "nicht gekoppelt", "sync")));
  }

  // 2. Gelegentlich im Schuljahr
  const backup = o.demo ? null : await backupState();
  if (y) {
    groups.push(el("div", { class: "setgroup" }, el("h4", {}, "Im Schuljahr"),
      settingsRow("Lerngruppen und Namen", `${o.courses.length}`, "courses"),
      settingsRow("Stundenplan ändern", "", "timetable"),
      o.demo ? null : actionRow("Sicherung erstellen …", backupDialog, backup?.text ?? ""),
      o.demo ? null : actionRow("Als Dateien exportieren …", archiveDialog),
      o.demo ? null : el("p", { class: "muted small" }, "Erstelle regelmäßig eine Sicherung (mit Passwort verschlüsselt) und lege sie auf einem Dienstspeicher oder USB-Stick ab. „Als Dateien exportieren“ legt alles als Tabellen und Text in eine verschlüsselte ZIP-Datei – lesbar mit jedem Packprogramm, auch ohne NoKuS.")));

    // Unterricht und Ansicht: was NoKuS beim Start zeigt, Themen aus Obsidian
    const start = el("select", { style: "width: auto; margin: 0" }, START_VIEWS.map(([v, label]) => el("option", { value: v }, label)));
    start.value = startViewSetting();
    const startHint = el("p", { class: "muted small" }, START_VIEWS.find(([v]) => v === start.value)?.[2] ?? "");
    start.addEventListener("change", () => {
      localStorage.setItem("startView", start.value);
      startHint.textContent = START_VIEWS.find(([v]) => v === start.value)?.[2] ?? "";
    });
    groups.push(el("div", { class: "setgroup" }, el("h4", {}, "Unterricht und Ansicht"),
      el("label", { class: "setrow static" }, el("span", {}, "Startansicht"), start),
      settingsRow("Thema und Kursbuch", o.settings.notes_folder ? "Ordner gewählt" : "Obsidian-Ordner", "notes"),
      settingsRow("Textbausteine für Kommentare", "", "snippets"),
      settingsRow("Notenschlüssel für Prozente", "", "gradingkey"),
      o.demo ? null : settingsRow("Papierkorb", "", "trash"),
      startHint,
      el("p", { class: "muted small" }, "Unter „Thema und Kursbuch“ wählst du den Ordner mit deinen Stundenentwürfen (Obsidian); NoKuS übernimmt daraus das Thema jeder Stunde.")));

    // 3. Einmal am Anfang
    const years = await call("school_years");
    const sy = years.find((x) => x.id === y);
    groups.push(el("div", { class: "setgroup" },
      settingsRow("Schuljahr einrichten", sy?.label ?? "", "setup"),
      el("p", { class: "muted small" }, "Zeitraum, Bundesland, Ferien und freie Tage, Halbjahre und Quartale, Stundenplan einlesen, WebUntis, Fächerfarben – braucht man meist nur zu Beginn des Schuljahres.")));
  }

  // 4. Datenschutz und Recht
  groups.push(el("div", { class: "setgroup" }, el("h4", {}, "Datenschutz und Recht"),
    settingsRow("Löschfristen", o.retention_due ? `${o.retention_due} fällig` : "", "retention"),
    settingsRow("Selbstdokumentation für die Genehmigung", "", "selfdoc"),
    settingsRow("Rechtsgrundlagen", "", "legal"),
    await lockRow(),
    el("div", { class: "setrow static" }, await pseudonymSwitch()),
    el("p", { class: "muted small" }, "Dauerkürzel (K01, K02 …) je Lerngruppe, um Scans und Korrekturhilfen außerhalb von NoKuS ohne Namen zu führen. Die Liste erscheint im Kurs unter „Mehr …“."),
    el("p", { class: "muted small" }, "Für private Geräte braucht es je nach Land eine Genehmigung der Schulleitung oder eine Anzeige an die Schule; NoKuS erstellt die Anlage dazu. Fristen und Rechtsgrundlagen richten sich nach dem Land des Schuljahres und gelten für das Gymnasium.")));

  // 5. Selten
  // Im Beispiel entfällt die Gruppe; der Hinweis steht oben unter „Beispiel“.
  if (!o.demo) groups.push(el("div", { class: "setgroup" }, el("h4", {}, "Gerät"),
    actionRow("Beispiel ansehen", startDemo),
    actionRow("Sicherung von iPad oder iPhone übernehmen …", () => {
      if (state.overview.school_year && !confirm("Eine Sicherung ersetzt alles auf diesem PC und hebt die Kopplung auf. Fortfahren?")) return;
      pickBackup();
    }),
    // B29: wie am iPad
    actionRow("Daten vom anderen Gerät übernehmen …", () => resetAllDialog(true)),
    actionRow("Alles löschen …", () => resetAllDialog(false)),
    el("p", { class: "muted small" }, "„Beispiel ansehen“ öffnet ein erfundenes Schuljahr zum Ausprobieren oder Vorführen, getrennt von deinen Daten."),
    el("p", { class: "muted small" }, "„Daten vom anderen Gerät übernehmen“ leert diesen PC; danach koppelst du ihn neu, und das andere Gerät schickt alles. Nötig, wenn beide Geräte getrennt eingerichtet wurden."),
    el("p", { class: "muted small" }, "Die Daten auf diesem PC liegen verschlüsselt unter %LOCALAPPDATA%\\NoKuS-Daten; der Schlüssel ist an deine Windows-Anmeldung gebunden.")));

  // Über NoKuS: Marke, Name, Version (ohne Daten), wie am iPad
  const version = await window.__TAURI__.app?.getVersion?.().catch(() => null);
  groups.push(el("div", { class: "setgroup" }, el("h4", {}, "Über NoKuS"),
    el("div", { class: "about" }, markSvg(40),
      el("div", {}, el("div", { class: "wordmark" }, "NoKuS"),
        el("div", { class: "muted small" }, "Noten- und Kurssystem"),
        version ? el("div", { class: "muted small mono" }, `Version ${version}`) : null)),
    // Öffnet nur eine vorausgefüllte Mail im eigenen Mailprogramm (feedback.rs), wie am iPad
    actionRow("Feedback und Wünsche senden", () => invoke("feedback_mail").catch((e) => toast(String(e)))),
    // Lizenzpflichten der mitgelieferten Bausteine (Prüfung Abhängigkeiten 20.12.2026)
    actionRow("Lizenzen und Hinweise", licensesDialog)));
  $("#view").replaceChildren(el("div", { class: "list settings" }, groups));
}

/// „Lizenzen und Hinweise“ (wie am iPad): je Lizenztext eine aufklappbare Gruppe mit Bausteinen,
/// Fassung, Quelle und vollständigem Text. Die Datei `lizenzen.json` erzeugt scripts/lizenzen.sh
/// aus den tatsächlich gebauten Abhängigkeiten; hier wird nur angezeigt.
async function licensesDialog() {
  let data = null;
  try {
    data = await (await fetch("lizenzen.json")).json();
  } catch (_) { /* fehlt die Datei, steht unten der Hinweis */ }
  const list = el("div", { class: "lic-list" });
  const search = el("input", { type: "search", placeholder: "Baustein suchen", "aria-label": "Baustein suchen" });
  const groups = (data?.lizenzen ?? []).map((l) => {
    const names = [...new Set(l.bausteine.map((b) => b.name))];
    const shown = names.slice(0, 3).join(", ") + (names.length > 3 ? ` und ${names.length - 3} weitere` : "");
    const d = el("details", { class: "ov-group" },
      el("summary", {}, el("span", {}, shown), el("span", { class: "muted small" }, l.titel)),
      el("ul", { class: "lic-items" }, l.bausteine.map((b) =>
        el("li", {}, el("span", {}, b.name), el("span", { class: "muted small mono" }, b.version),
          el("span", { class: "muted small" }, b.quelle)))),
      el("pre", {}, l.text));
    d.dataset.find = (l.titel + " " + names.join(" ")).toLowerCase();
    return d;
  });
  list.replaceChildren(...(groups.length ? groups
    : [el("p", {}, "Die Lizenzhinweise fehlen in dieser Fassung. Sie stehen auch im Quelltext der Bausteine.")]));
  search.addEventListener("input", () => {
    const q = search.value.trim().toLowerCase();
    for (const g of groups) g.hidden = q !== "" && !g.dataset.find.includes(q);
  });
  const d = openDialog(...[
    el("h3", {}, "Lizenzen und Hinweise"),
    el("p", { class: "muted small" }, "NoKuS nutzt quelloffene Bausteine. Ihre Lizenzen verlangen, dass diese Hinweise mitgeliefert werden."),
    groups.length ? search : null,
    list,
    el("div", { class: "row" }, el("button", { type: "button", onclick: () => $("#dlg").close() }, "Schließen")),
  ].filter(Boolean));
  d.classList.add("licenses");
  d.addEventListener("close", () => d.classList.remove("licenses"), { once: true });
  if (groups.length) search.focus();
}

/// „Alles löschen“ bzw. „Daten vom anderen Gerät übernehmen“ (B29): leert diesen PC nach
/// Bestätigung mit LÖSCHEN; beim Übernehmen geht es danach zum Koppeln.
function resetAllDialog(join) {
  const word = el("input", { placeholder: "LÖSCHEN", autocomplete: "off" });
  const errP = el("p", { class: "error" });
  const form = el("form", {},
    el("h3", {}, join ? "Daten vom anderen Gerät übernehmen" : "Wirklich alles löschen?"),
    el("p", {}, join
      ? "Alle Daten auf diesem PC werden entfernt. Danach koppelst du ihn mit dem Gerät, dessen Daten bleiben sollen; es schickt beim nächsten Abgleich alles."
      : "Alle Daten auf diesem PC werden entfernt: Lerngruppen, Noten, Notizen, Kopplungen und Einstellungen. Das lässt sich nicht rückgängig machen."),
    el("label", {}, "Zur Bestätigung LÖSCHEN eintippen", word), errP,
    el("div", { class: "row" },
      el("button", { type: "submit", class: "danger" }, join ? "Löschen und koppeln" : "Endgültig löschen"),
      el("button", { type: "button", onclick: () => $("#dlg").close() }, "Abbrechen")));
  form.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    try {
      apply(await invoke("reset_all", { word: word.value }));
      $("#dlg").close();
      if (join) {
        showMain();
        state.view = "settings";
        state.settingsPage = "sync";
        await render();
        startPairing();
      } else {
        // leer: zurück zum Startbildschirm (Schuljahr anlegen, koppeln, Sicherung)
        $("#main").classList.add("hidden");
        $("#start").classList.remove("hidden");
        toast("Alles gelöscht.");
      }
    } catch (e) { errP.textContent = String(e); }
  });
  $("#dlg").replaceChildren(form);
  $("#dlg").showModal();
  word.focus();
}

/// Schuljahr korrigieren (z. B. falscher erster Schultag beim Anlegen). Stunden werden danach
/// abgeglichen; Stunden mit Einträgen bleiben in jedem Fall erhalten.
async function editYearDialog(sy) {
  const second = await call("second_half_start", { school_year_id: sy.id });
  const label = el("input", { value: sy.label, required: true });
  const start = el("input", { type: "date", value: sy.start, required: true });
  const end = el("input", { type: "date", value: sy.end, required: true });
  const half = el("input", { type: "date", value: second ?? "", required: true });
  const err = el("p", { class: "error" });
  const form = el("form", {},
    el("label", {}, "Bezeichnung", label),
    el("label", {}, "Erster Schultag", start),
    el("label", {}, "Letzter Schultag", end),
    el("label", {}, "Beginn 2. Halbjahr", half),
    el("p", { class: "muted small" }, "Ändert sich der Zeitraum, lade danach unter „Ferien und freie Tage“ die Ferien neu. Stunden mit Einträgen bleiben erhalten."),
    err,
    el("div", { class: "row" },
      el("button", { type: "submit", class: "primary" }, "Speichern"),
      el("button", { type: "button", onclick: () => $("#dlg").close() }, "Abbrechen")));
  form.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    try {
      await call("update_school_year", { school_year_id: sy.id, label: label.value.trim(), start: start.value, end: end.value, second_half_start: half.value });
      $("#dlg").close();
      await refresh();
      toast("Schuljahr gespeichert.");
      render();
    } catch (e) {
      err.textContent = String(e);
    }
  });
  openDialog(el("h3", {}, "Schuljahr korrigieren"), form);
}

/// Einmal zu Beginn des Schuljahres: alles, was das Jahr festlegt.
async function renderSchoolSetup() {
  if (!state.laender) state.laender = await call("laender");
  const y = yearId();
  const years = await call("school_years");
  const sy = years.find((x) => x.id === y);
  const o = state.overview;
  $("#view").replaceChildren(backBar(), el("div", { class: "list settings" },
    el("div", { class: "setgroup" }, el("h4", {}, "Schuljahr"),
      el("div", { class: "setrow static" }, el("span", {}, "Schuljahr"), el("span", { class: "muted" }, sy?.label ?? "")),
      el("div", { class: "setrow static" }, el("span", {}, "Zeitraum"), el("span", { class: "muted" }, sy ? `${dateDe(sy.start)} – ${dateDe(sy.end)}` : "")),
      sy && !o.demo ? actionRow("Name, Zeitraum und Halbjahre korrigieren …", () => editYearDialog(sy)) : null,
      sy ? (() => {
        const s = landSelect(sy.land);
        s.style.width = "auto";
        s.style.margin = "0";
        s.addEventListener("change", () => {
          const name = s.options[s.selectedIndex].textContent;
          const back = () => { s.value = sy.land === "NRW" ? "NW" : sy.land; };
          guarded(() => call("land_change_effects", { school_year_id: sy.id, land: s.value }), (fx) => {
            // B8: Stufe und Notenschlüssel hängen am Land – vorher sagen, was sich ändert
            const more = fx.length ? `\n\nAußerdem ändert sich die Rechnung:\n${fx.join("\n")}` : "";
            if (!confirm(`Bundesland auf ${name} ändern? Ferien und gesetzliche Feiertage werden dafür neu geladen; eigene freie Tage bleiben.${more}`)) { back(); return; }
            setLand();
          });
          const setLand = () => guarded(() => call("set_school_year_land", { school_year_id: sy.id, land: s.value }), (c) => {
            toast(`${c.land_name}: ${c.holidays_available ? c.holidays + " Ferienabschnitte, " : "keine Ferien hinterlegt, "}${c.public_holidays} Feiertage.`);
            render();
          });
        });
        return el("label", { class: "setrow static" }, el("span", {}, "Bundesland"), s);
      })() : null,
      sy ? el("p", { class: "muted small" }, landNote(sy.land)) : null),
    el("div", { class: "setgroup" }, el("h4", {}, "Kalender und Stundenplan"),
      settingsRow("Ferien und freie Tage", "", "calendar"),
      settingsRow("Halbjahre und Quartale", "", "periods"),
      settingsRow("Stundenplan (WebUntis, PDF oder Bild, selbst eintragen)", "", "timetable"),
      settingsRow("WebUntis-Kalender", o.webuntis ? "eingetragen" : "", "webuntis")),
    el("div", { class: "setgroup" }, el("h4", {}, "Darstellung"),
      settingsRow("Fächerfarben", "", "colors"))));
}

/// Sicherung erstellen: Passwort zweimal, Speicherort wählen.
function backupDialog() {
  passwordFileDialog({
    title: "Sicherung erstellen",
    hint: "Die Sicherung ist mit diesem Passwort verschlüsselt. Ohne das Passwort lässt sie sich nicht öffnen – auch nicht von dir.",
    // wie MIN_PASSWORD_LEN/MIN_PASSWORD_DISTINCT im Kern (backup.rs, seit 14.12.2026 wie beim Export)
    minLength: 12,
    minDistinct: 6,
    pwHint: "Wähle einen Satz aus vier, fünf Wörtern, den sonst niemand kennt, und bewahre ihn getrennt von der Datei auf.",
    file: `NoKuS-Sicherung ${isoToday()}.nokus-backup`,
    filter: { name: "NoKuS-Sicherung", extensions: ["nokus-backup"] },
    run: async (path, password) => {
      await invoke("export_backup", { path, password });
      return "Sicherung gespeichert.";
    },
  });
}

/// Datei vor App: alles als CSV und Markdown in einer ZIP mit AES-256.
function archiveDialog() {
  passwordFileDialog({
    title: "Als Dateien exportieren",
    hint: "Je Lerngruppe Kursbuch, Notenbücher, Fehlzeiten und Eindrücke, dazu alle Rohdaten – als Tabellen (CSV) und Text (Markdown) in einer ZIP-Datei, verschlüsselt mit diesem Passwort. Öffnen lässt sie sich mit jedem Packprogramm, z. B. 7-Zip, auch ohne NoKuS. Entpackt enthält sie Schülerdaten im Klartext: nur auf einem verschlüsselten Datenträger entpacken und nach der Löschfrist löschen.",
    // ZIP-Verschlüsselung leitet den Schlüssel nur schwach ab: längeres Passwort als bei der
    // Sicherung (Kern prüft dasselbe, archive.rs, Sicherheitsprüfung 14.12.2026, X-1fee3964a9)
    minLength: 12,
    // wie MIN_EXPORT_PASSWORD_DISTINCT im Kern: „aaaaaaaaaaaa“ und „121212121212“ reichen nicht
    minDistinct: 6,
    pwHint: "Wähle einen Satz aus vier, fünf Wörtern, den sonst niemand kennt. Die ZIP-Verschlüsselung schützt schwächer als die Sicherung: Ein kurzes Passwort ließe sich an einer kopierten Datei durchprobieren. Zum Aufbewahren nimm deshalb die Sicherung; die ZIP-Datei ist für die Weitergabe und zum Lesen ohne NoKuS gedacht.",
    file: `NoKuS-Export ${isoToday()}.zip`,
    filter: { name: "ZIP", extensions: ["zip"] },
    run: async (path, password) => {
      const n = await invoke("export_archive", { path, password });
      return `Export gespeichert (${n} Lerngruppen).`;
    },
  });
}

/// Passwort zweimal, Speicherort wählen, `run` ausführen.
function passwordFileDialog({ title, hint, file, filter, run, minLength = 8, minDistinct = 0, pwHint = null }) {
  const pw = el("input", { type: "password", autocomplete: "new-password", required: true, minlength: String(minLength) });
  const pw2 = el("input", { type: "password", autocomplete: "new-password", required: true });
  const errP = el("p", { class: "error" });
  const form = el("form", {},
    el("h3", {}, title),
    el("p", { class: "muted small" }, hint),
    el("label", {}, `Passwort (mindestens ${minLength} Zeichen)`, pw),
    pwHint ? el("p", { class: "muted small" }, pwHint) : null,
    el("label", {}, "Passwort wiederholen", pw2),
    errP,
    el("div", { class: "row" },
      el("button", { type: "submit", class: "primary" }, "Speichern unter …"),
      el("button", { type: "button", onclick: () => $("#dlg").close() }, "Abbrechen")));
  form.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    if ([...pw.value].length < minLength) { errP.textContent = `Mindestens ${minLength} Zeichen.`; return; }
    if (new Set(pw.value).size < minDistinct) {
      errP.textContent = `Das Passwort darf sich nicht nur wiederholen (mindestens ${minDistinct} verschiedene Zeichen).`;
      return;
    }
    if (pw.value !== pw2.value) { errP.textContent = "Die Passwörter stimmen nicht überein."; return; }
    const path = await dialog.save({ defaultPath: file, filters: [filter] });
    if (!path) return;
    try {
      const msg = await run(path, pw.value);
      $("#dlg").close();
      toast(msg);
    } catch (x) { errP.textContent = String(x); }
  });
  openDialog(form);
  pw.focus();
}

// ------------------------------------------------------------ Heute → Stunden (Tag / Woche)

const periodsLabel = (p) => (p.length ? p.join("./") + "." : "–");
const STATUS_DE = { cancelled: "entfällt", moved: "verlegt", special: "Sonderform", held: "gehalten" };
const WEEKDAYS_LONG = ["Sonntag", "Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag"];
const MONTHS = ["Januar", "Februar", "März", "April", "Mai", "Juni", "Juli", "August", "September", "Oktober", "November", "Dezember"];

function parseIso(iso) {
  const [y, m, d] = iso.split("-").map(Number);
  return new Date(y, m - 1, d);
}
function toIso(d) {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}
function addDays(iso, n) {
  const d = parseIso(iso);
  d.setDate(d.getDate() + n);
  return toIso(d);
}
function mondayOf(iso) {
  const d = parseIso(iso);
  const wd = (d.getDay() + 6) % 7;
  d.setDate(d.getDate() - wd);
  return toIso(d);
}
function longDate(iso) {
  const d = parseIso(iso);
  return `${WEEKDAYS_LONG[d.getDay()]}, ${d.getDate()}. ${MONTHS[d.getMonth()]}`;
}
const minutes = (hm) => { const [h, m] = hm.split(":").map(Number); return h * 60 + m; };

/// Wie am iPad: Ist heute kein Unterricht mehr, den nächsten Unterrichtstag zeigen (max. 3 Wochen).
/// Startansicht (gilt je Gerät): [Wert, Bezeichnung, Erklärung]
const START_VIEWS = [
  ["lesson", "Laufende Stunde", "Läuft eine Stunde oder beginnt eine in den nächsten 10 Minuten, öffnet NoKuS sie direkt; sonst die Tagesansicht."],
  ["day", "Tag", "Die Tagesansicht mit dem nächsten Unterrichtstag."],
  ["week", "Woche", "Die Wochenansicht."],
  ["open", "Offen", "„Offen“, wenn etwas ansteht; sonst die Tagesansicht."],
];

function startViewSetting() {
  const v = localStorage.getItem("startView");
  return START_VIEWS.some(([x]) => x === v) ? v : "lesson";
}

/// Beim Start: Ansicht nach der Einstellung wählen (nach startDay).
async function applyStartView() {
  const v = startViewSetting();
  state.view = "today";
  state.mode = v === "week" ? "week" : "day";
  localStorage.setItem("todayMode", state.mode);
  if (v === "lesson") {
    const now = new Date();
    const hm = (d) => `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
    const soon = hm(new Date(now.getTime() + 10 * 60000));
    const l = (await call("lessons_on", { day: isoToday() }))
      .find((x) => x.status !== "cancelled" && x.start <= soon && x.end > hm(now));
    if (l) {
      state.day = l.date;
      state.lesson = l.id;
    }
  } else if (v === "open") {
    const o = await refreshOpenCount();
    if (o?.open) state.view = "open";
  }
}

async function startDay() {
  const now = new Date();
  const hm = `${String(now.getHours()).padStart(2, "0")}:${String(now.getMinutes()).padStart(2, "0")}`;
  let day = isoToday();
  for (let i = 0; i < 21; i++) {
    const open = (await call("lessons_on", { day })).filter((l) => l.status !== "cancelled");
    if (i === 0 ? open.some((l) => l.end > hm) : open.length) {
      state.day = day;
      return;
    }
    day = addDays(day, 1);
  }
  state.day = isoToday();
}

function markers(l) {
  if (state.privacy) return el("span", { class: "markers" }, l.assessments.map((a) => el("span", { class: "badge" }, a)));
  return el("span", { class: "markers" },
    l.assessments.map((a) => el("span", { class: "badge" }, a)),
    l.impressions ? el("span", { class: "pos small mono", title: `${l.impressions} Eindrücke erfasst` }, `✓ ${l.impressions}`) : null,
    l.absent ? el("span", { class: "neg small mono", title: `${l.absent} fehlen` }, `✗ ${l.absent}`) : null);
}

function dayNav(step, label) {
  const pick = el("input", { type: "date", value: state.day, class: "datepick" });
  pick.addEventListener("change", () => { if (pick.value) { state.day = pick.value; render(); } });
  return el("div", { class: "row daynav" },
    el("button", { onclick: () => { state.day = addDays(state.day, -step); render(); }, title: "zurück" }, "‹"),
    pick,
    el("button", { onclick: () => { state.day = addDays(state.day, step); render(); }, title: "weiter" }, "›"),
    el("button", { class: "ghost", onclick: () => { state.day = isoToday(); render(); } }, "Heute"),
    el("strong", { class: "daytitle" }, label),
    el("span", { class: "muted kw" }, `KW ${isoWeek(state.day)}`));
}

async function renderToday() {
  state.day ??= isoToday();
  if (state.lesson) {
    $("#title").textContent = "Stunde";
    const roster = await rosterView(state.lesson);
    $("#view").replaceChildren(el("div", { class: "list" },
      el("div", { class: "backbar" }, el("button", { class: "ghost", onclick: () => { state.lesson = null; render(); } }, `‹ ${state.mode === "week" ? "Woche" : longDate(state.day)}`)),
      roster));
    markNav();
    return;
  }
  $("#title").textContent = "Stunden";
  if (state.mode === "week") return renderWeek();
  const [lessons] = await Promise.all([call("lessons_on", { day: state.day }), loadWebUntis(false)]);
  const parts = [dayNav(1, longDate(state.day))];
  const wu = state.privacy ? null : webuntisSection();
  if (wu) parts.push(wu);
  if (state.overview.conflicts && !state.privacy) {
    parts.push(el("div", { class: "item" }, el("div", { class: "h" }, "Abgleich"),
      el("button", { class: "linkrow", onclick: () => { state.view = "settings"; state.settingsPage = "sync"; render(); } },
        `${state.overview.conflicts} Einträge: bitte entscheiden oder Hinweise ansehen ›`)));
  }
  if (state.overview.retention_due && !state.privacy) {
    const sy = (await call("school_years").catch(() => [])).find((x) => x.id === yearId());
    const rule = await call("retention_rule", { land: sy?.land ?? "NRW" }).catch(() => ({ norm: "§ 9 Abs. 2 VO-DV I" }));
    parts.push(el("div", { class: "item" }, el("div", { class: "h" }, "Datenschutz"),
      el("button", { class: "linkrow neg", onclick: () => { state.view = "settings"; state.settingsPage = "retention"; render(); } },
        `Löschfrist erreicht: ${state.overview.retention_due} Personen – jetzt löschen ›`),
      el("p", { class: "muted small" }, `${rule.norm} – die Daten müssen jetzt gelöscht werden.`)));
  }
  const dl = state.privacy ? null : await deadlinesLine();
  if (dl) parts.push(dl);
  // Erinnerung an die Sicherung: ohne sie ist ein verlorenes Gerät ein Totalverlust
  if (!state.privacy && !state.overview.demo && state.overview.courses?.length) {
    const b = await backupState();
    if (b.due) {
      parts.push(el("div", { class: "item" }, el("div", { class: "h" }, "Sicherung"),
        el("button", { class: "linkrow", onclick: backupDialog },
          b.last ? `Letzte Sicherung am ${dateDe(b.last)} – jetzt sichern ›` : "Noch keine Sicherung auf diesem PC – jetzt sichern ›"),
        el("p", { class: "muted small" }, "Leg die Sicherung auf einem Dienstspeicher oder USB-Stick ab. Der Abgleich mit dem iPad ersetzt keine Sicherung.")));
    }
  }
  parts.push(el("div", { class: "item" },
    lessons.length ? lessons.map((l) => el("button", {
      class: `lessonrow${l.status === "cancelled" || l.status === "moved" ? " cancel" : ""}`, onclick: () => { state.lesson = l.id; render(); },
      oncontextmenu: (e) => lessonMenu(e, l, () => { state.lesson = l.id; render(); }),
    },
      el("span", { class: "per mono" }, periodsLabel(l.periods)),
      el("span", { class: "what" },
        el("strong", {}, subjectDot(l.course_label), l.course_label),
        el("span", { class: "muted small" }, `${l.start}–${l.end} · ${l.room}`),
        l.topic ? el("span", { class: "small topic" }, l.topic) : null),
      markers(l),
      l.status !== "planned" ? el("span", { class: "neg small" }, [STATUS_DE[l.status] ?? l.status, l.status_note].filter(Boolean).join(" · ")) : null))
      : el("p", { class: "muted" }, "An diesem Tag hast du keinen Unterricht."),
    lessons.length ? el("p", { class: "muted small" }, "Rechtsklick auf eine Stunde: entfällt, verlegen, Thema, nichts einzutragen.") : null,
    state.privacy ? null : el("div", { class: "row" }, el("button", { class: "ghost", onclick: () => lessonTimeDialog(null, { date: state.day }) }, "+ Zusatzstunde …"))));
  $("#view").replaceChildren(el("div", { class: "list" }, parts));
}

// ------------------------------------------------------------ Schnellaktionen an einer Stunde (Rechtsklick)

function closeLessonMenu() {
  document.querySelector(".ctxmenu")?.remove();
}
document.addEventListener("click", closeLessonMenu);
document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeLessonMenu(); });
window.addEventListener("blur", closeLessonMenu);

/// Menü wie am iPad (langer Druck): öffnen, entfällt/zurücknehmen, Sonderform, Thema, leer lassen, nichts einzutragen.
function lessonMenu(ev, l, open) {
  ev.preventDefault();
  closeLessonMenu();
  const done = () => { refreshOpenCount(); return render(); };
  const act = (fn) => () => { closeLessonMenu(); guarded(fn, done); };
  const past = l.date <= isoToday();
  const items = [["Stunde öffnen", () => { closeLessonMenu(); open(); }]];
  if (l.status === "moved") {
    // verlegt: Einträge stehen in der neuen Stunde
  } else if (l.status === "cancelled") {
    items.push(["Entfall zurücknehmen", act(() => call("set_lesson_status", { lesson_id: l.id, status: "planned", note: null }))]);
  } else {
    items.push(["Fällt aus …", () => { closeLessonMenu(); lessonTextDialog(l, "cancel"); }]);
    items.push(["Verlegen …", () => { closeLessonMenu(); lessonTimeDialog(l, l); }]);
    if (!l.impressions && !l.absent && !l.topic) {
      items.push(["Zusatzstunde löschen", () => {
        closeLessonMenu();
        if (confirm(`${l.course_label} am ${dateDe(l.date)} ${l.start} löschen?`)) guarded(() => call("delete_lesson", { lesson_id: l.id }), done);
      }]);
    }
    items.push(l.status === "special"
      ? ["Normale Stunde", act(() => call("set_lesson_status", { lesson_id: l.id, status: "planned", note: null }))]
      : ["Sonderform (Exkursion, Klausur …)", act(() => call("set_lesson_status", { lesson_id: l.id, status: "special", note: "Sonderform" }))]);
    items.push([l.topic ? "Thema ändern …" : "Thema eintragen …", () => { closeLessonMenu(); lessonTextDialog(l, "topic"); }]);
    if (!l.topic && past) items.push(["Thema leer lassen", act(() => call("set_no_topic", { lesson_id: l.id, on: true, today: isoToday() }))]);
    if (past && !l.impressions && !l.absent) items.push(["Nichts einzutragen", act(() => call("set_nothing_to_record", { lesson_id: l.id, on: true, today: isoToday() }))]);
  }
  const menu = el("div", { class: "ctxmenu", role: "menu" },
    el("div", { class: "muted small ctxhead" }, `${l.course_label} · ${dateDe(l.date)} ${l.start}`),
    items.map(([t, f]) => el("button", { role: "menuitem", onclick: (e) => { e.stopPropagation(); f(); } }, t)));
  document.body.append(menu);
  const r = menu.getBoundingClientRect();
  menu.style.left = `${Math.min(ev.clientX, window.innerWidth - r.width - 8)}px`;
  menu.style.top = `${Math.min(ev.clientY, window.innerHeight - r.height - 8)}px`;
  menu.querySelector("button")?.focus();
}

/// Grund für den Entfall oder Thema der Stunde.
function lessonTextDialog(l, kind) {
  const topic = kind === "topic";
  const input = el("input", { type: "text", value: topic ? l.topic : "", placeholder: topic ? "Thema" : "Grund (optional)", style: "width: 100%" });
  const save = () => guarded(() => topic
    ? call("set_topic", { lesson_id: l.id, topic: input.value })
    : call("set_lesson_status", { lesson_id: l.id, status: "cancelled", note: input.value.trim() || null }),
  () => { $("#dlg").close(); refreshOpenCount(); return render(); });
  input.addEventListener("keydown", (k) => { if (k.key === "Enter") { k.preventDefault(); save(); } });
  openDialog(
    el("h3", {}, topic ? "Thema der Stunde" : "Stunde fällt aus"),
    el("p", { class: "muted small" }, `${l.course_label} · ${dateDe(l.date)} · ${l.start}–${l.end}`),
    input,
    el("div", { class: "row" },
      el("button", { class: topic ? "primary" : "danger", onclick: save }, topic ? "Sichern" : "Entfällt"),
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")));
  input.focus();
}

/// Zusatzstunde anlegen (`l` leer) oder Stunde verlegen. `pre`: Vorbelegung (date, start, end, course_id).
function lessonTimeDialog(l, pre) {
  const moving = !!l;
  const course = el("select", {}, state.courses.map((c) => el("option", { value: c.id }, c.label)));
  if (pre.course_id) course.value = pre.course_id;
  const day = el("input", { type: "date", value: pre.date ?? state.day });
  const start = el("input", { type: "time", value: pre.start ?? "08:00" });
  const end = el("input", { type: "time", value: pre.end ?? "09:30" });
  const periods = el("input", { type: "text", value: (l?.periods ?? []).join(", "), placeholder: "z. B. 3, 4" });
  const room = el("input", { type: "text", value: pre.room ?? "" });
  const note = el("input", { type: "text", placeholder: "z. B. Nachholstunde, Vertretung" });
  const errP = el("p", { class: "error" });
  const save = async () => {
    try {
      if (moving) {
        await call("move_lesson", { lesson_id: l.id, day: day.value, start: start.value, end: end.value });
        toast("Verlegt – Einträge und Thema sind mitgegangen.");
      } else {
        const p = periods.value.split(/[ ,;]+/).map(Number).filter((n) => n > 0);
        await call("add_lesson", { course_id: course.value, day: day.value, start: start.value, end: end.value, periods: p, room: room.value, note: note.value || null });
        toast("Zusatzstunde angelegt.");
        await pre.onSaved?.();
      }
      $("#dlg").close(); refreshOpenCount(); render();
    } catch (e) { errP.textContent = String(e); }
  };
  openDialog(
    el("h3", {}, moving ? "Stunde verlegen" : "Zusatzstunde anlegen"),
    moving ? el("p", { class: "muted small" }, `${l.course_label} · bisher ${dateDe(l.date)} · ${l.start}–${l.end}`) : el("label", {}, "Lerngruppe", course),
    el("div", { class: "row" }, el("label", {}, "Tag", day), el("label", {}, "von", start), el("label", {}, "bis", end)),
    moving ? null : el("div", { class: "row" }, el("label", {}, "Stunden (Nr.)", periods), el("label", {}, "Raum", room)),
    moving ? null : el("label", {}, "Hinweis", note),
    el("p", { class: "muted small" }, moving
      ? "Fehlen, Eindrücke, Merker und Thema gehen in die Stunde am neuen Termin. Die alte Stunde bleibt als „verlegt“ stehen, damit der Stundenplan sie nicht neu anlegt."
      : "Für Nachhol-, Vertretungs- oder Zusatzstunden. Ein späterer Stundenplanwechsel lässt sie stehen."),
    errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: save }, moving ? "Verlegen" : "Anlegen"),
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")));
}

/// Woche im Untis-Raster wie am iPad: Spalten Mo–Fr, Höhe nach Uhrzeit, entfallene gestrichelt.
/// Spuren für Überschneidungen (wie am iPad): id → [Spur, Zahl der Spuren].
/// Einträge mit id, wd (0 = Montag), start, end.
function weekLanes(all) {
  const lanes = new Map();
  for (let d = 0; d < 5; d++) {
    const items = all.filter((l) => l.wd === d).sort((a, b) => minutes(a.start) - minutes(b.start));
    const ends = [];
    const laneOf = new Map();
    for (const l of items) {
      let lane = ends.findIndex((e) => e <= minutes(l.start));
      if (lane < 0) { lane = ends.length; ends.push(0); }
      ends[lane] = minutes(l.end);
      laneOf.set(l.id, lane);
    }
    for (const l of items) {
      const over = items.filter((o) => minutes(o.start) < minutes(l.end) && minutes(o.end) > minutes(l.start));
      lanes.set(l.id, [laneOf.get(l.id), Math.max(...over.map((o) => laneOf.get(o.id))) + 1]);
    }
  }
  return lanes;
}

async function renderWeek() {
  const monday = mondayOf(state.day);
  const days = [0, 1, 2, 3, 4].map((i) => addDays(monday, i));
  const all = (await Promise.all(days.map((d) => call("lessons_on", { day: d })))).flatMap((ls, i) => ls.map((l) => ({ ...l, wd: i })));
  const friday = parseIso(days[4]);
  const parts = [dayNav(7, `Woche ${parseIso(monday).getDate()}.${parseIso(monday).getMonth() + 1}. – ${friday.getDate()}.${friday.getMonth() + 1}.`)];
  if (!all.length) {
    parts.push(el("p", { class: "empty" }, "Kein Unterricht in dieser Woche – Ferien, Feiertage oder noch kein Stundenplan."));
    $("#view").replaceChildren(el("div", { class: "list" }, parts));
    return;
  }
  const PER_MIN = 1.25, AXIS = 52, HEAD = 28;
  const from = Math.min(...all.map((l) => minutes(l.start))) - 5;
  const to = Math.max(...all.map((l) => minutes(l.end))) + 5;
  const lanes = weekLanes(all);
  const grid = el("div", { class: "week", style: `height: ${HEAD + (to - from) * PER_MIN + 8}px` });
  days.forEach((d, i) => {
    const dt = parseIso(d);
    grid.append(el("div", { class: `whead${d === isoToday() ? " today" : ""}`, style: `left: calc(${AXIS}px + (100% - ${AXIS}px) * ${i / 5}); width: calc((100% - ${AXIS}px) / 5)` },
      `${WEEKDAYS_LONG[dt.getDay()].slice(0, 2)}. ${String(dt.getDate()).padStart(2, "0")}.${String(dt.getMonth() + 1).padStart(2, "0")}.`));
  });
  const times = [...new Set(all.filter((l) => l.status !== "cancelled").flatMap((l) => [l.start, l.end]))].sort();
  for (const t of times) {
    const y = HEAD + (minutes(t) - from) * PER_MIN;
    grid.append(el("div", { class: "wtime mono", style: `top: ${y - 7}px; width: ${AXIS - 6}px` }, t));
    grid.append(el("div", { class: "wline", style: `top: ${y}px; left: ${AXIS}px` }));
  }
  for (const l of all) {
    const [lane, count] = lanes.get(l.id);
    const top = HEAD + (minutes(l.start) - from) * PER_MIN + 1;
    const h = Math.max(18, (minutes(l.end) - minutes(l.start)) * PER_MIN) - 3;
    const col = `(100% - ${AXIS}px) / 5`;
    const sub = l.status === "planned"
      ? [...l.assessments, l.impressions ? `✓ ${l.impressions}` : "", l.absent ? `✗ ${l.absent}` : ""].filter(Boolean).join(" · ")
      : STATUS_DE[l.status] ?? l.status;
    grid.append(el("button", {
      class: `wcard${l.status === "cancelled" ? " cancel" : ""}`,
      style: `--c: ${colorFor(l.course_label) ?? "var(--accent)"}; top: ${top}px; height: ${h}px; left: calc(${AXIS}px + ${col} * ${l.wd} + ${col} / ${count} * ${lane} + 3px); width: calc(${col} / ${count} - 6px)`,
      title: `${l.course_label} · ${l.start}–${l.end} · ${l.room}${l.topic ? " · " + l.topic : ""}`,
      onclick: () => { state.day = days[l.wd]; state.lesson = l.id; render(); },
      oncontextmenu: (e) => lessonMenu(e, l, () => { state.day = days[l.wd]; state.lesson = l.id; render(); }),
    }, el("strong", {}, l.course_label), sub ? el("span", { class: "sub" }, sub) : null, l.room ? el("span", { class: "room" }, l.room) : null));
  }
  parts.push(grid);
  $("#view").replaceChildren(el("div", { class: "list" }, parts));
}
