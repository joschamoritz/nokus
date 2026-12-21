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
          // Zusatztermin: als Zusatzstunde anlegen (Lerngruppe wählen); erst danach ausblenden
          d.kind === "extra" ? el("button", { onclick: () => { lessonTimeDialog(null, { date: d.date, start: d.start, end: d.end, room: d.room, onSaved: () => call("dismiss_deviation", { key: d.key }).then(() => { w.deviations = w.deviations.filter((x) => x.key !== d.key); }).catch(() => {}) }); } }, "Als Stunde anlegen …") : null,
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
  const lockInfo = await invoke("lock_state").catch(() => null);
  const doc = await call("self_documentation", {
    device: "PC (Windows)", sync_mode: s.mode || "off", cloud_service: service, lock_minutes: null,
    hello_minutes: (lockInfo?.available && lockInfo.minutes) || null, today: isoToday(),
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
    await selfDocFields(doc),
    el("div", { class: "row noprint" },
      el("button", { class: "primary", onclick: () => window.print() }, "Drucken oder als PDF speichern …"),
      el("span", { class: "muted small" }, "Im Druckdialog „Microsoft Print to PDF“ wählen. Was oben leer bleibt, und die Unterschriften ergänzt du von Hand.")),
    page));
}

/// Angaben, die NoKuS nicht selbst weiß: einmal eintragen, gelten auf allen gekoppelten Geräten.
async function selfDocFields(doc) {
  const keys = [["selfdoc_teacher", "Lehrkraft", "Vor- und Nachname"], ["selfdoc_school", "Schule", "Name der Schule"], ["selfdoc_place", "Ort", "für die Unterschriftszeile"], ["selfdoc_dpo", "Datenschutz", "Beauftragte/r der Schule: Name, Kontakt"]];
  const values = await Promise.all(keys.map(([k]) => call("setting", { key: k })));
  const save = (key, value) => guarded(() => call("set_setting", { key, value: value.trim() || null }), renderSelfDoc);
  const text = (key, value, placeholder) => {
    const i = el("input", { type: "text", value: value ?? "", placeholder, style: "width: 280px" });
    i.addEventListener("change", () => save(key, i.value));
    i.addEventListener("keydown", (e) => { if (e.key === "Enter") i.blur(); });
    return i;
  };
  return el("div", { class: "item noprint" },
    el("div", { class: "h" }, "Angaben für die Dokumentation"),
    keys.map(([k, label, ph], n) => el("label", { class: "row" }, el("span", { style: "width: 9em" }, label), text(k, values[n], ph))),
    doc.devices.map((d) => {
      const owner = el("select", {}, [["", "Eigentum offen"], ["privat", "privat"], ["dienstlich", "dienstlich"]].map(([v, t]) => el("option", { value: v }, t)));
      owner.value = d.owner;
      owner.addEventListener("change", () => save(d.owner_key, owner.value));
      // „PC (Windows) (dieses Gerät)“: nur die letzte Klammer ist der Zusatz
      const extra = d.label.match(/ \(([^()]*)\)$/);
      return el("div", { class: "row" }, el("span", { style: "width: 9em" }, extra ? d.label.slice(0, extra.index) : d.label), owner,
        text(d.name_key, d.name, "Bezeichnung, z. B. Modell oder Inventarnummer"),
        el("span", { class: "muted small" }, extra?.[1] ?? ""));
    }),
    el("p", { class: "muted small" }, "Wird mit dem gekoppelten Gerät abgeglichen. Leere Felder bleiben im Dokument als Zeile zum Ausfüllen."));
}

// ------------------------------------------------------------ Löschfristen (§ 9 Abs. 2 VO-DV I)

/// Löschung einer Person zurückstellen (z. B. Widerspruch gegen eine Note): Datum und Grund.
async function holdDialog(personId, name) {
  const holds = await call("retention_holds", { today: isoToday() }).catch(() => []);
  const cur = holds.find((h) => h.person_id === personId);
  const until = el("input", { type: "date", value: cur?.until ?? "", required: true });
  const reason = el("input", { value: cur?.reason ?? "", placeholder: "z. B. Widerspruch gegen die Zeugnisnote", required: true });
  const errP = el("p", { class: "error" });
  const save = async (u) => {
    try {
      await call("set_retention_hold", { person_id: personId, until: u, reason: reason.value, today: isoToday() });
      $("#dlg").close();
      toast(u ? `Löschung zurückgestellt bis ${dateDe(u)}.` : "Zurückstellung aufgehoben.");
      render();
    } catch (x) { errP.textContent = String(x); }
  };
  openDialog(
    el("h3", {}, `Löschung zurückstellen · ${name}`),
    el("p", { class: "small" }, "Solange ein Verfahren läuft (z. B. Widerspruch gegen eine Note), bleiben die Daten dieser Person über die Löschfrist hinaus erhalten. Danach gilt die Frist wieder, und die Person erscheint unter „Löschfristen“. Beim Grund keine Gesundheitsdaten."),
    el("label", {}, "Bis", until),
    el("label", {}, "Grund", reason),
    errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: () => save(until.value || null) }, "Zurückstellen"),
      cur ? el("button", { class: "danger", onclick: () => save(null) }, "Aufheben") : null,
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")));
}

/// Status einer Löschfrist als Pill: fällig neg, bald fällig late, sonst neutral „noch N Monate“.
function retentionPill(g) {
  if (g.due) return pill("fällig", "neg");
  if (g.soon) return pill("bald fällig", "late");
  const months = Math.max(1, Math.round(-daysSince(g.deadline) / 30.44));
  return pill(`noch ${months} ${months === 1 ? "Monat" : "Monate"}`);
}

/// Eine Fristgruppe (13.12.2026): Kopf mit Pill, dünne Zeitleiste Schuljahresende → Löschfrist mit
/// dem verstrichenen Teil bis heute, Daten darunter (die Frist steht nur dort), Personen und Lerngruppen.
function retentionGroupView(g) {
  const start = g.school_year_end;
  let line = null;
  if (start && g.deadline > start) {
    const span = Date.parse(g.deadline) - Date.parse(start);
    const gone = Math.min(span, Math.max(0, Date.parse(isoToday()) - Date.parse(start)));
    line = el("div", { class: "ov-retline" },
      segBar([{ value: gone, color: g.due ? "var(--neg)" : g.soon ? "var(--late)" : "var(--accent)", label: "verstrichen" },
        { value: span - gone, color: "transparent", label: "bis zur Löschfrist" }], true),
      el("div", { class: "ov-cap" },
        el("span", {}, "Schuljahresende ", el("span", { class: "mono" }, dateDe(start))),
        el("span", {}, "löschen bis ", el("span", { class: "mono" }, dateDe(g.deadline)))));
  } else {
    line = el("div", { class: "ov-cap" }, el("span", {}), el("span", {}, "löschen bis ", el("span", { class: "mono" }, dateDe(g.deadline))));
  }
  return el("div", { class: "ov-dl" },
    el("div", { class: "ov-head" },
      el("strong", {}, g.school_year ? `Schuljahr ${g.school_year}` : "Ohne Lerngruppe"),
      retentionPill(g)),
    line,
    el("div", { class: "ov-chips" },
      el("span", { class: "mono small" }, `${g.persons} ${g.persons === 1 ? "Person" : "Personen"}`),
      ...g.courses.map((c) => el("span", { class: "ov-chip" }, c))));
}

async function renderRetention() {
  const [groups, log, pseudonyms, holds] = await Promise.all([call("retention_overview", { today: isoToday() }), call("deletion_log"), call("pseudonyms_on", {}), call("retention_holds", { today: isoToday() })]);
  // Regel nach dem Land des aktuellen Schuljahres (jede Frist rechnet der Kern nach ihrem eigenen Schuljahr)
  const sy = (await call("school_years").catch(() => [])).find((x) => x.id === yearId());
  const rule = await call("retention_rule", { land: sy?.land ?? "NRW" });
  const due = groups.filter((g) => g.due).reduce((n, g) => n + g.persons, 0);
  const result = el("p", { class: "toastline" });
  // eigene Frist in Monaten nach Schuljahresende
  const own = await call("retention_months", {});
  const ownOn = el("input", { type: "checkbox" });
  ownOn.checked = own != null;
  const ownMonths = el("input", { type: "number", min: 0, max: 120, value: own ?? 12, style: "width: 5em" });
  const noLand = (sy?.land ?? "").toUpperCase() === "XX";
  const ownBlock = section("Eigene Löschfrist",
    el("div", { class: "row" },
      el("label", { class: "check" }, ownOn, " Eigene Frist:"), ownMonths, el("span", {}, " Monate nach Schuljahresende"),
      el("button", { onclick: () => guarded(() => call("set_retention_months", { months: ownOn.checked ? Number(ownMonths.value) : null }), () => { toast("Löschfrist gespeichert."); render(); }) }, "Speichern")),
    el("p", { class: "muted small" }, noLand
      ? "Ohne Bundesland gilt deine eigene Frist; ohne sie erinnert NoKuS vorläufig wie in NRW. Stimme die Frist mit deiner Schulleitung ab."
      : "Du kannst früher löschen, als das Land verlangt, aber nicht später: Es gilt die frühere der beiden Fristen."));
  $("#view").replaceChildren(backBar(), el("div", { class: "list" },
    section("Fristen",
      groups.length ? groups.map(retentionGroupView)
        : el("p", { class: "muted" }, "Keine Personen gespeichert."),
      el("p", { class: "muted small" }, rule.text)),
    holds.length ? section("Zurückgestellt",
      holds.map((h) => el("div", { class: "row person" },
        el("span", {}, el("strong", {}, `${h.last_name}, ${h.first_name}`),
          el("span", { class: "muted small" }, ` · bis ${dateDe(h.until)} · ${h.reason}`)),
        h.expired ? el("span", { class: "badge over" }, "Datum erreicht") : null,
        el("button", { onclick: () => holdDialog(h.person_id, `${h.first_name} ${h.last_name}`) }, "Ändern …"))),
      el("p", { class: "muted small" }, "Zurückstellen geht im Notenbuch: Zeile anklicken, dann „Löschung zurückstellen …“.")) : null,
    ownBlock,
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
      el("p", { class: "muted small" }, "Gelöscht werden Namen, Noten, Leistungswerte, Eindrücke, Fehlzeiten, Vermerke und Sitzplätze dieser Personen, dazu Lerngruppen und Schuljahre, die dadurch leer sind. Über den Abgleich auch auf dem gekoppelten iPad. Selbst erstellte Sicherungsdateien löschst du selbst."),
      pseudonyms ? el("p", { class: "muted small" }, "Mit der Person verschwindet auch ihr Dauerkürzel. Prüfe das Korrektur-Profil im Archiv-Vault und andere Dateien, die du unter dem Kürzel angelegt hast, und lösche sie ebenfalls.") : null) : null,
    result,
    log.length ? section("Löschprotokoll", log.map((e) => el("div", { class: "small" }, `${dateDe(e.done_on)}: ${e.persons} Personen, ${e.courses} Lerngruppen, ${e.school_years} Schuljahre`))) : null));
}

// ------------------------------------------------------------ Papierkorb

/// Gelöschte Leistungen und Gesprächsnotizen der letzten 30 Tage (nur dieses Gerät).
async function renderTrash() {
  const list = await call("trash_list", {});
  const again = () => render();
  const kind = { assessment: "Leistung", person_note: "Notiz" };
  $("#view").replaceChildren(backBar(), el("div", { class: "list" },
    section("Papierkorb",
      list.length ? list.map((t) => el("div", { class: "row person" },
        el("span", {}, t.label,
          el("span", { class: "muted small" }, ` · ${kind[t.kind] ?? t.kind} · gelöscht ${dateDe(t.deleted_on)} · noch ${t.days_left} ${t.days_left === 1 ? "Tag" : "Tage"}`)),
        el("span", { class: "row", style: "margin-top: 0" },
          el("button", { onclick: () => guarded(() => call("restore_trash", { trash_id: t.id }), async () => { toast("Wiederhergestellt."); await refreshOpenCount(); again(); }) }, "Wiederherstellen"),
          el("button", { class: "ghost", title: "Endgültig löschen", onclick: () => confirm("Endgültig löschen? Das lässt sich nicht rückgängig machen.") && guarded(() => call("delete_trash", { trash_id: t.id }), again) }, "×"))))
        : el("p", { class: "muted" }, "Der Papierkorb ist leer."),
      list.length ? el("div", { class: "row" },
        el("button", { class: "danger", onclick: () => confirm(`${list.length} Einträge endgültig löschen?`) && guarded(() => call("empty_trash", {}), again) }, "Papierkorb leeren")) : null,
      el("p", { class: "muted small" }, "Gelöschte Leistungen (mit allen Werten) und Gesprächsnotizen bleiben 30 Tage hier und verschwinden dann von selbst. Der Papierkorb gilt nur für dieses Gerät: Gelöscht wird auch auf dem iPad, wiederhergestellt wird von hier aus – danach ist der Eintrag auf beiden Geräten wieder da. Mit der Löschfrist einer Person oder Lerngruppe verschwinden auch ihre Einträge im Papierkorb."))));
}

// ------------------------------------------------------------ Textbausteine

/// Liste für Kommentarfelder (`list="snippetlist"`): Vorschläge beim Tippen.
async function refreshSnippetList() {
  const list = await call("snippets", {}).catch(() => []);
  let dl = document.getElementById("snippetlist");
  if (!dl) {
    dl = el("datalist", { id: "snippetlist" });
    document.body.append(dl);
  }
  dl.replaceChildren(...list.map((s) => el("option", { value: s })));
  return list;
}

/// Knöpfe mit den Textbausteinen; ein Klick hängt den Baustein an das Feld an.
async function snippetChips(input) {
  const list = await refreshSnippetList();
  if (!list.length) return null;
  return el("div", { class: "chips" }, list.map((s) => el("button", {
    type: "button",
    onclick: () => {
      const v = input.value.trim();
      input.value = v ? `${v}; ${s}` : s;
      input.focus();
    },
  }, s)));
}

async function renderSnippets() {
  const list = await call("snippets", {});
  const area = el("textarea", { rows: Math.max(8, list.length + 2), style: "width: 100%" }, list.join("\n"));
  const save = (reset) => guarded(() => call("set_snippets", { list: area.value.split("\n"), reset }), async () => { toast(reset ? "Vorgabe wiederhergestellt." : "Gespeichert."); await refreshSnippetList(); render(); });
  $("#view").replaceChildren(backBar(), el("div", { class: "list" },
    section("Textbausteine für Kommentare",
      area,
      el("div", { class: "row" },
        el("button", { class: "primary", onclick: () => save(false) }, "Speichern"),
        el("button", { onclick: () => confirm("Eigene Liste verwerfen und die Vorgabe wiederherstellen?") && save(true) }, "Vorgabe wiederherstellen")),
      el("p", { class: "muted small" }, "Ein Baustein je Zeile, höchstens 120 Zeichen. Sie erscheinen als Knöpfe im Kommentar zu einem Eindruck und als Vorschlag beim Tippen; ein Klick hängt den Baustein an. Die Liste wird mit dem iPad abgeglichen. Bausteine landen im Kommentar und damit in der Auskunft – schreibe sie so, wie Eltern sie lesen dürfen."))));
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
  const part = (p) => (p === "somi_q1" ? "SoMi 1. Quartal" : p === "somi_q2" ? "SoMi 2. Quartal" : p === "klausur" ? "Klausuren (KG)" : "SoMi Halbjahr");
  const exc = { yes: "entschuldigt", no: "unentschuldigt", open: "offen" };
  const doc = el("article", { class: "selfdoc" },
    el("h1", {}, "Auskunft über gespeicherte Daten"),
    el("p", {}, `${r.first_name} ${r.last_name} · ${r.course_label}`),
    el("p", { class: "muted small" }, `nach § 120 Abs. 9 SchulG NRW und Art. 15 DSGVO · Stand ${dateDe(isoToday())}`),
    el("p", {}, `Mitglied der Lerngruppe seit ${dateDe(r.member_from)}${r.member_to ? " bis " + dateDe(r.member_to) : ""}${(r.pauses ?? []).map((p) => `, nicht dabei vom ${dateDe(p.start)} bis ${dateDe(p.end)}`).join("")}`),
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
      el("ul", {}, r.notes.map((n) => el("li", {}, `${dateDe(n.date)}${n.from_course ? ` (aus ${n.from_course})` : ""}: ${n.text}`)))) : null,
    (r.checks ?? []).length ? el("section", {}, el("h2", {}, "Häkchen"),
      el("ul", {}, r.checks.map((c) => el("li", {}, c)))) : null,
    (r.extra ?? []).length ? el("section", {}, el("h2", {}, "Weitere gespeicherte Angaben"),
      el("ul", {}, r.extra.map((e) => el("li", {}, e)))) : null,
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

/// Vorschau des Noten42-Exports als Tabelle (13.12.2026): Name + Spalten in der Reihenfolge des
/// ersten Auftretens, Werte in Mono rechtsbündig, leer „–“ in text-3; ohne jeden Wert: Name in
/// text-3 und „nichts“. Breite Tabellen scrollen waagerecht.
function noten42Table(rows) {
  const keys = [];
  for (const r of rows) for (const c of r.cells ?? []) if (!keys.includes(c.key)) keys.push(c.key);
  const body = rows.map((r) => {
    const vals = new Map((r.cells ?? []).map((c) => [c.key, c.value]));
    const empty = !(r.cells ?? []).some((c) => c.value !== "");
    const name = el("td", { class: empty ? "ov-dim" : "" }, `${r.last_name}, ${r.first_name}`);
    if (empty) return el("tr", {}, name, el("td", { class: "ov-dim small", colspan: String(Math.max(1, keys.length)) }, "nichts"));
    return el("tr", {}, name, ...keys.map((k) => {
      const v = vals.get(k);
      return v ? el("td", { class: "mono ov-num" }, minus(v)) : el("td", { class: "mono ov-num ov-dim" }, "–");
    }));
  });
  return el("div", { class: "ov-hscroll" },
    el("table", { class: "plain ov-n42" },
      el("thead", {}, el("tr", {}, el("th", { class: "left" }, "Name"), ...keys.map((k) => el("th", { class: "ov-num" }, k)))),
      el("tbody", {}, body)));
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
        noten42Table(result.rows.filter((r) => r.internal_id !== null))
        , result.without_id.length || result.not_in_file.length
          ? el("p", { class: "small" }, `Nicht zugeordnet: ${[...result.without_id, result.not_in_file.length ? result.not_in_file.length + " Personen fehlen in der Datei" : ""].filter(Boolean).join(", ")}`) : null);
    } catch (e) { errP.textContent = String(e); }
  };
  sel.addEventListener("change", preview);
  openDialog(el("h3", {}, "Noten42-Datei füllen"),
    el("p", { class: "note" }, "Probe: Öffne die gefüllte Datei vor dem Weitergeben in Noten42 und prüfe die Werte. K1 und K2 sind die Punkte der ersten beiden Klausuren, KG setzt du im Notenbuch. Die Kursnote trägst du in Noten42 selbst ein."),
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
  // Land des aktuellen Schuljahres; ohne Schuljahr NRW
  const sy = (await call("school_years").catch(() => [])).find((x) => x.id === yearId());
  const land = sy?.land ?? "NRW";
  const tag = land === "NRW" ? "NRW" : land;
  const b = await call("legal_basis", { land });
  if (!b) {
    $("#view").replaceChildren(backBar(), el("div", { class: "list" },
      el("p", {}, el("strong", {}, land.toUpperCase() === "XX" ? "Für dieses Schuljahr ist kein Bundesland gewählt." : "Für dieses Bundesland sind die Rechtsgrundlagen noch nicht geprüft.")),
      el("p", { class: "muted small" }, "NoKuS zeigt deshalb keine Fristen und keine Vorschriften an. Die Notenverwaltung funktioniert wie gewohnt; Gewichte und Noten legst du fest.")));
    return;
  }
  // Je Norm auf- und zuklappbar, der Titel bleibt sichtbar (Rückmeldung vom 21.12.2026)
  const toggleAll = el("button", { class: "ghost" }, "Alle aufklappen");
  toggleAll.addEventListener("click", () => {
    const all = [...document.querySelectorAll("#view details.norm")];
    const open = !all.every((d) => d.open);
    all.forEach((d) => { d.open = open; });
    toggleAll.textContent = open ? "Alle zuklappen" : "Alle aufklappen";
  });
  $("#view").replaceChildren(backBar(), el("div", { class: "list" },
    el("p", {}, el("strong", {}, b.note)),
    el("p", { class: "muted small" }, b.disclaimer),
    el("div", { class: "row end" }, toggleAll),
    b.groups.map((g) => section(g.title, g.norms.map((n) => el("details", { class: "norm", id: `norm-${n.id}` },
      el("summary", {}, el("span", { class: "badge" }, tag), " ", el("strong", {}, n.title)),
      el("p", {}, n.text),
      el("p", { class: "small" }, "In NoKuS: ", n.in_app),
      el("p", { class: "muted small" }, n.source))))),
    section("Quellen und Stand", b.sources.map((s) => el("p", { class: "small" }, `${tag} · ${s}`)), el("p", { class: "muted small" }, b.checked))));
}

// ------------------------------------------------------------ Dauerkürzel (Modul „Pseudonyme für Korrekturen“, Datenmodell 3a)

const PSEUDONYM_INFO = [
  ["Wofür ist diese Liste?", "Du kannst Arbeiten unter einem Kürzel statt unter dem Namen bearbeiten – etwa Scans, Transkripte oder Korrekturhilfen, die nicht in NoKuS liegen. Die Liste in NoKuS ordnet jedem Kürzel den Namen zu. Sie ist der Schlüssel zu deinen Pseudonymen."],
  ["Was das bedeutet:", "Pseudonymisierte Daten bleiben personenbezogen (Art. 4 Nr. 5 DSGVO), solange es diese Liste gibt. Sie schützen aber, wenn ein Scan oder ein Dokument in falsche Hände gerät."],
  ["Regeln:", "Die Liste bleibt nur in NoKuS (verschlüsselt). Lege keine Kopie in Cloud-Ordnern ab. Ein Kürzel wird nie neu vergeben. Mit der Löschfrist der Person verschwindet auch ihr Kürzel – lösche dann auch die Dateien, die du unter dem Kürzel angelegt hast."],
  ["Grundlage:", "Leistungsbewertung nach Anlage 3 Nr. 10 VO-DV I. Für die Nutzung privater Geräte brauchst du die Genehmigung deiner Schulleitung."],
];

function pseudonymInfo() {
  return el("div", { class: "small" }, PSEUDONYM_INFO.map(([h, t]) => el("p", {}, el("strong", {}, h), " ", t)));
}

/// Schalter für die Einstellungen; Einschalten erst nach der Erklärung.
async function pseudonymSwitch() {
  const box = el("input", { type: "checkbox" });
  box.checked = await call("pseudonyms_on", {});
  box.addEventListener("change", () => {
    if (!box.checked) {
      if (!confirm("Modul ausschalten? Die Kürzel bleiben gespeichert, werden aber nicht mehr angezeigt.")) { box.checked = true; return; }
      guarded(() => call("set_pseudonyms_on", { on: false }));
      return;
    }
    box.checked = false;
    const d = openDialog(el("div", {},
      el("h3", {}, "Pseudonyme für Korrekturen"),
      pseudonymInfo(),
      el("div", { class: "row end" },
        el("button", { onclick: () => d.close() }, "Abbrechen"),
        el("button", { class: "primary", onclick: () => guarded(() => call("set_pseudonyms_on", { on: true }), () => { box.checked = true; d.close(); toast("Dauerkürzel eingeschaltet: im Kurs unter „Mehr …“."); }) }, "Einschalten"))));
  });
  return el("label", { class: "check" }, box, " Pseudonyme für Korrekturen (Dauerkürzel)");
}

/// Kürzelliste der aktuellen Lerngruppe: vergeben, Präfix, vorhandene Liste übernehmen, drucken.
async function codesDialog() {
  if (state.privacy) return;
  const c = state.course;
  const l = await guarded(() => call("course_codes", { course_id: c.id, today: isoToday() }));
  if (!l) return;
  const missing = l.entries.filter((e) => !e.code).length;
  const prefix = el("input", { value: l.prefix, style: "width: 7em; margin: 0" });
  const errP = el("p", { class: "error" });
  const rows = l.entries.map((e) => el("div", { class: "row person" },
    el("span", {}, `${e.last_name}, ${e.first_name}`, e.active ? null : el("span", { class: "muted small" }, " · nicht mehr in der Gruppe")),
    el("strong", { class: "mono" }, e.long || "–")));
  const d = openDialog(el("div", {},
    el("h3", {}, `Dauerkürzel · ${l.course_label}`),
    el("div", { class: "row" },
      el("span", {}, "Präfix"), prefix,
      el("button", { onclick: () => call("set_code_prefix", { course_id: c.id, prefix: prefix.value }).then(() => codesDialog(), (e) => { errP.textContent = String(e); }) }, "Ändern"),
      el("span", { class: "muted small" }, "bleibt beim Schuljahreswechsel, z. B. „9b“ auch in der 10")),
    errP,
    el("div", { class: "codelist" }, rows.length ? rows : el("p", { class: "muted" }, "Keine Personen.")),
    el("p", { class: "muted small" }, missing
      ? `${missing} ohne Kürzel. „Vergeben“ gibt ihnen alphabetisch nach Nachname die nächsten freien Nummern${l.high ? ` ab K${String(l.high + 1).padStart(2, "0")}` : ""}.`
      : `Höchste vergebene Nummer: K${String(l.high).padStart(2, "0")}. Kürzel werden nie neu vergeben.`),
    el("div", { class: "row end" },
      el("button", { onclick: () => codesImportDialog() }, "Vorhandene Liste übernehmen …"),
      el("button", { onclick: () => { d.close(); printCodes(l); } }, "Drucken …"),
      missing ? el("button", { class: "primary", onclick: () => guarded(() => call("assign_codes", { course_id: c.id, today: isoToday() }), (n) => { toast(`${n} Kürzel vergeben.`); codesDialog(); }) }, `Vergeben (${missing})`) : null,
      el("button", { class: missing ? "" : "primary", onclick: () => d.close() }, "Fertig"))));
}

// ------------------------------------------------------------ Häkchen-Listen

/// Tafel der Häkchen-Listen einer Lerngruppe: je Liste eine Spalte, je Person ein Kästchen.
async function checksDialog() {
  if (state.privacy) return;
  const c = state.course;
  const b = await guarded(() => call("check_board", { course_id: c.id, today: isoToday() }));
  if (!b) return;
  const errP = el("p", { class: "error" });
  // je Liste Fortschritt „12 von 24 abgehakt“ und die Frist als Pill; beide laufen beim Abhaken mit
  const counts = b.lists.map((l) => el("div", { class: "ov-checkprog" }, progress(l.done, l.total, "abgehakt")));
  const duePills = b.lists.map((l) => el("div", { class: "ov-checkdue" }, checklistDuePill(l)));
  const head = el("tr", {},
    el("th", {}), el("th", {}, "Name"),
    b.lists.map((l, i) => el("th", { class: "checkcol" },
      el("button", { class: "linkrow", title: "Titel, Frist, Löschen", onclick: () => checklistEditDialog(l) }, l.label),
      counts[i], duePills[i],
      l.done < l.total ? el("button", { class: "ghost small", onclick: () => guarded(() => call("check_all", { checklist_id: l.id, today: isoToday() }), () => { refreshOpenCount(); checksDialog(); }) }, "alle") : null)));
  // Wer noch Häkchen fehlen hat, steht oben (Reihenfolge sonst wie geliefert); beim Abhaken springt nichts
  const sortedRows = b.rows.map((r, i) => ({ r, i, open: r.marks.some((m) => !m) }))
    .sort((x, y) => (y.open - x.open) || (x.i - y.i)).map((x) => x.r);
  const rows = sortedRows.map((r, ri) => el("tr", {},
    el("td", { class: "nr" }, String(ri + 1)),
    el("td", {}, `${r.last_name}, ${r.first_name}`),
    r.marks.map((m, i) => {
      const box = el("input", { type: "checkbox", title: m ? `abgehakt am ${dateDe(m)}` : "" });
      box.checked = !!m;
      box.addEventListener("change", async () => {
        errP.textContent = "";
        try {
          await call("set_check", { checklist_id: b.lists[i].id, person_id: r.person_id, on: box.checked, today: isoToday() });
          b.lists[i].done += box.checked ? 1 : -1;
          counts[i].replaceChildren(progress(b.lists[i].done, b.lists[i].total, "abgehakt"));
          duePills[i].replaceChildren(checklistDuePill(b.lists[i]) ?? "");
          box.title = box.checked ? `abgehakt am ${dateDe(isoToday())}` : "";
          refreshOpenCount();
        } catch (e) { box.checked = !box.checked; errP.textContent = String(e); }
      });
      return el("td", { class: "checkcol" }, box);
    })));
  const label = el("input", { placeholder: "z. B. Einverständnis zurück", style: "width: 18em; margin: 0" });
  const due = el("input", { type: "date", title: "Frist (optional): danach stehen alle ohne Häkchen unter „Offen“", style: "margin: 0" });
  const add = () => call("add_checklist", { course_id: c.id, label: label.value, due: due.value || null })
    .then(() => { refreshOpenCount(); checksDialog(); }, (e) => { errP.textContent = String(e); });
  label.addEventListener("keydown", (k) => { if (k.key === "Enter") { k.preventDefault(); add(); } });
  const d = openDialog(el("div", {},
    el("h3", {}, `Häkchen-Listen · ${c.label}`),
    b.lists.length
      ? el("div", { class: "checktable" }, el("table", { class: "members" }, el("thead", {}, head), el("tbody", {}, rows)))
      : el("p", { class: "muted" }, "Noch keine Liste. Lege unten eine an, z. B. für Einverständniserklärungen, Exkursionsgeld oder die Lektüre."),
    el("div", { class: "row" }, el("span", {}, "Neue Liste"), label, el("span", { class: "muted small" }, "Frist"), due, el("button", { onclick: add }, "Anlegen")),
    errP,
    el("p", { class: "muted small" }, "Häkchen sind keine Noten und fließen in nichts ein. Mit Frist stehen danach alle ohne Häkchen unter „Offen“. Häkchen sind Personendaten: Sie stehen in der Auskunft und werden mit der Löschfrist gelöscht. Ein Klick auf den Titel ändert ihn oder löscht die Liste."),
    el("div", { class: "row end" }, el("button", { class: "primary", onclick: () => d.close() }, "Fertig"))));
  $("#dlg").classList.add("profile");
  $("#dlg").addEventListener("close", () => $("#dlg").classList.remove("profile"), { once: true });
}

/// Frist einer Häkchen-Liste als Pill: überfällig neg, in ≤ 3 Tagen late, sonst neutral „bis TT.MM.“.
/// Ohne Frist nichts; ist alles abgehakt, nur noch neutral.
function checklistDuePill(l) {
  if (!l.due) return null;
  const until = `bis ${dateDe(l.due).slice(0, 6)}`;
  if (l.done >= l.total) return pill(until);
  const late = daysSince(l.due);
  if (late > 0) return pill(`seit ${daysText(late)} überfällig`, "neg");
  if (late === 0) return pill("heute fällig", "late");
  return pill(until, late >= -3 ? "late" : "neutral");
}

function checklistEditDialog(l) {
  const label = el("input", { value: l.label });
  const due = el("input", { type: "date", value: l.due });
  const errP = el("p", { class: "error" });
  openDialog(el("div", {},
    el("h3", {}, "Liste ändern"),
    el("label", {}, "Titel", label),
    el("label", {}, "Frist (optional)", due),
    errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: () => call("update_checklist", { checklist_id: l.id, label: label.value, due: due.value || null })
        .then(() => { refreshOpenCount(); checksDialog(); }, (e) => { errP.textContent = String(e); }) }, "Speichern"),
      el("button", { class: "danger", onclick: () => confirm(`Liste „${l.label}“ mit allen Häkchen löschen?`) && call("delete_checklist", { checklist_id: l.id })
        .then(() => { refreshOpenCount(); checksDialog(); }, (e) => { errP.textContent = String(e); }) }, "Löschen"),
      el("button", { onclick: () => checksDialog() }, "Abbrechen"))));
}

function codesImportDialog() {
  const c = state.course;
  const text = el("textarea", { rows: 10, placeholder: "Eine Person je Zeile, z. B.\nK07 Muster, Anna\nBen Probe;K03" });
  const out = el("div", { class: "codelist" });
  let ok = 0;
  const apply = el("button", { class: "primary", disabled: true, onclick: () => guarded(() => call("apply_code_import", { course_id: c.id, text: text.value, today: isoToday() }), (n) => { toast(`${n} Kürzel übernommen.`); codesDialog(); }) }, "Übernehmen");
  const preview = async () => {
    const rows = await guarded(() => call("preview_code_import", { course_id: c.id, text: text.value, today: isoToday() }));
    if (!rows) return;
    ok = rows.filter((r) => !r.problem).length;
    out.replaceChildren(...rows.map((r) => el("div", { class: "row person" },
      el("span", {}, r.problem ? el("span", { class: "muted" }, r.text) : `${r.last_name}, ${r.first_name}`),
      r.problem ? el("span", { class: "error small" }, r.problem) : el("strong", { class: "mono" }, r.code))));
    apply.disabled = !ok;
    apply.textContent = `Übernehmen (${ok})`;
  };
  openDialog(el("div", {},
    el("h3", {}, "Vorhandene Kürzelliste übernehmen"),
    el("p", { class: "muted small" }, "Füge deine bisherige Liste ein (Kürzel und Name je Zeile, Reihenfolge egal). Übernommen werden nur Zeilen ohne Problem; vorhandene Kürzel werden nicht überschrieben."),
    text,
    el("div", { class: "row" }, el("button", { onclick: preview }, "Vorschau")),
    out,
    el("div", { class: "row end" }, el("button", { onclick: () => codesDialog() }, "Zurück"), apply)));
}

function printCodes(l) {
  const sorted = l.entries.filter((e) => e.code);
  printElement(el("article", { class: "selfdoc" },
    el("h1", {}, `Dauerkürzel · ${l.course_label}`),
    el("p", {}, `Stand ${dateDe(isoToday())} · vertraulich: Schlüssel zu den Pseudonymen, nicht in Cloud-Ordnern ablegen, nach Gebrauch vernichten.`),
    el("table", {}, el("tbody", {}, sorted.map((e) => el("tr", {}, el("td", { class: "mono" }, e.long), el("td", {}, `${e.last_name}, ${e.first_name}`)))))));
}

// ------------------------------------------------------------ Sichtschutz

function setPrivacy(on) {
  state.privacy = on;
  document.body.classList.toggle("privacy", on);
  $("#privacyBtn").classList.toggle("on", on);
  // Offene Dialoge (Auskunft, Personen, Teilnoten …) schließen, sonst blieben Namen stehen
  if (on) {
    const dlg = $("#dlg");
    if (dlg?.open) dlg.close();
    closeDetail();
  }
  render();
}
