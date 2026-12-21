// NoKuS Desktop – Stundenplan einrichten: erst der Weg (WebUntis, PDF oder Bild, selbst
// eintragen), dann das Wochenraster zum Prüfen und Ergänzen. Gegenstück zu TimetableImportView.swift;
// erkannt und gerechnet wird im Kern.
"use strict";

const PATTERN_DE = { all: "jede Woche", odd: "nur ungerade (uW)", even: "nur gerade (gW)" };
const PATTERN_SHORT = { odd: "uW", even: "gW" };

const TIMETABLE_SOURCES = [
  ["webuntis", "Aus WebUntis", "Mit dem Kalenderlink bleibt der Plan dauerhaft abgeglichen: Entfall, Raumänderungen und Zusatztermine erkennt NoKuS automatisch."],
  ["file", "Aus PDF oder Bild", "Untis-Ausdruck, Bildschirmfoto oder Foto der Wochenansicht. Gelesen wird nur auf diesem PC."],
  ["manual", "Selbst eintragen", "Direkt ins Wochenraster klicken und die Lerngruppe wählen."],
];

/// Seite „Stundenplan“: vorhandener Plan mit Ändern/Neu einlesen, sonst gleich die Auswahl der Wege.
async function timetableBlock(y) {
  const versions = await call("timetables", { school_year_id: y });
  const host = el("div", { class: "timetable" });
  const start = (source) => timetableSetup(host, y, versions, source);
  const current = versions[versions.length - 1];
  if (!current) {
    await start(null);
    return host;
  }
  host.append(section(`Stundenplan ab ${dateDe(current.valid_from)}`,
    planGrid(current.slots.map((s, i) => planEntry({ ...s, id: `p${i}`, include: true, notes: [] })), null),
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: () => start("manual") }, "Plan im Raster ändern …"),
      el("button", { onclick: () => start(null) }, "Neuen Plan einlesen …")),
    versions.length > 1
      ? el("p", { class: "muted small" }, "Frühere Pläne: " + versions.slice(0, -1).reverse().map((v) => `ab ${dateDe(v.valid_from)} (${v.slots.length} Termine)`).join(", "))
      : null,
    el("p", { class: "muted small" }, "Ab dem Gültigkeitsdatum werden die Stunden neu erzeugt. Stunden mit Eindrücken oder Anwesenheit bleiben erhalten und werden zur Prüfung angezeigt.")));
  return host;
}

function planEntry(r) {
  return {
    id: r.id, wd: r.weekday, start: r.start, end: r.end, pattern: r.pattern, room: r.room,
    title: r.include ? r.course_label : r.summary || "Aufsicht",
    excluded: !r.include, reason: r.include ? "" : r.skip_reason ?? "", notes: r.include ? r.notes ?? [] : [],
  };
}

/// Wochenraster ohne Datum. `free`-Einträge sind freie Felder (+).
function planGrid(entries, onTap) {
  const PER_MIN = 1.25, AXIS = 52, HEAD = 28;
  if (!entries.length) return el("p", { class: "empty" }, "Noch keine Stunden.");
  const from = Math.min(...entries.map((e) => minutes(e.start))) - 5;
  const to = Math.max(...entries.map((e) => minutes(e.end))) + 5;
  const lanes = weekLanes(entries);
  const col = `(100% - ${AXIS}px) / 5`;
  const grid = el("div", { class: "week", style: `height: ${HEAD + (to - from) * PER_MIN + 8}px` });
  WEEKDAYS.slice(0, 5).forEach((d, i) => grid.append(el("div", { class: "whead", style: `left: calc(${AXIS}px + ${col} * ${i}); width: calc(${col})` }, d)));
  for (const t of [...new Set(entries.filter((e) => !e.excluded).flatMap((e) => [e.start, e.end]))].sort()) {
    const y = HEAD + (minutes(t) - from) * PER_MIN;
    grid.append(el("div", { class: "wtime mono", style: `top: ${y - 7}px; width: ${AXIS - 6}px` }, t));
    grid.append(el("div", { class: "wline", style: `top: ${y}px; left: ${AXIS}px` }));
  }
  for (const e of entries) {
    const [lane, count] = lanes.get(e.id);
    const h = Math.max(18, (minutes(e.end) - minutes(e.start)) * PER_MIN) - 3;
    const place = `top: ${HEAD + (minutes(e.start) - from) * PER_MIN + 1}px; height: ${h}px; left: calc(${AXIS}px + ${col} * ${e.wd} + ${col} / ${count} * ${lane} + 3px); width: calc(${col} / ${count} - 6px)`;
    const when = `${WEEKDAYS[e.wd]} ${e.start}–${e.end}${PATTERN_SHORT[e.pattern] ? ` (${PATTERN_SHORT[e.pattern]})` : ""}`;
    if (e.free) {
      grid.append(el("button", { class: "wfree", style: place, title: `Stunde eintragen: ${when}`, "aria-label": `Frei: ${when}. Stunde eintragen`, onclick: () => onTap(e) },
        "+", PATTERN_SHORT[e.pattern] ? el("span", {}, PATTERN_SHORT[e.pattern]) : null));
      continue;
    }
    const kids = [
      el("strong", {}, e.title),
      PATTERN_SHORT[e.pattern] ? el("span", { class: "sub" }, PATTERN_SHORT[e.pattern]) : null,
      e.excluded ? el("span", { class: "sub" }, "nicht übernommen") : null,
      e.room ? el("span", { class: "room" }, e.room) : null,
      e.notes.length ? el("span", { class: "sub warn" }, "⚠ prüfen") : null,
    ];
    const attrs = {
      class: `wcard${e.excluded ? " skipped" : ""}`,
      style: `--c: ${e.excluded ? "var(--line-strong)" : colorFor(e.title) ?? "var(--accent)"}; ${place}`,
      title: [e.title, when, e.room, e.reason, ...e.notes].filter(Boolean).join(" · "),
    };
    grid.append(onTap ? el("button", { ...attrs, onclick: () => onTap(e) }, kids) : el("div", attrs, kids));
  }
  return grid;
}

/// Einrichtung: `source` null = Auswahl der Wege. Zeichnet sich bei jeder Änderung in `host` neu.
async function timetableSetup(host, y, versions, source) {
  const yearStart = state.overview.school_years.find((s) => s.id === y)?.start ?? yearFrom(y);
  const link = (await call("setting", { key: "webuntis_link" })) ?? "";
  const s = {
    source, link, from: yearFrom(y), rows: [], bell: await call("bell_schedule", {}), error: "", busy: false,
    ics: "", weeks: [], chosen: new Set(), linked: false, weeksOpen: false,
    boxes: [], fillDown: false, double: true, stamp: false, stampLabel: "", stampPattern: "all", stampRoom: "",
  };
  let nextId = 0;
  const row = (r) => ({ notes: [], summary: "", skip_reason: null, include: true, ...r, id: `r${nextId++}` });
  const fromProposal = (p) => row({ ...p, include: !p.skip_reason });
  const assignment = (r) => ({ course_label: r.course_label.trim(), weekday: r.weekday, start: r.start, end: r.end, periods: r.periods, pattern: r.pattern, room: r.room });
  const included = () => s.rows.filter((r) => r.include);
  const known = () => [...new Set([...state.courses.map((c) => c.label), ...included().map((r) => r.course_label)])].filter(Boolean).sort((a, b) => (sortKey(a) < sortKey(b) ? -1 : 1));
  const loadCurrent = () => { s.rows = (versions[versions.length - 1]?.slots ?? []).map(row); };
  if (source === "manual") loadCurrent();

  /// Führt `fn` aus, zeigt Fehler auf der Seite und zeichnet neu.
  const attempt = async (fn) => {
    s.error = "";
    s.busy = true;
    await draw();
    try { await fn(); } catch (e) { s.error = String(e); }
    s.busy = false;
    await draw();
  };
  const readRows = async () => {
    s.rows = (await call("preview_timetable", { ics_text: s.ics, valid_from: s.from, year_start: yearStart, weeks: [...s.chosen].sort() })).map(fromProposal);
  };
  const readCalendar = async (text) => {
    s.ics = text;
    s.rows = [];
    s.weeks = await call("timetable_weeks", { ics_text: text, valid_from: s.from, year_start: yearStart });
    s.chosen = new Set(s.weeks.filter((w) => w.automatic).map((w) => w.monday));
    await readRows();
  };
  const readBoxes = async () => {
    s.rows = (await call("preview_timetable_screenshot", { boxes: s.boxes, known_labels: state.courses.map((c) => c.label), valid_from: s.from, fill_down: s.fillDown })).map(fromProposal);
  };
  const other = () => el("button", { class: "ghost", onclick: () => timetableSetup(host, y, versions, null) }, "‹ Zurück zur Auswahl");

  const loadLink = () => attempt(async () => {
    const text = await invoke("fetch_calendar", { link: s.link.trim() });
    // Erst prüfen, ob ein Kalender kam; dann ist der Link richtig, auch wenn gerade Ferien sind
    await call("timetable_weeks", { ics_text: text, valid_from: s.from, year_start: yearStart });
    await call("set_setting", { key: "webuntis_link", value: s.link.trim() });
    s.linked = true;
    state.webuntis = null;
    await readCalendar(text);
  });
  const pickCalendar = async () => {
    const path = await dialog.open({ multiple: false, filters: [{ name: "Kalender", extensions: ["ics"] }] });
    if (path) await attempt(async () => { s.linked = false; await readCalendar(await invoke("read_text", { path })); });
  };
  const pickFile = async () => {
    const path = await dialog.open({ multiple: false, filters: [{ name: "PDF oder Bild", extensions: ["pdf", "png", "jpg", "jpeg", "bmp", "tif", "tiff", "webp", "heic"] }] });
    if (path) await attempt(async () => { s.boxes = await invoke("read_timetable_file", { path }); await readBoxes(); });
  };

  const chooser = () => section("Woher kommt dein Stundenplan?",
    el("div", { class: "ways" }, TIMETABLE_SOURCES.map(([key, title, detail]) =>
      el("button", { class: "way", onclick: () => { s.source = key; if (key === "manual") loadCurrent(); draw(); } },
        el("strong", {}, title), el("span", {}, detail)))),
    el("p", { class: "muted small" }, "Alle drei Wege führen in dasselbe Wochenraster. Dort prüfst und ergänzt du den Plan, bevor du ihn übernimmst."));

  const sourceSection = () => {
    if (s.source === "webuntis") {
      const input = el("input", { value: s.link, placeholder: "webcal://… oder https://…", "aria-label": "Kalenderlink" });
      const load = el("button", { class: "primary", onclick: loadLink }, "Plan mit diesem Link laden");
      load.disabled = s.busy || !s.link.trim();
      input.addEventListener("input", () => { s.link = input.value; load.disabled = s.busy || !s.link.trim(); });
      return section("Aus WebUntis",
        input,
        el("div", { class: "row" }, load, s.busy ? el("span", { class: "muted small" }, "Wird geladen …") : null),
        el("div", { class: "live" }, el("strong", {}, "Dauerhafter Abgleich mit WebUntis"),
          el("p", { class: "small" }, "Mit dem Link schaut NoKuS bei der Benutzung regelmäßig nach. Entfall, Raumänderungen und Zusatztermine erkennt es automatisch und zeigt sie dir als Vorschlag. Geändert wird erst, wenn du bestätigst.")),
        el("p", { class: "muted small" }, "In WebUntis: „Mein Stundenplan“ → ⋮ → „iCal-Abo verwalten“. Der Link enthält nur deinen Plan, keine Schülernamen. Er wird verschlüsselt gespeichert und mit dem iPad abgeglichen."),
        el("div", { class: "row" }, el("button", { onclick: pickCalendar }, "Kalenderdatei (.ics) wählen …"), other()),
        el("p", { class: "muted small" }, "Eine Datei ist nur eine Momentaufnahme. Den Abgleich gibt es nur mit dem Link."));
    }
    if (s.source === "file") {
      const pick = el("button", { class: "primary", onclick: pickFile }, "PDF oder Bild wählen …");
      pick.disabled = s.busy;
      return section("Aus PDF oder Bild",
        el("div", { class: "row" }, pick, s.busy ? el("span", { class: "muted small" }, "Wird gelesen …") : null, other()),
        el("p", { class: "muted small" }, "Am besten klappt das PDF aus Untis oder WebUntis. Bei Bildern: die ganze Woche mit den Wochentagen oben, möglichst groß. Die Datei wird nur auf diesem PC gelesen und nicht gespeichert."));
    }
    return section("Selbst eintragen",
      el("p", { class: "small" }, "Klicke auf ein freies Feld und wähle die Lerngruppe. Weichen die Zeiten deiner Schule ab, stelle zuerst die Stundenzeiten ein."),
      el("div", { class: "row" }, other()));
  };

  const weeksSection = () => {
    const chosen = s.weeks.filter((w) => s.chosen.has(w.monday));
    const d = el("details", {},
      el("summary", {}, `Gelesen aus: ${chosen.length ? chosen.map((w) => `KW ${w.week}`).join(", ") : "noch keiner Woche"}`),
      s.weeks.map((w) => {
        const on = el("input", { type: "checkbox" });
        on.checked = s.chosen.has(w.monday);
        on.addEventListener("change", () => {
          if (on.checked) s.chosen.add(w.monday); else s.chosen.delete(w.monday);
          attempt(async () => { s.rows = []; if (s.chosen.size) await readRows(); });
        });
        return el("label", { class: "check" }, on,
          ` KW ${w.week} (${w.odd ? "uW" : "gW"}) · ab ${dateDe(w.monday)} · ${w.lessons} ${w.lessons === 1 ? "Termin" : "Termine"} an ${w.days} ${w.days === 1 ? "Tag" : "Tagen"}${w.full ? "" : " · Ferien oder Ausfall"}`);
      }));
    d.open = s.weeksOpen;
    d.addEventListener("toggle", () => { s.weeksOpen = d.open; });
    return section("Wochen", d,
      el("p", { class: "muted small" }, "NoKuS nimmt von selbst volle Wochen ohne Ferien und großen Ausfall. Willst du andere, wähle sie hier; nimm am besten eine ungerade und eine gerade (uW und gW). Eine andere Auswahl liest den Plan neu ein."));
  };

  const tapped = (e) => {
    const stamp = s.stampLabel.trim();
    if (e.free) {
      const cell = { weekday: e.wd, start: e.start, end: e.end, periods: e.periods };
      if (s.stamp && stamp) {
        s.rows.push(row({ ...cell, course_label: stamp, room: s.stampRoom, pattern: e.pattern === "all" ? s.stampPattern : e.pattern }));
        return draw();
      }
      return slotDialog(row({ ...cell, course_label: "", room: "", pattern: e.pattern }), true);
    }
    const r = s.rows.find((x) => x.id === e.id);
    if (s.stamp && r.include && r.course_label === stamp) {
      s.rows = s.rows.filter((x) => x !== r);
      return draw();
    }
    return slotDialog(r, false);
  };

  /// Stunde eintragen oder ändern. Neu: Lerngruppe anklicken trägt sofort ein.
  const slotDialog = (r, isNew) => {
    const label = el("input", { value: r.course_label, placeholder: "z. B. 9b Deutsch", list: "planLabels" });
    const day = el("select", {}, WEEKDAYS.slice(0, 5).map((t, n) => el("option", { value: n }, t)));
    day.value = r.weekday;
    const start = el("input", { type: "time", value: r.start }), end = el("input", { type: "time", value: r.end });
    const pattern = el("select", {}, Object.entries(PATTERN_DE).map(([k, t]) => el("option", { value: k }, t)));
    pattern.value = r.pattern;
    const room = el("input", { value: r.room });
    const errP = el("p", { class: "error" });
    const save = async (name) => {
      if (!name.trim()) { errP.textContent = "Bitte eine Lerngruppe wählen oder eintragen."; return; }
      if (!start.value || !end.value || start.value >= end.value) { errP.textContent = "Der Beginn muss vor dem Ende liegen."; return; }
      try {
        const periods = await call("bell_periods", { start: start.value, end: end.value });
        Object.assign(r, { course_label: name.trim(), weekday: Number(day.value), start: start.value, end: end.value, periods, pattern: pattern.value, room: room.value.trim(), include: true, notes: [] });
        if (isNew) s.rows.push(r);
        $("#dlg").close();
        draw();
      } catch (e) { errP.textContent = String(e); }
    };
    const drop = (change) => { change(); $("#dlg").close(); draw(); };
    const labels = known();
    openDialog(
      el("h3", {}, `${WEEKDAYS[r.weekday]} ${r.start}–${r.end}`),
      r.skip_reason ? el("p", { class: "muted small" }, `${r.include ? "" : "Wird nicht übernommen: "}${r.skip_reason}`) : null,
      r.summary ? el("p", { class: "muted small" }, `Eingelesen: ${r.summary}`) : null,
      r.notes.map((n) => el("p", { class: "small warn" }, `⚠ ${n}`)),
      el("div", { class: "row" },
        el("label", {}, "Woche", pattern), el("label", {}, "Raum", room)),
      el("div", { class: "row" },
        el("label", {}, "Tag", day), el("label", {}, "Beginn", start), el("label", {}, "Ende", end)),
      labels.length ? el("div", { class: "field" }, el("span", { class: "small" }, isNew ? "Lerngruppe anklicken trägt die Stunde ein" : "Lerngruppe anklicken übernimmt sie für diese Stunde"),
        el("div", { class: "row" }, labels.map((l) => el("button", { class: l === r.course_label ? "on" : "", onclick: () => save(l) }, l)))) : null,
      el("label", {}, labels.length ? "Oder eine neue Lerngruppe" : "Lerngruppe", label),
      el("p", { class: "muted small" }, "Klasse oder Stufe, dann Fach (z. B. „Q1 Deutsch G3“). Gleiche Namen ergeben eine Lerngruppe."),
      el("datalist", { id: "planLabels" }, labels.map((l) => el("option", { value: l }))),
      errP,
      el("div", { class: "row" },
        el("button", { class: "primary", onclick: () => save(label.value) }, isNew ? "Eintragen" : "Fertig"),
        el("button", { onclick: () => $("#dlg").close() }, "Abbrechen"),
        !isNew && r.include && r.skip_reason ? el("button", { onclick: () => drop(() => { r.include = false; }) }, "Nicht übernehmen") : null,
        isNew ? null : el("button", { class: "danger", onclick: () => drop(() => { s.rows = s.rows.filter((x) => x !== r); }) }, "Aus dem Plan entfernen")));
  };

  /// Stundenzeiten der Schule
  const bellDialog = () => {
    const list = s.bell.map((p) => ({ ...p }));
    const box = el("div");
    const errP = el("p", { class: "error" });
    const drawBell = () => box.replaceChildren(
      list.map((p) => {
        const a = el("input", { type: "time", value: p.start, "aria-label": `Beginn der ${p.number}. Stunde` });
        const b = el("input", { type: "time", value: p.end, "aria-label": `Ende der ${p.number}. Stunde` });
        a.addEventListener("change", () => { p.start = a.value; });
        b.addEventListener("change", () => { p.end = b.value; });
        return el("div", { class: "row bell" }, el("span", {}, `${p.number}. Stunde`), a, "–", b);
      }).reduce((frag, e) => { frag.append(e); return frag; }, document.createDocumentFragment()),
      el("div", { class: "row" },
        el("button", { onclick: () => {
          const last = list[list.length - 1];
          const to = Math.min(23 * 60 + 55, minutes(last.end) + Math.max(5, minutes(last.end) - minutes(last.start)));
          list.push({ number: last.number + 1, start: last.end, end: `${String(Math.floor(to / 60)).padStart(2, "0")}:${String(to % 60).padStart(2, "0")}` });
          drawBell();
        } }, "Stunde anhängen"),
        list.length > 1 ? el("button", { class: "ghost", onclick: () => { list.pop(); drawBell(); } }, "Letzte entfernen") : null));
    drawBell();
    const store = async (periods) => {
      try {
        await call("set_bell_schedule", { periods });
        s.bell = await call("bell_schedule", {});
        $("#dlg").close();
        draw();
      } catch (e) { errP.textContent = String(e); }
    };
    openDialog(el("h3", {}, "Stundenzeiten"), box,
      el("p", { class: "muted small" }, "Zwei Stunden ohne Pause dazwischen bilden im Raster eine Doppelstunde. Ein schon übernommener Plan ändert sich dadurch nicht."),
      errP,
      el("div", { class: "row" },
        el("button", { class: "primary", onclick: () => store(list) }, "Sichern"),
        el("button", { onclick: () => $("#dlg").close() }, "Abbrechen"),
        el("button", { class: "ghost", onclick: () => store([]) }, "Vorlage wiederherstellen")));
  };

  const stampBar = () => {
    const label = el("input", { value: s.stampLabel, placeholder: "z. B. 9b Deutsch", "aria-label": "Lerngruppe" });
    label.addEventListener("change", () => { s.stampLabel = label.value; draw(); });
    const pattern = el("select", { "aria-label": "Woche" }, Object.entries(PATTERN_DE).map(([k, t]) => el("option", { value: k }, t)));
    pattern.value = s.stampPattern;
    pattern.addEventListener("change", () => { s.stampPattern = pattern.value; });
    const room = el("input", { value: s.stampRoom, placeholder: "Raum", "aria-label": "Raum" });
    room.addEventListener("change", () => { s.stampRoom = room.value.trim(); });
    const chosen = s.stampLabel.trim();
    return el("div", { class: "stampbar" },
      el("p", { class: "step" }, chosen
        ? `Schritt 2: Klicke im Raster alle Felder an, in denen „${chosen}“ Unterricht hat. Nochmal klicken entfernt die Stunde.`
        : "Schritt 1: Wähle eine Lerngruppe oder schreibe eine neue."),
      el("div", { class: "row" }, known().map((l) => el("button", { class: l === s.stampLabel ? "on" : "", "aria-pressed": String(l === s.stampLabel), onclick: () => { s.stampLabel = l; draw(); } }, l))),
      el("div", { class: "row" }, label, pattern, room));
  };

  const gridSection = async () => {
    const free = (await call("free_cells", { double: s.double, taken: s.rows.map(assignment) }))
      .map((c) => ({ ...c, id: `f${c.weekday}-${c.start}-${c.pattern}`, wd: c.weekday, free: true }));
    // Freie ungerade Woche links, freie gerade rechts neben der belegten
    const entries = [...free.filter((f) => f.pattern === "odd"), ...s.rows.map(planEntry), ...free.filter((f) => f.pattern !== "odd")];
    const mode = (stamp, text) => el("button", { class: s.stamp === stamp ? "on" : "", "aria-pressed": String(s.stamp === stamp), onclick: () => { s.stamp = stamp; draw(); } }, text);
    const box = (key, text, after) => {
      const c = el("input", { type: "checkbox" });
      c.checked = s[key];
      c.addEventListener("change", () => { s[key] = c.checked; after(); });
      return el("label", { class: "check" }, c, ` ${text}`);
    };
    const hints = [s.stamp
      ? "Schnell, wenn eine Lerngruppe mehrere Stunden hat: einmal wählen, dann alle ihre Felder anklicken. Danach die nächste Lerngruppe wählen."
      : "Freies Feld (+) anklicken: Stunde eintragen. Stunde anklicken: Lerngruppe, Zeit, Woche oder Raum ändern."];
    if (s.source === "webuntis") hints.push("Prüfe besonders uW/gW.");
    if (s.source === "file") hints.push("Aus der Datei gelesen – prüfe jede Stunde. In einer Wochenansicht aus WebUntis steht nicht, ob eine Stunde nur in ungeraden oder geraden Wochen (uW/gW) stattfindet; im Untis-Ausdruck schon.");
    if (s.rows.some((r) => !r.include)) hints.push("Gestrichelt mit Text: wird nicht übernommen (Aufsicht, Bereitschaft, Einzeltermin).");
    return section("Stundenplan",
      el("div", { class: "row" }, el("div", { class: "seg" }, mode(false, "Einzelne Stunden"), mode(true, "Ganze Lerngruppe")),
        el("button", { class: "ghost", onclick: bellDialog }, "Stundenzeiten …"),
        s.source === "manual" && s.rows.length ? el("button", { class: "ghost", onclick: () => { s.rows = []; draw(); } }, "Raster leeren") : null),
      s.stamp ? stampBar() : null,
      planGrid(entries, tapped),
      s.boxes.length ? box("fillDown", "Doppelstunden: Text steht nur in der ersten Stunde", () => attempt(readBoxes)) : null,
      box("double", "Freie Felder als Doppelstunden", draw),
      el("p", { class: "muted small" }, hints.join(" ")));
  };

  const applySection = () => {
    const from = el("input", { type: "date", value: s.from });
    from.addEventListener("change", () => { if (from.value) s.from = from.value; });
    const names = [...new Set(included().map((r) => r.course_label))].sort((a, b) => (sortKey(a) < sortKey(b) ? -1 : 1));
    const go = el("button", { class: "primary", onclick: () => attempt(async () => {
      const r = await call("apply_timetable", { school_year_id: y, valid_from: s.from, assignments: included().map(assignment) });
      toast(`Stundenplan übernommen: ${r.added} Stunden neu, ${r.kept} behalten, ${r.removed} entfernt${r.to_review ? `, ${r.to_review} zu prüfen` : ""}.${s.linked ? " Der Abgleich mit WebUntis läuft ab jetzt mit." : ""}`);
      await refresh();
      render();
    }) }, "Stundenplan übernehmen");
    go.disabled = s.busy || !names.length;
    return section(`${names.length} ${names.length === 1 ? "Lerngruppe" : "Lerngruppen"}`,
      names.length ? el("p", { class: "small" }, names.map((n) => `${n} (${included().filter((r) => r.course_label === n).length})`).join(" · ")) : null,
      el("label", {}, "Plan gilt ab", from),
      el("div", { class: "row" }, go));
  };

  /// Nur die letzte von mehreren überlappenden Zeichnungen zählt (das Raster fragt den Kern).
  let drawing = 0;
  async function draw() {
    const mine = ++drawing;
    const showsGrid = s.source === "manual" || s.rows.length;
    const grid = s.source && showsGrid ? await gridSection() : null;
    if (mine !== drawing) return;
    host.replaceChildren(...[
      s.source ? sourceSection() : chooser(),
      s.error ? el("p", { class: "error", role: "alert" }, s.error) : null,
      s.source === "webuntis" && s.weeks.length ? weeksSection() : null,
      grid,
      grid ? applySection() : null,
    ].filter(Boolean));
  }
  await draw();
}
