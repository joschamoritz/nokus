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
