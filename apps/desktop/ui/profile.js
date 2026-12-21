// NoKuS Desktop – Personenprofil (20 Konzept/Personenprofil, Startansicht, Bundesländer.md):
// alles zu einer Person im gewählten Halbjahr, Eindrücke nachträglich ändern, Gesprächsnotizen.
// „Gesprächsansicht“ blendet Kommentare und Notizen aus, damit sich der Bildschirm zeigen lässt.
"use strict";

let profileTalk = false;

const IMPRESSION_VALUES = ["++", "+", "o", "-", "--"];
const MARK_LABEL = { homework_missing: "HA fehlt", material_missing: "Material fehlt" };

/// Öffnet das Profil einer Person der aktuellen Lerngruppe im aktuellen Halbjahr.
async function openProfile(personId) {
  if (state.privacy) return;
  const p = await guarded(() => call("person_profile", { course_id: state.course.id, person_id: personId, half: state.half, today: isoToday() }));
  if (!p) return;
  if (!document.getElementById("snippetlist")) await refreshSnippetList();
  const code = (await call("pseudonyms_on", {}).catch(() => false))
    ? (await call("course_codes", { course_id: state.course.id, today: isoToday() }).catch(() => null))?.entries.find((e) => e.person_id === personId)?.long ?? ""
    : null;
  const again = async () => {
    await openProfile(personId);
    if (state.view === "course") render();
  };
  const pl = (x) => (state.bookScale === "Points" && !state.asGrades ? pointsLabel(x) : minus(x));
  const dist = IMPRESSION_VALUES.map((v) => [v, p.impressions.filter((i) => i.value === v).length]).filter(([, n]) => n);
  const marks = (k) => p.marks.filter((m) => m.kind === k);

  const head = el("div", { class: "profilehead" },
    el("div", {},
      el("h3", {}, `${p.first_name} ${p.last_name}`),
      el("p", { class: "muted small" }, `${p.course_label} · ${p.half}. Halbjahr (${dateDe(p.start)} – ${dateDe(p.end)})`)),
    el("div", { class: "row" },
      (() => {
        const b = el("button", { class: profileTalk ? "on" : "", title: "Blendet Kommentare und Gesprächsnotizen aus" }, profileTalk ? "Gesprächsansicht an" : "Gesprächsansicht");
        b.addEventListener("click", () => { profileTalk = !profileTalk; openProfile(personId); });
        return b;
      })(),
      el("button", { class: "primary", onclick: () => $("#dlg").close() }, "Fertig")));

  const facts = el("div", { class: "facts" },
    fact("Vorschlag", p.proposal ? `≈ ${pl(p.proposal)}${p.proposal_alternative ? " / " + pl(p.proposal_alternative) : ""}` : "–",
      p.total?.display ? `gerechnet ${p.total.display}` : null),
    fact("Note", p.set_grade ? pl(p.set_grade) : "–", [p.set_grade ? "gesetzt" : "noch nicht gesetzt",
      ...(p.quarter_grades ?? []).map((q) => `${q.quarter}. Q. ${pl(q.value)}`)].join(" · ")),
    fact("Eindrücke", p.impressions.length ? String(p.impressions.length) : "keine",
      dist.length ? dist.map(([v, n]) => `${n}× ${minus(v)}`).join("  ") : null),
    fact("Fehlzeiten", p.absence_total ? `${p.absence_total} Std.` : "keine", null),
    fact("HA fehlt", String(marks("homework_missing").length)),
    fact("Material fehlt", String(marks("material_missing").length)),
    code === null ? null : fact("Dauerkürzel", code || "–", code ? null : "noch nicht vergeben"));

  const impressions = p.impressions.length
    ? p.impressions.map((i) => impressionRow(p, i, again))
    : [el("p", { class: "muted small" }, "Noch keine Eindrücke in diesem Halbjahr.")];

  // Leistungen nach Bereich; der Kern schreibt nicht zählende als „<Bereich> (zählt nicht)“
  const OFF = " (zählt nicht)";
  const byArea = new Map();
  for (const s of p.scores) {
    const off = (s.detail ?? "").endsWith(OFF);
    const area = off ? s.detail.slice(0, -OFF.length) : (s.detail ?? "");
    if (!byArea.has(area)) byArea.set(area, []);
    byArea.get(area).push({ s, off });
  }
  const scores = p.scores.length
    ? [...byArea.entries()].map(([area, list]) => {
      const a = (p.areas ?? []).find((x) => x.label === area);
      return el("div", { class: "ov-area" },
        el("div", { class: "ov-head" }, el("strong", {}, area || "Ohne Bereich"),
          a ? el("span", { class: "mono" }, pl(a.grade), el("span", { class: "muted small" }, ` ${a.display}`)) : null),
        list.map(({ s, off }) => el("div", { class: `row person${off ? " ov-off" : ""}` },
          el("span", {}, `${dateDe(s.date)} · ${s.title}`, off ? el("span", { class: "muted small" }, " · zählt nicht") : null),
          el(off ? "s" : "strong", { class: "mono" }, s.value === "nachschreiben" || s.value === "befreit" ? s.value : minus(s.value)))));
    })
    : [el("p", { class: "muted small" }, "Keine Leistungen.")];

  // Fehlzeiten als Balken aus drei Teilen mit Legende (Nullen fallen weg), Zeilen mit Status-Pill
  const absParts = [
    { value: p.absence_excused, color: "var(--pos)", text: `entschuldigt ${p.absence_excused}` },
    { value: p.absence_unexcused, color: "var(--neg)", text: `unentschuldigt ${p.absence_unexcused}` },
    { value: p.absence_open, color: "var(--late)", text: `offen ${p.absence_open}` },
  ].filter((x) => x.value > 0);
  const absSummary = p.absence_total ? el("div", { class: "ov-abs" },
    segBar(absParts.map((x) => ({ value: x.value, color: x.color, label: x.text }))),
    el("div", { class: "ov-cap" }, legend(absParts), el("span", { class: "mono" }, `${p.absence_total} Std.`))) : null;
  const EXCUSED = { yes: ["entschuldigt", "pos"], no: ["unentschuldigt", "neg"], open: ["offen", "late"] };
  const absences = p.absences.map((a) => el("div", { class: "row person" },
    el("span", {}, `${dateDe(a.date)} · ${a.start} · ${a.periods} Std.`),
    pill(...(EXCUSED[a.excused] ?? EXCUSED.open))));
  // HA und Material: Anzahl je Art als Pill, darunter eine Zeile mit den Daten
  const markRows = Object.keys(MARK_LABEL).concat([...new Set(p.marks.map((m) => m.kind))].filter((k) => !MARK_LABEL[k]))
    .map((k) => [k, marks(k)]).filter(([, l]) => l.length)
    .map(([k, l]) => el("div", { class: "ov-marks" },
      pill(`${l.length}× ${MARK_LABEL[k] ?? k}`),
      el("span", { class: "muted small mono" }, l.map((m) => dateDe(m.date).slice(0, 6)).join(" · "))));

  // openDialog flacht nicht ab: alle Teile vorher zu einer Liste machen
  openDialog(...[
    head,
    facts,
    p.impressions.length ? [el("div", { class: "seclabel" }, "Eindrücke im Verlauf"), impressionChart(p.impressions)] : null,
    el("div", { class: "seclabel" }, "Leistungen im Verlauf"),
    gradeChart(p, pl),
    el("div", { class: "seclabel" }, "Eindrücke"),
    profileTalk ? null : el("p", { class: "muted small" }, "Wert anklicken ändert ihn, × löscht den Eindruck. Der Vorschlag rechnet sofort neu."),
    impressions,
    el("div", { class: "seclabel" }, "Leistungen"),
    scores,
    absences.length || absSummary ? [el("div", { class: "seclabel" }, "Fehlzeiten"), absSummary, ...absences] : null,
    markRows.length ? [el("div", { class: "seclabel" }, "HA und Material"), ...markRows] : null,
    p.warnings.length ? [el("div", { class: "seclabel" }, "Fristen und Vermerke"), ...p.warnings.map((w) => el("p", { class: "small" }, w))] : null,
    profileTalk ? null : notesSection(p, again),
  ].flat(3).filter(Boolean));
  $("#dlg").classList.add("profile");
  $("#dlg").addEventListener("close", () => $("#dlg").classList.remove("profile"), { once: true });
}

// ---------------------------------------------------------------- Grafiken

const SVGNS = "http://www.w3.org/2000/svg";
function svgEl(tag, attrs = {}, ...kids) {
  const e = document.createElementNS(SVGNS, tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, String(v));
  for (const k of kids) if (k) e.append(typeof k === "string" ? document.createTextNode(k) : k);
  return e;
}
const IMP_LEVEL = { "++": 2, "+": 1, "o": 0, "-": -1, "--": -2 };
const levelColor = (l) => (l > 0 ? "var(--pos)" : l < 0 ? "var(--neg)" : "var(--text2)");
const dayNum = (iso) => parseIso(iso).getTime() / 86400000;
/// Erstes und letztes Datum unter die Grafik
function dateLabels(svg, first, last, x0, x1, H) {
  const short = (iso) => dateDe(iso).slice(0, 6);
  if (first === last) { svg.append(svgEl("text", { x: x0, y: H - 6, "text-anchor": "middle", class: "axis" }, short(first))); return; }
  svg.append(svgEl("text", { x: x0, y: H - 6, "text-anchor": "start", class: "axis" }, short(first)),
    svgEl("text", { x: x1, y: H - 6, "text-anchor": "end", class: "axis" }, short(last)));
}

/// Eindrücke als Verlauf: ein Punkt je Stunde auf fünf Stufen, darunter die Verteilung.
function impressionChart(list) {
  const items = [...list].reverse(); // chronologisch
  const W = 640, H = 150, L = 34, R = 10, T = 10, B = 22;
  const days = items.map((i) => dayNum(i.date));
  const d0 = Math.min(...days), d1 = Math.max(...days);
  const x = (d) => (d1 === d0 ? (L + W - R) / 2 : L + ((d - d0) / (d1 - d0)) * (W - L - R));
  const y = (l) => T + ((2 - l) / 4) * (H - T - B);
  const svg = svgEl("svg", { viewBox: `0 0 ${W} ${H}`, class: "chart", role: "img", "aria-label": "Verlauf der Eindrücke" });
  for (const l of [2, 1, 0, -1, -2]) {
    svg.append(svgEl("line", { x1: L, x2: W - R, y1: y(l), y2: y(l), class: "grid" }),
      svgEl("text", { x: L - 8, y: y(l) + 4, "text-anchor": "end", class: "axis" }, minus(Object.keys(IMP_LEVEL).find((k) => IMP_LEVEL[k] === l))));
  }
  const pts = items.map((i, n) => [x(days[n]), y(IMP_LEVEL[i.value] ?? 0)]);
  if (pts.length > 1) svg.append(svgEl("polyline", { points: pts.map((p) => p.join(",")).join(" "), class: "trend" }));
  items.forEach((i, n) => {
    const l = IMP_LEVEL[i.value] ?? 0;
    svg.append(svgEl("circle", { cx: pts[n][0], cy: pts[n][1], r: 4.5, fill: l === 0 ? "var(--bg)" : levelColor(l), stroke: levelColor(l), "stroke-width": 1.5 },
      svgEl("title", {}, `${dateDe(i.date)}: ${minus(i.value)}${i.comment && !profileTalk ? " – " + i.comment : ""}`)));
  });
  dateLabels(svg, items[0].date, items[items.length - 1].date, x(d0), x(d1), H);
  const counts = [2, 1, 0, -1, -2].map((l) => [l, items.filter((i) => (IMP_LEVEL[i.value] ?? 0) === l).length]);
  const bar = el("div", { class: "distbar" }, counts.filter(([, n]) => n).map(([l, n]) =>
    el("span", { style: `flex: ${n}; background: ${levelColor(l)}; opacity: ${l === 0 ? 0.35 : Math.abs(l) === 2 ? 1 : 0.6}` })));
  const legend = el("div", { class: "row small mono", style: "gap: 14px; margin-top: 4px" }, counts.map(([l, n]) =>
    el("span", { style: `color: ${n ? levelColor(l) : "var(--text3)"}` }, `${n}× ${minus(Object.keys(IMP_LEVEL).find((k) => IMP_LEVEL[k] === l))}`)));
  return el("div", { class: "chartbox" }, svg, bar, legend);
}

const AREA_COLORS = ["var(--accent)", "#b0603a", "#2d6a4f", "#7a5a00", "#6b4fb0"];

/// Leistungen als Verlauf (1 oben, 6 unten), Farbe je oberstem Bereich, gestrichelt der Gesamtwert;
/// darüber die Bereiche mit Note groß und Wert klein.
function gradeChart(p, pl) {
  const areaNames = [...new Set([...(p.areas ?? []).map((a) => a.label), ...(p.grade_points ?? []).map((g) => g.area)])];
  const colorOf = (a) => AREA_COLORS[Math.max(0, areaNames.indexOf(a)) % AREA_COLORS.length];
  const head = el("div", { class: "areafacts" },
    (p.areas ?? []).map((a) => el("div", { class: "fact" }, el("div", { class: "muted small" }, a.label),
      el("div", { class: "mono", style: `color: ${colorOf(a.label)}` }, pl(a.grade)), el("div", { class: "muted small mono" }, a.display))),
    p.total ? el("div", { class: "fact" }, el("div", { class: "muted small" }, "Gesamt"),
      el("div", { class: "mono", style: "color: var(--accent)" }, pl(p.total.grade)), el("div", { class: "muted small mono" }, p.total.display)) : null);
  const pts = p.grade_points ?? [];
  if (!pts.length) return [head, el("p", { class: "muted small" }, "Noch keine Leistungen mit Wert.")];
  const W = 640, H = 190, L = 34, R = 44, T = 18, B = 22;
  const days = pts.map((g) => dayNum(g.date));
  const d0 = Math.min(...days), d1 = Math.max(...days);
  const x = (d) => (d1 === d0 ? (L + W - R) / 2 : L + ((d - d0) / (d1 - d0)) * (W - L - R));
  const y = (v) => T + ((Math.min(6.3, Math.max(0.67, v)) - 0.67) / (6.3 - 0.67)) * (H - T - B);
  const svg = svgEl("svg", { viewBox: `0 0 ${W} ${H}`, class: "chart", role: "img", "aria-label": "Verlauf der Leistungen" });
  for (let n = 1; n <= 6; n++) {
    svg.append(svgEl("line", { x1: L, x2: W - R, y1: y(n), y2: y(n), class: "grid" }),
      svgEl("text", { x: L - 8, y: y(n) + 4, "text-anchor": "end", class: "axis" }, String(n)));
  }
  if (p.total) {
    svg.append(svgEl("line", { x1: L, x2: W - R, y1: y(p.total.value), y2: y(p.total.value), class: "total" }),
      svgEl("text", { x: W - R + 6, y: y(p.total.value) + 4, class: "axis", style: "fill: var(--accent); font-weight: 600" }, pl(p.total.grade)));
  }
  pts.forEach((g, n) => {
    const cx = x(days[n]), cy = y(g.value);
    const mark = g.counts
      ? svgEl("circle", { cx, cy, r: 5, fill: colorOf(g.area) })
      : svgEl("rect", { x: cx - 4.5, y: cy - 4.5, width: 9, height: 9, fill: "none", stroke: colorOf(g.area), "stroke-width": 1.5 });
    mark.append(svgEl("title", {}, `${dateDe(g.date)} · ${g.label} (${g.area}): ${pl(g.grade)}${g.counts ? "" : " – zählt nicht"}`));
    svg.append(mark, svgEl("text", { x: cx, y: cy - 9, "text-anchor": "middle", class: "axis small" }, pl(g.grade)));
  });
  dateLabels(svg, pts[0].date, pts[pts.length - 1].date, x(d0), x(d1), H);
  const legend = el("div", { class: "row small", style: "gap: 14px; margin-top: 2px" },
    areaNames.map((a) => el("span", {}, el("span", { class: "dot", style: `background: ${colorOf(a)}` }), " ", a)),
    pts.some((g) => !g.counts) ? el("span", { class: "muted" }, "□ zählt nicht") : null);
  return [head, el("div", { class: "chartbox" }, svg, legend)];
}

function fact(label, value, sub) {
  return el("div", { class: "fact" },
    el("div", { class: "muted small" }, label),
    el("div", { class: "mono" }, value),
    sub ? el("div", { class: "muted small" }, sub) : null);
}

/// Ein Eindruck: Datum, Wert zum Umschalten, Kommentar, Löschen.
function impressionRow(p, i, after) {
  const d = parseIso(i.date);
  const date = `${WEEKDAYS_LONG[d.getDay()].slice(0, 2)} ${dateDe(i.date)}`;
  if (profileTalk) {
    return el("div", { class: "row person" }, el("span", {}, date), el("strong", { class: "mono" }, minus(i.value)));
  }
  const set = (value, comment) => guarded(() => call("set_impression", { lesson_id: i.lesson_id, person_id: p.person_id, value, comment }), after);
  const seg = el("div", { class: "seg" }, IMPRESSION_VALUES.map((v) => el("button", {
    class: v === i.value ? "on" : "",
    onclick: () => v !== i.value && set(v, null),
  }, minus(v))));
  const comment = el("input", { type: "text", placeholder: "Kommentar", value: i.comment, list: "snippetlist", style: "width: 220px" });
  comment.addEventListener("change", () => set(i.value, comment.value));
  comment.addEventListener("keydown", (e) => { if (e.key === "Enter") comment.blur(); });
  return el("div", { class: "row person" },
    el("span", {}, date),
    el("span", { class: "row", style: "margin-top: 0; align-items: center" }, seg, comment,
      el("button", { class: "ghost", title: "Eindruck löschen", onclick: () => set(null, null) }, "×")));
}

/// Gesprächsnotizen: neue oben, vorhandene ändern (leerer Text löscht). Mit Wiedervorlage steht
/// die Notiz ab dem Tag unter „Offen“.
function notesSection(p, after) {
  const save = (noteId, day, text) => call("save_person_note", { note_id: noteId, course_id: state.course.id, person_id: p.person_id, day, text });
  const follow = (noteId, day) => call("set_note_follow_up", { note_id: noteId, day: day || null });
  const newDate = el("input", { type: "date", value: isoToday() });
  const newFollow = el("input", { type: "date", title: "Wiedervorlage: ab diesem Tag unter „Offen“" });
  const newText = el("textarea", { rows: 2, placeholder: "z. B. Elternsprechtag: besprochen, vereinbart …", style: "width: 100%" });
  const create = () => newText.value.trim() && guarded(async () => {
    const id = await save(null, newDate.value || isoToday(), newText.value);
    if (id && newFollow.value) await follow(id, newFollow.value);
  }, () => { after(); refreshOpenCount(); });
  const label = (text, input) => el("label", { class: "row", style: "margin-top: 0; align-items: center; gap: 6px" }, el("span", { class: "muted small" }, text), input);
  return [
    el("div", { class: "seclabel" }, "Gesprächsnotizen"),
    el("div", { class: "item" },
      newText,
      el("div", { class: "row" }, label("Datum", newDate), label("Wiedervorlage", newFollow),
        el("button", { onclick: create }, "Notiz speichern")),
      el("p", { class: "muted small" }, "Nur, was für Unterricht und Leistung nötig ist. Keine Gesundheitsdaten oder Diagnosen.")),
    p.notes.map((n) => {
      // Aus der früheren Lerngruppe (Kurswechsel): nur lesen, bearbeiten dort
      if (n.from_course) {
        return el("div", { class: "item" },
          el("p", { class: "muted small" }, `${dateDe(n.date)} · aus ${n.from_course}`),
          el("p", {}, n.text));
      }
      const text = el("textarea", { rows: 2, style: "width: 100%" }, n.text);
      const day = el("input", { type: "date", value: n.date });
      const fu = el("input", { type: "date", value: n.follow_up, title: "Wiedervorlage: ab diesem Tag unter „Offen“" });
      const store = () => (text.value !== n.text || day.value !== n.date) && guarded(() => save(n.id, day.value || n.date, text.value), after);
      text.addEventListener("change", store);
      day.addEventListener("change", store);
      fu.addEventListener("change", () => guarded(() => follow(n.id, fu.value), () => { after(); refreshOpenCount(); }));
      const due = n.follow_up && n.follow_up <= isoToday();
      return el("div", { class: "item" }, text,
        el("div", { class: "row" }, label("Datum", day), label("Wiedervorlage", fu),
          due ? el("span", { class: "muted small" }, "fällig") : null,
          el("button", {
            class: "ghost",
            onclick: () => guarded(() => call("delete_person_note", { note_id: n.id }), () => { toast("Notiz gelöscht – 30 Tage im Papierkorb (Einstellungen)."); after(); refreshOpenCount(); }),
          }, "Löschen")));
    }),
    el("p", { class: "muted small" }, "Notizen sind Personendaten: Sie stehen in der Auskunft je Person und werden mit der Löschfrist gelöscht. Mit Wiedervorlage erscheint die Notiz ab dem Tag unter „Offen“."),
  ];
}
