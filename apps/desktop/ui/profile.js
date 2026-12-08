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
    fact("Vorschlag", p.proposal ? `≈ ${pl(p.proposal)}${p.proposal_alternative ? " / " + pl(p.proposal_alternative) : ""}` : "–"),
    fact("Note", p.set_grade ? pl(p.set_grade) : "–"),
    fact("Eindrücke", p.impressions.length ? String(p.impressions.length) : "keine",
      dist.length ? dist.map(([v, n]) => `${n}× ${minus(v)}`).join("  ") : null),
    fact("Fehlzeiten", p.absence_total ? `${p.absence_total} Std.` : "keine",
      p.absence_total ? `entsch. ${p.absence_excused} · unentsch. ${p.absence_unexcused}${p.absence_open ? " · offen " + p.absence_open : ""}` : null),
    fact("HA fehlt", String(marks("homework_missing").length)),
    fact("Material fehlt", String(marks("material_missing").length)),
    code === null ? null : fact("Dauerkürzel", code || "–", code ? null : "noch nicht vergeben"));

  const impressions = p.impressions.length
    ? p.impressions.map((i) => impressionRow(p, i, again))
    : [el("p", { class: "muted small" }, "Noch keine Eindrücke in diesem Halbjahr.")];

  const scores = p.scores.length
    ? p.scores.map((s) => el("div", { class: "row person" },
      el("span", {}, `${dateDe(s.date)} · ${s.title}`, el("span", { class: "muted small" }, ` · ${s.detail}`)),
      el("strong", { class: "mono" }, s.value === "nachschreiben" || s.value === "befreit" ? s.value : minus(s.value))))
    : [el("p", { class: "muted small" }, "Keine Leistungen.")];

  const absences = p.absences.map((a) => el("div", { class: "row person" },
    el("span", {}, `${dateDe(a.date)} · ${a.start} · ${a.periods} Std.`),
    el("span", { class: "muted small" }, a.excused === "yes" ? "entschuldigt" : a.excused === "no" ? "unentschuldigt" : "offen")));
  const markRows = p.marks.map((m) => el("div", { class: "row person" },
    el("span", {}, dateDe(m.date)), el("span", { class: "muted small" }, MARK_LABEL[m.kind] ?? m.kind)));

  // openDialog flacht nicht ab: alle Teile vorher zu einer Liste machen
  openDialog(...[
    head,
    facts,
    el("div", { class: "seclabel" }, "Eindrücke"),
    profileTalk ? null : el("p", { class: "muted small" }, "Wert anklicken ändert ihn, × löscht den Eindruck. Der Vorschlag rechnet sofort neu."),
    impressions,
    el("div", { class: "seclabel" }, "Leistungen"),
    scores,
    absences.length ? [el("div", { class: "seclabel" }, "Fehlzeiten"), ...absences] : null,
    markRows.length ? [el("div", { class: "seclabel" }, "HA und Material"), ...markRows] : null,
    p.warnings.length ? [el("div", { class: "seclabel" }, "Fristen und Vermerke"), ...p.warnings.map((w) => el("p", { class: "small" }, w))] : null,
    profileTalk ? null : notesSection(p, again),
  ].flat(3).filter(Boolean));
  $("#dlg").classList.add("profile");
  $("#dlg").addEventListener("close", () => $("#dlg").classList.remove("profile"), { once: true });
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
        el("button", { onclick: create }, "Notiz speichern"))),
    p.notes.map((n) => {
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
