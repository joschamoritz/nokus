// NoKuS Desktop – Fächerfarben, Kursbuch, Sitzplan, WebUntis, Stundenplan von Hand.
// Gleiche Logik wie am iPad; alles läuft über `call` bzw. die Tauri-Befehle.
"use strict";

// ------------------------------------------------------------ Fächerfarben (wie am iPad)

/// Palette wie in apps/ios/Sources/CourseStyle.swift (hell, dunkel).
const PALETTE = [
  ["Tinte", "#3A4FB0", "#93A6F2"],
  ["Grün", "#2D6A4F", "#82C7A2"],
  ["Rost", "#9A4420", "#E6A47F"],
  ["Ocker", "#8A6D00", "#E0C068"],
  ["Violett", "#6B4FA0", "#B9A3E6"],
  ["Petrol", "#1F6F7A", "#7CC6CF"],
  ["Rosé", "#A0466A", "#E59BB8"],
  ["Grau", "#5C5C66", "#A8A8B0"],
];
const darkMode = () => window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches;
const paletteColor = (i) => PALETTE[i % PALETTE.length][darkMode() ? 2 : 1];

/// Fach aus dem Namen der Lerngruppe: erstes Wort nach der Klasse („9b Deutsch“ → „Deutsch“).
function subjectOf(label) {
  const tokens = label.split(" ").filter(Boolean);
  if (!tokens.length) return label;
  const first = tokens[0].toUpperCase();
  const isClass = ["EF", "Q1", "Q2", "E1", "E2"].includes(first) || /^[0-9]/.test(first);
  return isClass && tokens.length > 1 ? tokens[1] : tokens[0];
}

function colorFor(label) {
  const hit = (state.overview?.colors ?? []).find(([s]) => s === subjectOf(label));
  return hit ? paletteColor(hit[1]) : null;
}

function subjectDot(label) {
  const c = colorFor(label);
  return el("span", { class: `dot-subject${c ? "" : " none"}`, style: c ? `background: ${c}` : null });
}

async function colorsBlock() {
  const subjects = [...new Set(state.courses.map((c) => subjectOf(c.label)))].sort();
  const current = new Map(state.overview.colors);
  return section("Fächerfarben",
    el("p", { class: "muted small" }, "Die Farbe erscheint vor den Lerngruppen, in der Tagesliste und im Wochenplan – am PC und am iPad gleich."),
    el("table", { class: "plain" }, el("tbody", {}, subjects.map((s) => el("tr", {},
      el("td", {}, s),
      el("td", {}, el("div", { class: "swatches" },
        PALETTE.map(([name], i) => el("button", {
          class: `swatch${current.get(s) === i ? " on" : ""}`, title: name, style: `background: ${paletteColor(i)}`,
          onclick: () => guarded(() => call("set_subject_color", { subject: s, palette: i }), async () => { await refresh(); render(); }),
        })),
        el("button", { class: `swatch none${current.has(s) ? "" : " on"}`, title: "keine Farbe",
          onclick: () => guarded(() => call("set_subject_color", { subject: s, palette: null }), async () => { await refresh(); render(); }) }, "–"))))))));
}

// ------------------------------------------------------------ Kursbuch

async function halfRange() {
  const p = await call("periods", { course_id: state.course.id });
  return state.half === 1 ? [p.half1_start, p.half1_end] : [p.half2_start, p.half2_end];
}

async function renderCourseBook() {
  if (state.lesson) {
    const roster = await rosterView(state.lesson);
    $("#view").replaceChildren(el("div", { class: "list" },
      el("div", { class: "backbar" }, el("button", { class: "ghost", onclick: () => { state.lesson = null; render(); } }, "‹ Kursbuch")),
      roster));
    return;
  }
  const [start, end] = await halfRange();
  const lessons = await call("course_lessons", { course_id: state.course.id, start, end });
  const today = isoToday();
  const next = lessons.find((l) => l.date >= today);
  const csv = [["Datum", "Stunde", "Thema", "Status", "Eindrücke", "fehlen"]];
  const rows = lessons.map((l) => {
    const d = parseIso(l.date);
    csv.push([dateDe(l.date), periodsLabel(l.periods), l.topic, STATUS_DE[l.status] ?? "", l.impressions, l.absent]);
    return el("tr", {
      class: `${l.date > today ? "future" : ""}${l.status === "cancelled" ? " cancel" : ""}`,
      id: next && l.id === next.id ? "next-lesson" : null,
      onclick: () => { state.lesson = l.id; render(); },
    },
      el("td", { class: "mono" }, `${WEEKDAYS_LONG[d.getDay()].slice(0, 2)} ${dateDe(l.date).slice(0, 6)}`),
      el("td", { class: "mono muted" }, periodsLabel(l.periods)),
      el("td", { class: "topic" }, l.status === "cancelled"
        ? el("span", { class: "neg" }, [STATUS_DE[l.status], l.status_note].filter(Boolean).join(" · "))
        : l.topic || el("span", { class: "muted" }, l.date > today ? "noch ohne Thema" : "ohne Thema")),
      el("td", {}, markers(l)));
  });
  state.table = { name: `Kursbuch ${state.course.label} ${state.half}. Hj`, rows: csv };
  $("#view").replaceChildren(
    el("p", { class: "muted small", style: "margin: 8px 16px" }, `${lessons.length} Stunden · ${dateDe(start)} – ${dateDe(end)} · Zeile anklicken öffnet die Stunde. Themen kommen aus deinen Stundenentwürfen (am iPad eingerichtet).`),
    lessons.length ? el("div", { class: "tablewrap" }, el("table", { class: "book coursebook" },
      el("thead", {}, el("tr", {}, el("th", {}, "Datum"), el("th", {}, "Std."), el("th", { class: "left" }, "Thema"), el("th", {}, ""))),
      el("tbody", {}, rows))) : el("p", { class: "empty" }, "Keine Stunden in diesem Halbjahr."));
  document.getElementById("next-lesson")?.scrollIntoView({ block: "center" });
}

// ------------------------------------------------------------ Sitzplan

async function renderSeats() {
  const layout = await call("seat_layout", { course_id: state.course.id });
  const seats = await call("course_seats", { course_id: state.course.id, on: isoToday() });
  const at = new Map(seats.map((s) => [`${s.col}|${s.row}`, s]));
  const grid = el("div", { class: "seats", style: `grid-template-columns: repeat(${layout.cols}, minmax(90px, 1fr))` });
  let dragged = null;
  for (let r = 0; r < layout.rows; r++) {
    for (let c = 0; c < layout.cols; c++) {
      const p = at.get(`${c}|${r}`);
      const cell = el("div", { class: `seat${p ? "" : " empty"}`, draggable: p ? "true" : null },
        p ? el("span", {}, el("strong", {}, p.first_name), el("br"), el("span", { class: "muted small" }, p.last_name)) : "");
      if (p) cell.addEventListener("dragstart", () => { dragged = p; cell.classList.add("dragging"); });
      cell.addEventListener("dragover", (ev) => { ev.preventDefault(); cell.classList.add("over"); });
      cell.addEventListener("dragleave", () => cell.classList.remove("over"));
      cell.addEventListener("drop", (ev) => {
        ev.preventDefault();
        if (!dragged) return;
        const who = dragged;
        dragged = null;
        guarded(() => call("move_seat", { course_id: state.course.id, person_id: who.person_id, col: c, row: r, on: isoToday() }), render);
      });
      grid.append(cell);
    }
  }
  const board = el("div", { class: `board ${layout.desk}` }, "Tafel", el("span", { class: "desk" }, "Pult"));
  const cols = el("input", { type: "number", min: "2", max: "12", value: layout.cols, style: "width: 5em" });
  const rowsIn = el("input", { type: "number", min: "1", max: "10", value: layout.rows, style: "width: 5em" });
  const boardSel = el("select", { style: "width: auto" }, el("option", { value: "top" }, "oben"), el("option", { value: "bottom" }, "unten"));
  boardSel.value = layout.board;
  const deskSel = el("select", { style: "width: auto" }, el("option", { value: "left" }, "links"), el("option", { value: "center" }, "Mitte"), el("option", { value: "right" }, "rechts"));
  deskSel.value = layout.desk;
  const save = () => guarded(() => call("set_seat_layout", { course_id: state.course.id, layout: { cols: Number(cols.value), rows: Number(rowsIn.value), board: boardSel.value, desk: deskSel.value } }), render);
  for (const x of [cols, rowsIn, boardSel, deskSel]) x.addEventListener("change", save);
  $("#view").replaceChildren(el("div", { class: "list" },
    el("div", { class: "row seatbar" },
      el("label", { class: "inline" }, "Spalten ", cols), el("label", { class: "inline" }, "Reihen ", rowsIn),
      el("label", { class: "inline" }, "Tafel ", boardSel), el("label", { class: "inline" }, "Pult ", deskSel)),
    layout.board === "top" ? board : null, grid, layout.board === "bottom" ? board : null,
    el("p", { class: "muted small" }, "Namen ziehen und auf einen Platz fallen lassen; ist er besetzt, tauschen beide. Der Sitzplan gilt in jeder Stunde dieser Lerngruppe und wird mit dem iPad abgeglichen.")));
}

// ------------------------------------------------------------ WebUntis

const DEVIATION_ACTION = {
  missing: ["Entfall übernehmen", (d) => call("set_lesson_status", { lesson_id: d.lesson_id, status: "cancelled", note: "laut WebUntis" })],
  back: ["Wieder einplanen", (d) => call("set_lesson_status", { lesson_id: d.lesson_id, status: "planned", note: null })],
  room: ["Raum übernehmen", (d) => call("set_lesson_room", { lesson_id: d.lesson_id, room: d.room })],
};

async function loadWebUntis(force) {
  if (!state.overview?.webuntis) return;
  const w = state.webuntis;
  if (!force && w && Date.now() - w.at < 60 * 60 * 1000) return;
  try {
    const r = await invoke("fetch_webuntis");
    state.webuntis = { ...r, error: null, at: Date.now() };
  } catch (e) {
    state.webuntis = { deviations: w?.deviations ?? [], fetched_at: w?.fetched_at ?? "", error: String(e), at: Date.now() };
  }
}

function webuntisSection() {
  const w = state.webuntis;
  if (!state.overview?.webuntis || !w || (!w.deviations.length && !w.error)) {
    return w && state.overview?.webuntis
      ? el("p", { class: "muted small" }, `WebUntis abgerufen ${w.fetched_at} – keine Änderungen. `,
          el("button", { class: "ghost", onclick: async () => { await loadWebUntis(true); render(); } }, "Neu abrufen"))
      : null;
  }
  const done = async (d, fn) => {
    try {
      if (fn) await fn(d);
      else await call("dismiss_deviation", { key: d.key });
      w.deviations = w.deviations.filter((x) => x.key !== d.key);
      render();
    } catch (e) { showError("#error", e); }
  };
  return el("div", { class: "item" },
    el("div", { class: "h" }, "Änderungen laut WebUntis"),
    w.error ? el("p", { class: "muted small" }, w.error) : null,
    w.deviations.map((d) => {
      const act = DEVIATION_ACTION[d.kind];
      return el("div", { class: "row person" },
        el("span", {}, el("strong", {}, `${dateDe(d.date).slice(0, 6)} ${d.start}–${d.end} · ${d.title}`), el("span", { class: "muted small" }, ` ${d.detail}`)),
        el("span", {},
          act && d.lesson_id ? el("button", { onclick: () => done(d, act[1]) }, act[0]) : null,
          el("button", { class: "ghost", onclick: () => done(d, null) }, "Ausblenden")));
    }),
    el("p", { class: "muted small" }, `Abgerufen ${w.fetched_at}. Nichts wird ohne deine Bestätigung geändert. `,
      el("button", { class: "ghost", onclick: async () => { await loadWebUntis(true); render(); } }, "Neu abrufen")));
}

async function webuntisBlock() {
  const link = (await call("setting", { key: "webuntis_link" })) ?? "";
  const input = el("input", { value: link, placeholder: "webcal://… oder https://…" });
  return section("WebUntis-Kalender",
    el("p", { class: "small" }, "WebUntis: „Mein Stundenplan“ → ⋮ → „iCal-Abo verwalten“. Der Link enthält nur deinen Plan, keine Schülernamen. Er wird verschlüsselt gespeichert und mit dem iPad abgeglichen. NoKuS vergleicht damit die gespeicherten Stunden (Entfall, Raum) und schlägt Änderungen vor."),
    input,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: () => guarded(() => call("set_setting", { key: "webuntis_link", value: input.value.trim() || null }),
        async () => { state.webuntis = null; await refresh(); toast(input.value.trim() ? "Link gespeichert." : "Link entfernt."); render(); }) }, "Speichern"),
      el("button", { class: "ghost", onclick: () => { input.value = ""; } }, "Leeren")));
}

// ------------------------------------------------------------ Stundenplan von Hand

async function manualTimetable(y) {
  const versions = await call("timetables", { school_year_id: y });
  const last = versions[versions.length - 1];
  const rows = (last?.slots ?? []).map((s) => ({ ...s }));
  if (!rows.length) rows.push({ course_label: "", weekday: 0, start: "07:55", end: "09:25", periods: [1, 2], pattern: "all", room: "" });
  const from = el("input", { type: "date", value: isoToday() });
  const box = el("div");
  const errP = el("p", { class: "error" });
  const draw = () => {
    box.replaceChildren(el("table", { class: "plain manual" },
      el("thead", {}, el("tr", {}, ["Tag", "Beginn", "Ende", "Std.", "Lerngruppe", "Raum", "Woche", ""].map((t) => el("th", {}, t)))),
      el("tbody", {}, rows.map((r, i) => {
        const wd = el("select", {}, WEEKDAYS.slice(0, 5).map((t, n) => el("option", { value: n }, t)));
        wd.value = r.weekday;
        wd.addEventListener("change", () => { r.weekday = Number(wd.value); });
        const st = el("input", { type: "time", value: r.start });
        st.addEventListener("change", () => { r.start = st.value; });
        const en = el("input", { type: "time", value: r.end });
        en.addEventListener("change", () => { r.end = en.value; });
        const pe = el("input", { value: r.periods.join("./") + (r.periods.length ? "." : ""), style: "width: 5em" });
        pe.addEventListener("change", () => {
          const nums = (pe.value.match(/[0-9]+/g) ?? []).map(Number);
          r.periods = pe.value.includes("-") && nums.length === 2 && nums[0] < nums[1]
            ? Array.from({ length: nums[1] - nums[0] + 1 }, (_, k) => nums[0] + k) : nums;
        });
        const co = el("input", { value: r.course_label, placeholder: "z. B. 9b Deutsch", list: "courseLabels" });
        co.addEventListener("change", () => { r.course_label = co.value; });
        const ro = el("input", { value: r.room, style: "width: 6em" });
        ro.addEventListener("change", () => { r.room = ro.value; });
        const pa = el("select", {}, el("option", { value: "all" }, "jede"), el("option", { value: "odd" }, "uW"), el("option", { value: "even" }, "gW"));
        pa.value = r.pattern;
        pa.addEventListener("change", () => { r.pattern = pa.value; });
        return el("tr", {}, el("td", {}, wd), el("td", {}, st), el("td", {}, en), el("td", {}, pe), el("td", {}, co), el("td", {}, ro), el("td", {}, pa),
          el("td", {}, el("button", { class: "ghost", title: "Zeile entfernen", onclick: () => { rows.splice(i, 1); draw(); } }, "✕")));
      }))),
      el("datalist", { id: "courseLabels" }, state.courses.map((c) => el("option", { value: c.label }))));
  };
  draw();
  openDialog(
    el("h3", {}, "Stundenplan von Hand"),
    el("p", { class: "muted small" }, last ? `Vorausgefüllt mit dem Plan ab ${dateDe(last.valid_from)}. Ändern, ergänzen, dann ab einem Datum übernehmen.` : "Eine Zeile je wöchentlicher Stunde. Gleiche Namen ergeben eine Lerngruppe."),
    box,
    el("div", { class: "row" }, el("button", { onclick: () => {
      const prev = rows[rows.length - 1];
      rows.push(prev ? { ...prev, start: prev.end, end: prev.end, periods: [] } : { course_label: "", weekday: 0, start: "07:55", end: "09:25", periods: [], pattern: "all", room: "" });
      draw();
    } }, "+ Zeile")),
    el("label", {}, "Gültig ab", from),
    errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: async () => {
        const assignments = rows.filter((r) => r.course_label.trim()).map((r) => ({ ...r, course_label: r.course_label.trim() }));
        if (assignments.some((r) => !r.start || !r.end || r.start >= r.end)) { errP.textContent = "Bitte bei jeder Zeile Beginn vor Ende eintragen."; return; }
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

// ------------------------------------------------------------ Kalenderwoche

/// ISO-Kalenderwoche eines Datums (JJJJ-MM-TT).
function isoWeek(iso) {
  const d = parseIso(iso);
  d.setHours(12);
  d.setDate(d.getDate() + 3 - ((d.getDay() + 6) % 7));
  const jan4 = new Date(d.getFullYear(), 0, 4, 12);
  return 1 + Math.round(((d - jan4) / 86400000 - 3 + ((jan4.getDay() + 6) % 7)) / 7);
}

// ------------------------------------------------------------ Selbstdokumentation (§ 2 Abs. 2 VO-DV I)

async function renderSelfDoc() {
  const s = state.overview.settings;
  const folder = s.folder ?? "";
  const service = s.mode !== "folder" ? ""
    : /onedrive/i.test(folder) ? "OneDrive"
    : /icloud/i.test(folder) ? "iCloud Drive"
    : /nextcloud/i.test(folder) ? "Nextcloud"
    : folder.split(/[\\/]/).filter(Boolean).pop() ?? "";
  const doc = await call("self_documentation", {
    device: "PC (Windows)", sync_mode: s.mode || "off", cloud_service: service, lock_minutes: null, today: isoToday(),
  });
  const page = el("article", { class: "selfdoc" },
    el("h1", {}, doc.title),
    el("p", { class: "muted" }, doc.subtitle),
    doc.sections.map((sec) => el("section", {},
      el("h2", {}, sec.heading),
      sec.paragraphs.map((p) => el("p", {}, p)),
      sec.rows.length ? el("table", { class: "docrows" }, el("tbody", {}, sec.rows.map((r) => el("tr", {}, el("th", {}, r.left), el("td", {}, r.right))))) : null,
      sec.after.map((p) => el("p", {}, p)),
      sec.checklist.length ? el("ul", { class: "check" }, sec.checklist.map((c) => el("li", {}, c))) : null)),
    el("p", { class: "muted small" }, doc.footer));
  $("#view").replaceChildren(backBar(), el("div", { class: "list" },
    el("div", { class: "row noprint" },
      el("button", { class: "primary", onclick: () => window.print() }, "Drucken oder als PDF speichern …"),
      el("span", { class: "muted small" }, "Im Druckdialog „Microsoft Print to PDF“ wählen. Name, Schule, Eigentum der Geräte und Unterschriften ergänzt du von Hand.")),
    page));
}

// ------------------------------------------------------------ Löschfristen (§ 9 Abs. 2 VO-DV I)

async function renderRetention() {
  const [groups, log] = await Promise.all([call("retention_overview", { today: isoToday() }), call("deletion_log")]);
  const due = groups.filter((g) => g.due).reduce((n, g) => n + g.persons, 0);
  const result = el("p", { class: "toastline" });
  $("#view").replaceChildren(backBar(), el("div", { class: "list" },
    section("Fristen",
      groups.length ? groups.map((g) => el("div", { class: "row person" },
        el("span", {}, el("strong", {}, g.school_year ? `Schuljahr ${g.school_year}` : "Ohne Lerngruppe"),
          el("span", { class: "muted small" }, ` · ${g.persons} Personen · löschen spätestens am ${dateDe(g.deadline)}`),
          g.courses.length ? el("div", { class: "muted small" }, g.courses.join(", ")) : null),
        el("span", { class: `badge${g.due ? " over" : g.soon ? " soonb" : ""}` }, g.due ? "fällig" : g.soon ? "bald fällig" : `Frist ${dateDe(g.deadline)}`)))
        : el("p", { class: "muted" }, "Keine Personen gespeichert."),
      el("p", { class: "muted small" }, "Gelöscht wird ein Jahr nach Ablauf des Kalenderjahres, in dem du die Person zuletzt unterrichtet hast (§ 9 Abs. 2 VO-DV I). Als Zeitpunkt gilt das Ende des Schuljahres. Wer im nächsten Schuljahr wieder bei dir ist, bekommt die spätere Frist.")),
    due ? section("Löschen",
      el("button", { class: "danger", onclick: async () => {
        if (!confirm(`${due} Personen endgültig löschen? Das lässt sich nicht rückgängig machen.`)) return;
        try {
          const r = await invoke("delete_due");
          toast(`Gelöscht: ${r.persons} Personen, ${r.courses} Lerngruppen, ${r.school_years} Schuljahre.`);
          await refresh();
          render();
        } catch (e) { showError("#error", e); }
      } }, `Jetzt löschen: ${due} Personen`),
      el("p", { class: "muted small" }, "Gelöscht werden Namen, Noten, Leistungswerte, Eindrücke, Fehlzeiten, Vermerke und Sitzplätze dieser Personen, dazu Lerngruppen und Schuljahre, die dadurch leer sind. Über den Abgleich auch auf dem gekoppelten iPad. Selbst erstellte Sicherungsdateien löschst du selbst.")) : null,
    result,
    log.length ? section("Löschprotokoll", log.map((e) => el("div", { class: "small" }, `${dateDe(e.done_on)}: ${e.persons} Personen, ${e.courses} Lerngruppen, ${e.school_years} Schuljahre`))) : null));
}

// ------------------------------------------------------------ Drucken (Auskunft u. a.)

/// Druckt nur `node` (Windows-Druckdialog: „Microsoft Print to PDF“ speichert als PDF).
function printElement(node) {
  const area = $("#printArea");
  area.replaceChildren(node);
  document.body.classList.add("printing");
  const done = () => { document.body.classList.remove("printing"); area.replaceChildren(); window.removeEventListener("afterprint", done); };
  window.addEventListener("afterprint", done);
  window.print();
}

/// Auskunft je Person als Druckseite (§ 120 Abs. 9 SchulG, Art. 15 DSGVO) – Inhalt wie am iPad.
function printReport(r) {
  const part = (p) => (p === "somi_q1" ? "SoMi 1. Quartal" : p === "somi_q2" ? "SoMi 2. Quartal" : "SoMi Halbjahr");
  const exc = { yes: "entschuldigt", no: "unentschuldigt", open: "offen" };
  const doc = el("article", { class: "selfdoc" },
    el("h1", {}, "Auskunft über gespeicherte Daten"),
    el("p", {}, `${r.first_name} ${r.last_name} · ${r.course_label}`),
    el("p", { class: "muted small" }, `nach § 120 Abs. 9 SchulG NRW und Art. 15 DSGVO · Stand ${dateDe(isoToday())}`),
    el("p", {}, `Mitglied der Lerngruppe seit ${dateDe(r.member_from)}${r.member_to ? " bis " + dateDe(r.member_to) : ""}`),
    r.year_grade ? el("p", {}, el("strong", {}, `Jahresnote: ${minus(r.year_grade)}`)) : null,
    (r.warnings ?? []).map((w) => el("p", {}, warningText(w))),
    r.halves.map((h) => el("section", {},
      el("h2", {}, `${h.half}. Halbjahr (${dateDe(h.start)} – ${dateDe(h.end)})`),
      h.set_grade ? el("p", {}, `Gesetzte Note: ${minus(h.set_grade)}`) : null,
      h.part_grades.length ? el("p", {}, h.part_grades.map(([p, v]) => `Teilnote ${part(p)}: ${v}`).join(" · ")) : null,
      el("p", {}, el("strong", {}, "Leistungen: "), h.scores.length ? "" : "keine"),
      h.scores.length ? el("ul", {}, h.scores.map((s) => el("li", {}, `${dateDe(s.date)} ${s.label}: ${minus(s.value)}`))) : null,
      el("p", {}, el("strong", {}, `Eindrücke aus dem Unterricht (${h.impressions.length}): `), h.impressions.length ? "" : "keine"),
      h.impressions.length ? el("ul", {}, h.impressions.map((i) => el("li", {}, `${dateDe(i.date)} ${minus(i.value)}${i.comment ? " – " + i.comment : ""}`))) : null,
      el("p", {}, el("strong", {}, "Fehlzeiten: "), `${h.absence_totals.total} Stunden (entschuldigt ${h.absence_totals.excused}, unentschuldigt ${h.absence_totals.unexcused}, offen ${h.absence_totals.open})`),
      (h.absences ?? []).length ? el("ul", {}, h.absences.map((a) => el("li", {}, `${dateDe(a.date)} ${a.start}, ${a.periods} Std., ${exc[a.excused] ?? a.excused}`))) : null)),
    (r.notes ?? []).length ? el("section", {}, el("h2", {}, "Gesprächsnotizen"),
      el("ul", {}, r.notes.map((n) => el("li", {}, `${dateDe(n.date)}: ${n.text}`)))) : null,
    el("p", { class: "muted small" }, "Erstellt mit NoKuS. Eindrücke sind Beobachtungen der Lehrkraft, keine Noten."));
  printElement(doc);
}

/// Vermerk aus dem Kern: [Art, Halbjahr, Datum] oder schon fertiger Text.
function warningText(w) {
  if (!Array.isArray(w)) return w;
  const [k, h, d] = w;
  const what = k === "mahnung" ? "Mahnung" : k === "rueckmeldung" ? "Quartalsrückmeldung" : "Zeugnisvermerk";
  return `${what} (${h}. Halbjahr) am ${dateDe(d)}`;
}

// ------------------------------------------------------------ Noten42

async function pickNoten42() {
  const path = await dialog.open({ multiple: false, filters: [{ name: "Noten42-Datei", extensions: ["not"] }, { name: "Alle Dateien", extensions: ["*"] }] });
  if (!path) return null;
  const data = await invoke("read_bytes", { path });
  return { path, data };
}

/// Namen aus einer Noten42-Datei in eine Lerngruppe übernehmen (nur Name, Vorname, Kennung).
async function noten42ImportDialog(c) {
  const f = await guarded(pickNoten42);
  if (!f) return;
  const p = await guarded(() => call("preview_noten42", { data: f.data }));
  if (!p) return;
  const gender = el("input", { type: "checkbox" });
  const from = el("input", { type: "date", value: isoToday() });
  const errP = el("p", { class: "error" });
  openDialog(el("h3", {}, `Noten42 → ${c.label}`),
    el("p", { class: "small" }, `Datei: ${p.label} (${p.level}, ${p.term}) · ${p.people.length} Personen`),
    el("div", { class: "scroll" }, el("table", { class: "plain" }, el("tbody", {}, p.people.map((n) => el("tr", {}, el("td", {}, `${n.last_name}, ${n.first_name}`)))))),
    el("label", { class: "check" }, gender, " Geschlecht übernehmen (Anlage 3 Nr. 3, nur wenn du es brauchst)"),
    el("label", {}, "Mitglied ab", from),
    errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: async () => {
        try {
          const n = await call("import_noten42", { course_id: c.id, data: f.data, take_gender: gender.checked, valid_from: from.value });
          $("#dlg").close();
          toast(`${n} Personen übernommen.`);
          await refresh();
          render();
        } catch (e) { errP.textContent = String(e); }
      } }, "Übernehmen"),
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")),
    el("p", { class: "muted small" }, "Übernommen werden nur Name, Vorname und die Kennung aus Noten42 (zur Zuordnung beim späteren Füllen). Die Datei selbst bleibt unverändert."));
}

/// Noten42-Datei mit SoMi-Teilnoten und Fehlstunden füllen – gefüllte Kopie speichern (Probe).
async function noten42FillDialog() {
  const f = await guarded(pickNoten42);
  if (!f) return;
  const p = await guarded(() => call("preview_noten42", { data: f.data }));
  if (!p) return;
  const sel = el("select", {}, p.common_courses.map((k) => el("option", { value: k }, k)));
  if (p.own_course) sel.value = p.own_course;
  const box = el("div");
  const errP = el("p", { class: "error" });
  let result = null;
  const preview = async () => {
    try {
      result = await call("noten42_export", { course_id: state.course.id, half: state.half, data: f.data, file_course: sel.value });
      box.replaceChildren(
        result.notes.length ? el("ul", { class: "small" }, result.notes.map((n) => el("li", {}, n))) : null,
        el("div", { class: "scroll" }, el("table", { class: "plain" }, el("tbody", {}, result.rows.filter((r) => r.internal_id !== null).map((r) =>
          el("tr", {}, el("td", {}, `${r.last_name}, ${r.first_name}`), el("td", { class: "mono small" }, r.fields.length ? r.fields.join(" · ") : "nichts"))))))
        , result.without_id.length || result.not_in_file.length
          ? el("p", { class: "small" }, `Nicht zugeordnet: ${[...result.without_id, result.not_in_file.length ? result.not_in_file.length + " Personen fehlen in der Datei" : ""].filter(Boolean).join(", ")}`) : null);
    } catch (e) { errP.textContent = String(e); }
  };
  sel.addEventListener("change", preview);
  openDialog(el("h3", {}, "Noten42-Datei füllen"),
    el("p", { class: "note" }, "Probe: Öffne die gefüllte Datei vor dem Weitergeben in Noten42 und prüfe die Werte. Geschrieben werden So1, So2, SoG, Fehl1 und Fehl; Klausuren und Kursnote folgen nach der Testrunde."),
    el("label", {}, "Kurs in der Datei", sel),
    box, errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: async () => {
        if (!result) return;
        const base = f.path.replace(/\.[^.\\/]+$/, "");
        const path = await dialog.save({ defaultPath: `${base} (NoKuS).not`, filters: [{ name: "Noten42-Datei", extensions: ["not"] }] });
        if (!path) return;
        try {
          await invoke("write_bytes", { path, data: result.data });
          // für die Abschluss-Prüfliste: später geänderte Noten melden
          await call("mark_noten42_filled", { course_id: state.course.id, half: state.half });
          $("#dlg").close();
          toast("Gefüllte Kopie gespeichert. Das Original ist unverändert.");
          refreshOpenCount();
        } catch (e) { errP.textContent = String(e); }
      } }, "Gefüllte Kopie speichern …"),
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")),
    el("p", { class: "muted small" }, "Die Kopie enthält wie das Original Namen, Geburtsdaten und Noten des Kurses. Gib sie nur auf dem dienstlich vorgesehenen Weg weiter."));
  await preview();
}

// ------------------------------------------------------------ Thema aus Notizen

async function syncNotes(quiet) {
  if (state.overview?.demo || !state.overview?.settings?.notes_folder || !yearId()) return null;
  try {
    const s = await invoke("sync_notes");
    if (!quiet || s.set) toast(`Notizen: ${s.notes} Stundenentwürfe, ${s.set} Themen übernommen.`);
    return s;
  } catch (e) { if (!quiet) showError("#error", e); return null; }
}

async function renderNotes() {
  const s = state.overview.settings;
  const summary = state.notesSummary;
  const courses = state.courses;
  const bookBox = el("input", { type: "checkbox" });
  bookBox.checked = await call("course_book_on", {});
  bookBox.addEventListener("change", () => guarded(() => call("set_course_book_on", { on: bookBox.checked }), () => refreshOpenCount()));
  $("#view").replaceChildren(backBar(), el("div", { class: "list" },
    section("Kursbuch",
      el("label", { class: "check" }, bookBox, " Kursbuch in NoKuS führen"),
      el("p", { class: "muted small" }, "Mit Kursbuch trägst du das Thema in der Stunde ein (Themen aus deinen Stundenentwürfen werden übernommen), und gehaltene Stunden ohne Thema erscheinen unter „Offen“. Ohne Kursbuch zeigt NoKuS Themen nur an.")),
    section("Ordner mit Stundenentwürfen",
      el("p", { class: "small" }, s.notes_folder ? `Ordner: ${s.notes_folder}` : "Noch kein Ordner gewählt."),
      el("div", { class: "row" },
        el("button", { onclick: async () => {
          const dir = await dialog.open({ directory: true, multiple: false });
          if (!dir) return;
          await saveSettings({ notes_folder: dir });
          state.notesSummary = await syncNotes(false);
          render();
        } }, s.notes_folder ? "Anderen Ordner …" : "Ordner wählen …"),
        s.notes_folder ? el("button", { class: "primary", onclick: async () => { state.notesSummary = await syncNotes(false); render(); } }, "Jetzt abgleichen") : null,
        s.notes_folder ? el("button", { class: "ghost", onclick: async () => { await saveSettings({ notes_folder: null }); state.notesSummary = null; render(); } }, "Freigabe entfernen") : null),
      el("p", { class: "muted small" }, "NoKuS liest nur den Kopf jeder Notiz (kurs, datum, typ, status, thema) und den Dateinamen und schreibt nichts in den Ordner. Von Hand gesetzte Themen bleiben unverändert. Abgeglichen wird beim Start und auf Knopfdruck.")),
    summary ? section("Ergebnis",
      el("p", {}, `${summary.notes} Stundenentwürfe erkannt, ${summary.set} Themen übernommen${summary.without_lesson ? `, ${summary.without_lesson} ohne Stunde an diesem Tag` : ""}.`),
      summary.unknown_courses.length ? el("div", {},
        el("p", { class: "small" }, "Kursnamen aus den Notizen ohne Lerngruppe – einmal zuordnen:"),
        summary.unknown_courses.map((name) => {
          const pick = el("select", { style: "width: auto" }, el("option", { value: "" }, "Lerngruppe wählen …"), courses.map((c) => el("option", { value: c.id }, c.label)));
          pick.addEventListener("change", () => guarded(() => call("set_obsidian_name", { course_id: pick.value, name }), async () => { state.notesSummary = await syncNotes(false); render(); }));
          return el("div", { class: "row person" }, el("span", {}, name), pick);
        })) : null) : null,
    section("So sieht ein Stundenentwurf aus",
      el("pre", { class: "mono small" }, "---\ntyp: Stundenentwurf\nkurs: 9b Deutsch\ndatum: 2027-02-03\nthema: Erörterung – Argumente gewichten\n---"),
      el("p", { class: "muted small" }, "Geeignet: Obsidian (empfohlen) und andere Markdown-Editoren, die Dateien in einem Ordner ablegen, auch Logseq. Nicht geeignet: Apple Notizen, GoodNotes, OneNote, Notion und andere Apps mit eigener Datenbank."))));
}

// ------------------------------------------------------------ Rechtsgrundlagen (aus dem Kern, wie am iPad)

async function renderLegal() {
  const b = await call("legal_basis");
  $("#view").replaceChildren(backBar(), el("div", { class: "list" },
    el("p", {}, el("strong", {}, b.note)),
    el("p", { class: "muted small" }, b.disclaimer),
    b.groups.map((g) => section(g.title, g.norms.map((n) => el("div", { class: "norm", id: `norm-${n.id}` },
      el("div", {}, el("span", { class: "badge" }, "NRW"), " ", el("strong", {}, n.title)),
      el("p", {}, n.text),
      el("p", { class: "small" }, "In NoKuS: ", n.in_app),
      el("p", { class: "muted small" }, n.source))))),
    section("Quellen und Stand", b.sources.map((s) => el("p", { class: "small" }, `NRW · ${s}`)), el("p", { class: "muted small" }, b.checked))));
}

// ------------------------------------------------------------ Sichtschutz

function setPrivacy(on) {
  state.privacy = on;
  document.body.classList.toggle("privacy", on);
  $("#privacyBtn").classList.toggle("on", on);
  render();
}
