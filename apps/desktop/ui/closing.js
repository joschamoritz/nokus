// NoKuS Desktop – Abschluss-Prüfliste (20 Konzept/Abschluss-Prüfliste.md): „Offen“ in der
// Seitenleiste ab drei Wochen vor dem Notenschluss, „Abschluss prüfen …“ jederzeit im Notenbuch.
// Die Liste kommt aus dem Kern (closing_overview / closing_check), hier wird nur angezeigt.
"use strict";

/// Zahl neben „Offen“; „Offen“ erscheint nur, wenn etwas ansteht. Gibt die Lerngruppen zurück.
async function refreshOpenCount() {
  const btn = $("#openNav");
  if (!yearId() || !state.courses.length) {
    btn.classList.add("hidden");
    return [];
  }
  try {
    const list = await call("closing_overview", { school_year_id: yearId(), today: isoToday() });
    btn.classList.toggle("hidden", !list.length);
    // Sichtschutz verrät nichts: keine Anzahlen
    $("#openCount").textContent = state.privacy ? "" : String(list.reduce((n, c) => n + c.open, 0) || "");
    if (!list.length && state.view === "open") state.view = "today";
    return list;
  } catch {
    btn.classList.add("hidden");
    return [];
  }
}

async function renderOpen() {
  $("#title").textContent = "Offen";
  if (state.privacy) {
    $("#view").replaceChildren(el("div", { class: "empty" }, el("p", {}, "Sichtschutz an – die offenen Punkte sind verborgen."),
      el("button", { class: "primary", onclick: () => setPrivacy(false) }, "Sichtschutz beenden")));
    return;
  }
  const list = await refreshOpenCount();
  if (!list.length) {
    $("#view").replaceChildren(el("p", { class: "empty" }, "Nichts offen."));
    return;
  }
  $("#view").replaceChildren(el("div", { class: "list" },
    el("div", { class: "seclabel" }, "Halbjahresabschluss"),
    list.map((c) => closingBlock(c, `${c.course_label} · ${c.half}. Halbjahr`)),
    el("p", { class: "note" }, "NoKuS prüft nur und setzt nichts selbst. Die Liste erscheint drei Wochen vor dem Notenschluss und verschwindet mit dem Halbjahresende.")));
}

/// „Mehr … → Abschluss prüfen …“ im Notenbuch: Prüfliste dieser Lerngruppe, jederzeit.
async function closingDialog() {
  const c = await guarded(() => call("closing_check", { course_id: state.course.id, half: state.half, today: isoToday() }));
  if (!c) return;
  openDialog(el("h3", {}, `Abschluss prüfen · ${c.course_label}, ${c.half}. Halbjahr`),
    closingBlock(c, null),
    el("div", { class: "row" }, el("button", { class: "primary", onclick: () => $("#dlg").close() }, "Fertig")));
}

function closeLabel(c) {
  return `Notenschluss ${dateDe(c.grade_close)}${c.grade_close_set ? "" : " (14 Tage vor Halbjahresende)"}`;
}

/// Eine Lerngruppe: „muss“-Punkte, darunter „prüfen“-Punkte zum Abhaken.
function closingBlock(c, title) {
  const must = c.items.filter((i) => !i.is_check);
  const check = c.items.filter((i) => i.is_check);
  const who = (i) => (i.person_id ? `${i.last_name}, ${i.first_name}` : "Lerngruppe");
  const row = (i) => el("div", { class: `row person${i.seen ? " dim" : ""}` },
    el("span", {}, who(i), el("span", { class: "muted small" }, ` · ${minus(i.detail)}`)),
    i.is_check
      ? el("label", { class: "check" }, (() => {
        const box = el("input", { type: "checkbox" });
        box.checked = i.seen;
        box.addEventListener("change", () => guarded(
          () => call("set_closing_seen", { course_id: c.course_id, half: c.half, person_id: i.person_id, kind: i.kind, seen: box.checked, today: isoToday() }),
          () => refreshOpenCount()));
        return box;
      })(), " gesehen")
      : el("button", { class: "ghost", onclick: () => closingGo(c, i) }, "Öffnen"));
  return el("div", { class: "item" },
    el("div", { class: "h" }, title ?? closeLabel(c),
      el("span", { class: "badge" }, c.open ? `${c.open} offen` : "alles erledigt")),
    title ? el("div", { class: "muted small" }, closeLabel(c)) : null,
    must.length ? must.map(row) : el("p", { class: "small" }, "Alles, was das Zeugnis braucht, ist erledigt."),
    check.length ? [el("div", { class: "seclabel" }, "Prüfen"), ...check.map(row)] : null);
}

/// Führt zur Stelle, an der der Punkt erledigt wird.
async function closingGo(c, i) {
  if ($("#dlg").open) $("#dlg").close();
  if (i.kind === "vermerk") {
    // Fristen stehen unter „Stunden“
    state.view = "today";
    state.lesson = null;
    return render();
  }
  const course = state.courses.find((x) => x.id === c.course_id);
  if (!course) return;
  state.course = course;
  state.view = "course";
  state.lesson = null;
  state.half = c.half;
  state.part = 0;
  state.tab = i.kind === "absence_open" ? "absences" : i.kind === "year_grade_missing" ? "year" : "book";
  $("#halfSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", Number(x.dataset.half) === state.half));
  $("#partSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", Number(x.dataset.part) === 0));
  await render();
  if (i.kind === "noten42_not_filled" || i.kind === "noten42_changed") noten42FillDialog();
}
