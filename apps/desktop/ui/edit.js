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

// ------------------------------------------------------------ Einrichtung

async function renderSetup() {
  const y = yearId();
  const blocks = [];
  if (!y) {
    blocks.push(yearForm());
  } else {
    blocks.push(await periodsBlock(null));
    blocks.push(await calendarBlock(y));
    blocks.push(await timetableBlock(y));
    blocks.push(await coursesBlock(y));
  }
  $("#view").replaceChildren(el("div", { class: "list" }, blocks));
}

function yearForm() {
  const now = new Date();
  const y0 = now.getMonth() >= 6 ? now.getFullYear() : now.getFullYear() - 1;
  const label = el("input", { value: `${y0}/${String(y0 + 1).slice(2)}`, required: true });
  const start = el("input", { type: "date", value: `${y0}-08-01`, required: true });
  const end = el("input", { type: "date", value: `${y0 + 1}-07-31`, required: true });
  const second = el("input", { type: "date", value: `${y0 + 1}-02-01`, required: true });
  const form = el("form", {},
    el("label", {}, "Bezeichnung", label),
    el("label", {}, "Beginn", start),
    el("label", {}, "Ende", end),
    el("label", {}, "Beginn 2. Halbjahr", second),
    el("button", { type: "submit", class: "primary" }, "Schuljahr anlegen"));
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    guarded(async () => {
      const sy = await call("create_school_year", { label: label.value, start: start.value, end: end.value, second_half_start: second.value, land: "NW" });
      const c = await call("load_official_calendar", { school_year_id: sy.id });
      toast(c.holidays_available ? `Schuljahr angelegt: ${c.holidays} Ferienabschnitte, ${c.public_holidays} Feiertage.` : `Schuljahr angelegt, ${c.public_holidays} Feiertage. Ferien für dieses Jahr sind nicht hinterlegt.`);
    }, async () => { await refresh(); render(); });
  });
  return section("Schuljahr anlegen",
    el("p", { class: "small" }, "Am einfachsten koppelst du den PC mit dem iPad und holst die Einrichtung von dort. Hier legst du ein Schuljahr neu an, wenn du am PC beginnst."),
    form);
}

/// Halbjahre und Quartale – schulweit (`course` = null) oder für eine Lerngruppe.
async function periodsBlock(course) {
  const p = course ? await call("periods", { course_id: course.id }) : await call("school_periods", { school_year_id: yearId() });
  const f = {};
  const inp = (k, v) => (f[k] = el("input", { type: "date", value: v ?? "" }));
  const form = el("form", {},
    el("div", { class: "grid2" },
      el("label", {}, "1. Halbjahr von", inp("h1s", p.half1_start)), el("label", {}, "bis", inp("h1e", p.half1_end)),
      el("label", {}, "2. Halbjahr von", inp("h2s", p.half2_start)), el("label", {}, "bis", inp("h2e", p.half2_end)),
      el("label", {}, "Ende 1. Quartal (optional)", inp("q1", p.q1_end)), el("label", {}, "Ende 3. Quartal (optional)", inp("q3", p.q3_end))),
    el("div", { class: "row" },
      el("button", { type: "submit", class: "primary" }, "Speichern"),
      course && p.course_specific && el("button", { type: "button", onclick: () => guarded(() => call("clear_course_periods", { course_id: course.id }), () => { $("#dlg").close(); render(); }) }, "Wieder wie die Schule")));
  form.addEventListener("submit", (ev) => {
    ev.preventDefault();
    guarded(() => call("set_periods", {
      school_year_id: yearId(), course_id: course ? course.id : null,
      half1_start: f.h1s.value, half1_end: f.h1e.value, half2_start: f.h2s.value, half2_end: f.h2e.value,
      q1_end: f.q1.value || null, q3_end: f.q3.value || null,
    }), () => { toast("Zeiträume gespeichert."); if (course) $("#dlg").close(); render(); });
  });
  return section(course ? `Zeiträume · ${course.label}${p.course_specific ? "" : " (wie die Schule)"}` : "Halbjahre und Quartale", form);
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
  return section("Ferien und freie Tage",
    el("table", { class: "plain" }, el("tbody", {}, entries.map((e) => el("tr", {},
      el("td", {}, e.start === e.end ? dateDe(e.start) : `${dateDe(e.start)} – ${dateDe(e.end)}`),
      el("td", {}, e.label), el("td", { class: "muted small" }, KIND_DE[e.kind] ?? e.kind),
      el("td", {}, el("button", { class: "ghost", onclick: () => guarded(() => call("remove_calendar_entry", { school_year_id: y, entry_id: e.id }), render) }, "Entfernen")))))),
    sugg.length ? el("p", { class: "small" }, "Vorschläge für bewegliche Ferientage: ",
      sugg.map((s) => el("button", { onclick: () => guarded(() => call("add_free_day", { school_year_id: y, day: s.day, label: s.label, pedagogical: false }), render) }, `${dateDe(s.day)} ${s.label}`))) : null,
    form,
    el("button", { onclick: () => guarded(() => call("load_official_calendar", { school_year_id: y }), (c) => { toast(`${c.holidays} Ferienabschnitte, ${c.public_holidays} Feiertage geladen.`); render(); }) }, "Ferien und Feiertage NRW neu laden"));
}

async function timetableBlock(y) {
  const versions = await call("timetables", { school_year_id: y });
  return section("Stundenplan",
    versions.length
      ? el("p", { class: "small" }, versions.map((v) => `ab ${dateDe(v.valid_from)}: ${v.slots.length} Stunden je Woche`).join(" · "))
      : el("p", { class: "small" }, "Noch kein Stundenplan."),
    el("button", { onclick: () => importTimetable(y) }, "Stundenplan aus WebUntis (.ics) einlesen …"),
    el("p", { class: "muted small" }, "In WebUntis: Mein Stundenplan → Export als iCal. Danach prüfst du, welche Einträge Unterricht sind."));
}

async function importTimetable(y) {
  const path = await dialog.open({ multiple: false, filters: [{ name: "Kalender", extensions: ["ics"] }] });
  if (!path) return;
  const text = await guarded(() => invoke("read_text", { path }));
  if (text === null) return;
  const from = el("input", { type: "date", value: isoToday() });
  let proposals = [];
  const box = el("div");
  const load = async () => {
    proposals = await guarded(() => call("preview_timetable", { ics_text: text, valid_from: from.value })) ?? [];
    box.replaceChildren(el("table", { class: "plain" }, el("tbody", {}, proposals.map((p, i) => {
      const on = el("input", { type: "checkbox", "data-i": i });
      on.checked = !p.skip_reason;
      const lab = el("input", { value: p.course_label, "data-l": i });
      return el("tr", {}, el("td", {}, on), el("td", {}, `${WEEKDAYS[p.weekday]} ${p.start}–${p.end}`),
        el("td", {}, lab), el("td", { class: "muted small" }, p.room), el("td", { class: "muted small" }, p.skip_reason ?? ""));
    }))));
  };
  from.addEventListener("change", load);
  await load();
  const errP = el("p", { class: "error" });
  openDialog(el("h3", {}, "Stundenplan einlesen"), el("label", {}, "Gültig ab", from), box, errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: async () => {
        const assignments = proposals.map((p, i) => ({ p, i }))
          .filter(({ i }) => box.querySelector(`[data-i="${i}"]`).checked)
          .map(({ p, i }) => ({ course_label: box.querySelector(`[data-l="${i}"]`).value.trim(), weekday: p.weekday, start: p.start, end: p.end, periods: p.periods, pattern: p.pattern, room: p.room }))
          .filter((a) => a.course_label);
        try {
          const s = await call("apply_timetable", { school_year_id: y, valid_from: from.value, assignments });
          $("#dlg").close();
          toast(`Stundenplan übernommen: ${s.added} Stunden neu, ${s.kept} behalten, ${s.removed} entfernt${s.to_review ? `, ${s.to_review} zu prüfen` : ""}.`);
          await refresh();
          render();
        } catch (e) { errP.textContent = String(e); }
      } }, "Übernehmen"),
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")));
}

async function coursesBlock(y) {
  const courses = await call("courses", { school_year_id: y });
  courses.sort((a, b) => (sortKey(a.label) < sortKey(b.label) ? -1 : 1));
  return section("Lerngruppen und Namen",
    courses.length ? el("div", { class: "row" }, courses.map((c) => el("button", { onclick: () => membersDialog(c) }, c.label))) : el("p", { class: "small" }, "Lerngruppen entstehen mit dem Stundenplan."),
    el("p", { class: "muted small" }, "Lerngruppe anklicken: Namen einfügen, umbenennen, Austritt eintragen."));
}

function sortKey(label) {
  const f = label.split(" ")[0].toUpperCase();
  if (f === "EF") return "1" + label; if (f === "Q1") return "2" + label; if (f === "Q2") return "3" + label;
  const n = parseInt(f, 10);
  return isNaN(n) ? "4" + label : "0" + String(n).padStart(2, "0") + label;
}

async function membersDialog(c) {
  const list = await guarded(() => call("memberships", { course_id: c.id }));
  if (!list) return;
  const errP = el("p", { class: "error" });
  const rows = list.map((m) => {
    const last = el("input", { value: m.last_name });
    const first = el("input", { value: m.first_name });
    return el("tr", {},
      el("td", {}, last), el("td", {}, first),
      el("td", { class: "muted small" }, m.valid_to ? `bis ${dateDe(m.valid_to)}` : `seit ${dateDe(m.valid_from)}`),
      el("td", {},
        el("button", { class: "ghost", onclick: async () => { try { await call("rename_person", { person_id: m.person_id, last_name: last.value, first_name: first.value }); toast("Gespeichert."); } catch (e) { errP.textContent = String(e); } } }, "Speichern"),
        !m.valid_to && el("button", { class: "ghost", onclick: async () => {
          const day = prompt("Letzter Tag in der Lerngruppe (JJJJ-MM-TT):", isoToday());
          if (!day) return;
          try { await call("end_membership", { course_id: c.id, person_id: m.person_id, last_day: day }); $("#dlg").close(); membersDialog(c); } catch (e) { errP.textContent = String(e); }
        } }, "Austritt …")));
  });
  const names = el("textarea", { rows: 6, placeholder: "Namen einfügen, eine Person je Zeile (z. B. aus der Klassenliste)" });
  const lastFirst = el("input", { type: "checkbox" });
  lastFirst.checked = true;
  const from = el("input", { type: "date", value: isoToday() });
  openDialog(
    el("h3", {}, `${c.label} · Namen`),
    el("div", { class: "scroll" }, el("table", { class: "plain" }, el("tbody", {}, rows))),
    el("h4", {}, "Personen hinzufügen"),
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

// ------------------------------------------------------------ Unterrichtstag

async function renderDay() {
  state.day ??= isoToday();
  const pick = el("input", { type: "date", value: state.day });
  pick.addEventListener("change", () => { state.day = pick.value; state.lesson = null; render(); });
  const lessons = await call("lessons_on", { day: state.day });
  const list = el("div", { class: "lessons" }, lessons.length ? lessons.map((l) => el("button", {
    class: `lesson-btn${state.lesson === l.id ? " on" : ""}${l.status === "cancelled" ? " cancel" : ""}`,
    onclick: () => { state.lesson = l.id; render(); },
  }, el("strong", {}, `${l.start} ${l.course_label}`), el("span", { class: "muted small" }, ` ${l.room}${l.topic ? " · " + l.topic : ""}`))) : el("p", { class: "muted" }, "An diesem Tag kein Unterricht."));
  const parts = [el("div", { class: "row" }, el("label", {}, "Tag ", pick)), list];
  if (state.lesson) parts.push(await rosterView(state.lesson));
  $("#view").replaceChildren(el("div", { class: "list" }, parts));
}

async function rosterView(lessonId) {
  const r = await call("roster", { lesson_id: lessonId });
  const l = r.lesson;
  const refreshRoster = () => render();
  const att = { present: "da", absent: "fehlt", late: "verspätet" };
  const rows = r.entries.map((e) => el("tr", {},
    el("td", { class: "name" }, `${e.last_name}, ${e.first_name}`),
    el("td", {}, el("button", { class: `att ${e.attendance}`, onclick: () => guarded(() => call("cycle_attendance", { lesson_id: l.id, person_id: e.person_id, late_minutes: 5 }), refreshRoster) },
      att[e.attendance] ?? e.attendance, e.attendance === "late" && e.late_minutes ? ` ${e.late_minutes}′` : "")),
    el("td", { class: "imp" }, ["++", "+", "o", "-", "--"].map((v) => el("button", {
      class: e.impression === v ? "on" : "", disabled: e.attendance === "absent",
      onclick: () => guarded(() => call("set_impression", { lesson_id: l.id, person_id: e.person_id, value: e.impression === v ? null : v, comment: null }), refreshRoster),
    }, minus(v)))),
    el("td", {}, [["homework_missing", "HA"], ["material_missing", "Mat."]].map(([k, t]) => el("button", {
      class: e.marks.includes(k) ? "on" : "",
      onclick: () => guarded(() => call("toggle_mark", { lesson_id: l.id, person_id: e.person_id, kind: k }), refreshRoster),
    }, t))),
    el("td", { class: "muted small" }, e.history.slice(-5).map(minus).join(" "))));
  return section(`${l.course_label} · ${dateDe(l.date)} ${l.start}–${l.end}`,
    el("div", { class: "row" },
      l.status === "cancelled"
        ? el("button", { onclick: () => guarded(() => call("set_lesson_status", { lesson_id: l.id, status: "planned", note: null }), refreshRoster) }, "Entfall zurücknehmen")
        : el("button", { onclick: () => guarded(() => call("set_lesson_status", { lesson_id: l.id, status: "cancelled", note: prompt("Grund (optional):") || null }), refreshRoster) }, "Stunde entfällt"),
      l.topic ? el("span", { class: "small" }, `Thema: ${l.topic}`) : null),
    l.status === "cancelled" ? el("p", { class: "muted" }, `Entfällt${l.status_note ? ": " + l.status_note : ""}.`) :
      el("table", {}, el("thead", {}, el("tr", {}, el("th", { class: "name" }, "Name"), el("th", {}, "Anwesenheit"), el("th", {}, "Eindruck"), el("th", {}, "Vermerke"), el("th", {}, "zuletzt"))),
        el("tbody", {}, rows)),
    el("p", { class: "muted small" }, "Anwesenheit anklicken: da → fehlt → verspätet. Eindruck erneut anklicken entfernt ihn."));
}

// ------------------------------------------------------------ Fehlzeiten entschuldigen

async function absenceDetail(row) {
  const p = await call("periods", { course_id: state.course.id });
  const [start, end] = state.half === 1 ? [p.half1_start, p.half1_end] : [p.half2_start, p.half2_end];
  const entries = await call("absence_entries", { course_id: state.course.id, person_id: row.person, start, end });
  const d = $("#detail");
  d.classList.remove("hidden");
  const opts = [["open", "offen"], ["yes", "entschuldigt"], ["no", "unentschuldigt"]];
  d.replaceChildren(
    el("h3", {}, `${row.first_name} ${row.last_name}`),
    el("p", { class: "muted small" }, `Fehlzeiten ${state.half}. Halbjahr`),
    entries.length ? el("table", { class: "plain" }, el("tbody", {}, entries.map((e) => {
      const sel = el("select", {}, opts.map(([v, t]) => el("option", { value: v }, t)));
      sel.value = e.excused;
      sel.addEventListener("change", () => guarded(() => call("set_excused", { lesson_id: e.lesson_id, person_id: row.person, excused: sel.value }), () => renderAbsences().then(() => absenceDetail(row))));
      return el("tr", {}, el("td", {}, `${dateDe(e.date)} ${e.start}`), el("td", { class: "muted small" }, `${e.periods} Std.`), el("td", {}, sel));
    }))) : el("p", {}, "Keine Fehlzeiten."),
    el("p", { class: "note" }, "Gründe und Atteste speichert NoKuS nicht."),
    el("button", { class: "ghost", onclick: closeDetail }, "Schließen"));
}

// ------------------------------------------------------------ Fristen mit „erledigt“

async function renderDeadlinesEdit() {
  const items = await call("deadlines", { school_year_id: yearId(), today: isoToday() });
  if (!items.length) {
    $("#view").replaceChildren(el("p", { class: "empty" }, "Keine Fristen im aktuellen Halbjahr."));
    return;
  }
  const kind = { mahnung: "Mahnung", vermerk: "Zeugnisvermerk prüfen", rueckmeldung: "Quartalsrückmeldung" };
  const groups = new Map();
  for (const i of items) {
    const k = `${i.course_label}|${i.kind}`;
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(i);
  }
  const blocks = [...groups.values()].map((g) => {
    const first = g[0];
    const open = g.filter((i) => !i.done_on);
    const over = open.length && first.days_left < 0;
    return el("div", { class: "item" },
      el("div", { class: "h" }, `${kind[first.kind] ?? first.kind} · ${first.course_label}`,
        open.length === 0 ? el("span", { class: "badge done" }, "alle erledigt")
          : over ? el("span", { class: "badge over" }, `Frist ${dateDe(first.deadline)} überschritten`)
          : el("span", { class: "badge" }, `Frist ${dateDe(first.deadline)}`)),
      g.map((i) => el("div", { class: "row person" },
        el("span", {}, `${i.last_name}, ${i.first_name}`, i.kind !== "rueckmeldung" ? el("span", { class: "muted small" }, ` (${minus(i.current)}${i.first_half ? ", Hj. " + minus(i.first_half) : ""})`) : null),
        i.done_on
          ? el("button", { class: "ghost", onclick: () => guarded(() => call("remove_warning", { course_id: i.course_id, person_id: i.person_id, half: i.half, kind: i.kind }), render) }, `erledigt ${dateDe(i.done_on)} – zurücknehmen`)
          : el("button", { onclick: () => guarded(() => call("record_warning", { course_id: i.course_id, person_id: i.person_id, half: i.half, kind: i.kind, done_on: isoToday() }), render) }, "erledigt"))),
      el("div", { class: "muted small" }, `NRW · ${first.norm}`));
  });
  $("#view").replaceChildren(el("div", { class: "list" }, blocks, el("p", { class: "note" }, "NoKuS erinnert nur und vermerkt, dass du benachrichtigt hast – den Brief schreibst du selbst.")));
}

// ------------------------------------------------------------ Gewichte und Vorlage des Notenbuchs

async function weightsDialog() {
  const b = await guarded(() => call("gradebook", { course_id: state.course.id, half: state.half, part: 0, today: isoToday() }));
  if (!b) return;
  const errP = el("p", { class: "error" });
  const kids = (p) => b.nodes.filter((n) => (n.parent ?? null) === p).sort((a, c) => a.position - c.position);
  const rows = [];
  const walk = (p, depth) => kids(p).forEach((n) => {
    const w = el("input", { type: "number", step: "0.05", min: "0", value: n.weight, disabled: n.locked, style: "width: 6em" });
    w.addEventListener("change", () => guarded(() => call("set_node_weight", { node_id: n.id, weight: Number(w.value) })));
    const m = el("select", { disabled: n.kind !== "assessments" }, el("option", { value: "mean" }, "Mittelwert"), el("option", { value: "mean_drop_worst" }, "Mittelwert ohne schlechtesten"));
    m.value = n.method;
    m.addEventListener("change", () => guarded(() => call("set_node_method", { node_id: n.id, method: m.value })));
    rows.push(el("tr", {}, el("td", { style: `padding-left: ${8 + depth * 18}px` }, n.label, n.locked ? el("span", { class: "muted small" }, " (Vorschrift)") : null), el("td", {}, w), el("td", {}, m)));
    walk(n.id, depth + 1);
  });
  walk(null, 0);
  const tpl = el("select", {}, [["deutsch_sek1", "Deutsch Sek I"], ["geschichte_sek1", "Geschichte Sek I"], ["oberstufe_schriftlich", "Oberstufe schriftlich"], ["oberstufe_muendlich", "Oberstufe mündlich"]].map(([v, t]) => el("option", { value: v }, t)));
  tpl.value = b.template;
  openDialog(
    el("h3", {}, `Gewichte · ${state.course.label}, ${state.half}. Halbjahr`),
    el("table", { class: "plain" }, el("tbody", {}, rows)),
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

async function yearShareDialog(current) {
  const share = el("input", { type: "number", min: "0", max: "100", step: "5", value: current ? Math.round(current * 100) : 50, style: "width: 6em" });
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
