// NoKuS Desktop – lesende Ansicht einer Sicherung vom iPad.
"use strict";

const { invoke } = window.__TAURI__.core;
const dialog = window.__TAURI__.dialog;

const state = {
  courses: [],
  course: null, // { id, label }
  view: "course", // "course" | "deadlines"
  half: 1,
  part: 0,
  tab: "book",
  table: null, // aktuelle Tabelle für CSV: { name, rows: [[...]] }
  picked: null,
};

const $ = (s) => document.querySelector(s);
const el = (tag, attrs = {}, ...children) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === "class") e.className = v;
    else if (k.startsWith("on")) e.addEventListener(k.slice(2), v);
    else if (v !== null && v !== undefined && v !== false) e.setAttribute(k, v);
  }
  for (const c of children.flat()) {
    if (c === null || c === undefined || c === false) continue;
    e.append(c instanceof Node ? c : document.createTextNode(String(c)));
  }
  return e;
};
const minus = (s) => (s ?? "").replaceAll("-", "−");
const fmt2 = (v) => v.toFixed(2).replace(".", ",");
const dateDe = (iso) => {
  if (!iso) return "";
  const [y, m, d] = iso.split("-");
  return `${d}.${m}.${y}`;
};
const showError = (target, e) => { $(target).textContent = e ? String(e) : ""; };

// ------------------------------------------------------------ Start

$("#pick").addEventListener("click", async () => {
  showError("#startError", "");
  const path = await dialog.open({
    multiple: false,
    filters: [{ name: "NoKuS-Sicherung", extensions: ["nokus-backup"] }],
  });
  if (!path) return;
  state.picked = path;
  $("#pickedName").textContent = path;
  $("#pwform").classList.remove("hidden");
  $("#pick").classList.add("hidden");
  $("#pw").focus();
});

$("#cancelPw").addEventListener("click", () => {
  state.picked = null;
  $("#pwform").classList.add("hidden");
  $("#pick").classList.remove("hidden");
});

$("#pwform").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  showError("#startError", "");
  try {
    const opened = await invoke("open_backup", { path: state.picked, password: $("#pw").value });
    $("#pw").value = "";
    state.courses = opened.courses;
    $("#yearLabel").textContent = `Schuljahr ${opened.school_year}`;
    $("#fileLabel").textContent = opened.file_name;
    renderCourses();
    $("#start").classList.add("hidden");
    $("#main").classList.remove("hidden");
    if (state.courses.length) selectCourse(state.courses[0]);
  } catch (e) {
    showError("#startError", e);
  }
});

$("#close").addEventListener("click", async () => {
  await invoke("close_backup");
  state.course = null;
  $("#main").classList.add("hidden");
  $("#start").classList.remove("hidden");
  $("#pwform").classList.add("hidden");
  $("#pick").classList.remove("hidden");
});

// ------------------------------------------------------------ Navigation

function renderCourses() {
  const box = $("#courses");
  box.replaceChildren(
    ...state.courses.map((c) =>
      el("button", { class: "navitem", "data-id": c.id, onclick: () => selectCourse(c) },
        el("span", {}, c.label), el("span", { class: "count" }, c.members))
    )
  );
}

function markNav() {
  document.querySelectorAll(".navitem").forEach((b) => {
    const on = state.view === "deadlines" ? b.dataset.view === "deadlines" : b.dataset.id === state.course?.id;
    b.classList.toggle("on", on);
  });
  const courseView = state.view === "course";
  for (const id of ["#halfSeg", "#partSeg", "#tabSeg", "#csv"]) $(id).classList.toggle("hidden", !courseView);
  $("#partSeg").classList.toggle("hidden", !courseView || state.tab !== "book");
}

function selectCourse(c) {
  state.course = c;
  state.view = "course";
  render();
}

document.querySelector('[data-view="deadlines"]').addEventListener("click", () => {
  state.view = "deadlines";
  render();
});

const segs = [["#halfSeg", "half"], ["#partSeg", "part"], ["#tabSeg", "tab"]];
for (const [sel, key] of segs) {
  $(sel).addEventListener("click", (ev) => {
    const b = ev.target.closest("button");
    if (!b) return;
    const v = b.dataset[key];
    state[key] = key === "tab" ? v : Number(v);
    $(sel).querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b));
    render();
  });
}

$("#csv").addEventListener("click", async () => {
  if (!state.table) return;
  const path = await dialog.save({
    defaultPath: `${state.table.name}.csv`,
    filters: [{ name: "CSV", extensions: ["csv"] }],
  });
  if (!path) return;
  const esc = (v) => (/[;"\n]/.test(v) ? `"${v.replaceAll('"', '""')}"` : v);
  const text = state.table.rows.map((r) => r.map((v) => esc(String(v ?? ""))).join(";")).join("\r\n");
  try {
    await invoke("write_text", { path, content: text });
  } catch (e) {
    showError("#error", e);
  }
});

async function render() {
  markNav();
  showError("#error", "");
  closeDetail();
  state.table = null;
  try {
    if (state.view === "deadlines") {
      $("#title").textContent = "Fristen";
      return await renderDeadlines();
    }
    $("#title").textContent = state.course.label;
    if (state.tab === "book") return await renderBook();
    if (state.tab === "matrix") return await renderMatrix();
    if (state.tab === "absences") return await renderAbsences();
    if (state.tab === "year") return await renderYear();
  } catch (e) {
    $("#view").replaceChildren(el("p", { class: "empty" }, String(e)));
  }
}

// ------------------------------------------------------------ Notenbuch

function display(v, scale) {
  if (v === null || v === undefined) return "";
  return scale === "Points" ? `${(17 - 3 * v).toFixed(1).replace(".", ",")} P` : fmt2(v);
}

async function renderBook() {
  const b = await invoke("gradebook", { course: state.course.id, half: state.half, part: state.part });
  const parts = b.scale === "Points" ? await invoke("part_grades", { course: state.course.id, half: state.half }) : [];
  const partKey = state.part === 1 ? "somi_q1" : state.part === 2 ? "somi_q2" : "somi";
  const partOf = (p) => parts.find(([q, k]) => q === p && k === partKey)?.[2] ?? "";
  const showPart = b.scale === "Points" && (state.part !== 0 || b.template === "OberstufeSchriftlich");
  const qn = state.half === 1 ? state.part : state.part + 2;
  const partTitle = state.part ? `SoMi ${qn}. Q.` : "SoMi Hj.";
  const top = b.nodes.filter((n) => !n.parent).sort((a, c) => a.position - c.position);
  const order = [];
  const walk = (p) => b.nodes.filter((n) => n.parent === p).sort((a, c) => a.position - c.position)
    .forEach((n) => (n.kind === "Group" ? walk(n.id) : n.kind === "Assessments" && order.push(n)));
  walk(null);
  const cols = order.flatMap((n) => b.assessments.filter(([a]) => a.node === n.id).map(([a, d]) => ({ a, d, node: n })));
  const hasImp = b.nodes.some((n) => n.kind === "Impressions");

  const head = el("tr", {},
    el("th", { class: "name" }, "Name"),
    hasImp && el("th", {}, "Eindrücke"),
    cols.map(({ a, d, node }) => el("th", { class: a.counts ? "" : "dim", title: `${node.label} · ${dateDe(d)}` }, a.label)),
    top.map((n) => el("th", {}, `Σ ${n.label}`)),
    el("th", {}, "Vorschlag"), showPart && el("th", {}, partTitle), state.part === 0 && el("th", {}, "Note"));

  const csv = [["Name", "Vorname", ...(hasImp ? ["Eindrücke"] : []), ...cols.map((c) => c.a.label),
    ...top.map((n) => `Σ ${n.label}`), "Vorschlag", "Note"]];

  const rows = b.rows.map((r) => {
    const imp = r.impression_result;
    const cells = cols.map(({ a }) => {
      const s = r.scores[a.id];
      if (!s) return el("td", { class: "val" }, "");
      const [raw, status] = s;
      const txt = status === "MakeupPending" ? "nachschr." : status === "Exempt" ? "befreit" : a.scale === "Percent" ? `${raw} %` : minus(raw);
      return el("td", { class: `val${a.counts ? "" : " dim"}` }, txt);
    });
    const sums = top.map((n) => {
      const nv = r.evaluation.nodes.find((x) => x.node === n.id);
      return el("td", { class: "sum" }, display(nv?.value, b.scale));
    });
    const prop = r.proposal ? `≈ ${minus(r.proposal.label)}${r.proposal.alternative ? " / " + minus(r.proposal.alternative) : ""}` : "";
    csv.push([r.last_name, r.first_name, ...(hasImp ? [imp ? display(imp.value, b.scale) : ""] : []),
      ...cols.map(({ a }) => { const s = r.scores[a.id]; return s ? s[0] : ""; }),
      ...top.map((n) => display(r.evaluation.nodes.find((x) => x.node === n.id)?.value, b.scale)),
      prop.replace("≈ ", ""), r.set_grade ?? ""]);
    const tr = el("tr", {},
      el("td", { class: "name" }, `${r.last_name}, ${r.first_name}`),
      hasImp && el("td", { class: "val" }, imp ? `${display(imp.value, b.scale)} (${imp.count})` : "–",
        imp?.below_threshold ? el("span", { class: "unc", title: "zu wenige Eindrücke" }, " !") : null),
      cells, sums,
      el("td", { class: "prop", title: "So wurde gerechnet" }, prop, r.evaluation.uncertain ? el("span", { class: "unc" }, " !") : null),
      showPart && el("td", { class: "grade" }, partOf(r.person_id)),
      state.part === 0 && el("td", { class: "grade" }, minus(r.set_grade ?? "")));
    tr.addEventListener("click", () => {
      document.querySelectorAll("tr.sel").forEach((x) => x.classList.remove("sel"));
      tr.classList.add("sel");
      showExplanation(b, r);
    });
    return tr;
  });

  state.table = { name: `Notenliste ${state.course.label} ${state.half}. Hj`, rows: csv };
  const period = state.part ? `Zwischenstand ${dateDe(b.start)} – ${dateDe(b.end)}` : `${dateDe(b.start)} – ${dateDe(b.end)}`;
  $("#view").replaceChildren(
    el("p", { class: "muted small", style: "margin: 8px 16px" }, `${period} · Zeile anklicken für „So wurde gerechnet“ und die Auskunft`),
    b.rows.length ? el("table", {}, el("thead", {}, head), el("tbody", {}, rows)) : el("p", { class: "empty" }, "Keine Personen."));
}

async function showExplanation(b, r) {
  const d = $("#detail");
  d.classList.remove("hidden");
  const lines = r.evaluation.explanation.map(minus).join("\n");
  const prop = r.proposal ? `${minus(r.proposal.label)}${r.proposal.alternative ? " / " + minus(r.proposal.alternative) + " (Grenzfall – du entscheidest)" : ""}` : "–";
  d.replaceChildren(
    el("h3", {}, `${r.first_name} ${r.last_name}`),
    el("p", { class: "muted small" }, "So wurde gerechnet"),
    el("pre", {}, lines || "Noch keine Werte."),
    el("p", {}, "Vorschlag: ", el("strong", { class: "mono" }, prop)),
    el("p", {}, "Gesetzte Note: ", el("strong", { class: "mono" }, minus(r.set_grade ?? "–"))),
    el("p", { class: "note" }, "Die Note setzt die Lehrkraft. NoKuS speichert nur die gesetzte Note, nie den Vorschlag."),
    el("button", { onclick: () => showReport(r.person_id) }, "Auskunft anzeigen (§ 120 Abs. 9 SchulG)"),
    el("button", { class: "ghost", onclick: closeDetail }, "Schließen"));
}

function closeDetail() { $("#detail").classList.add("hidden"); }

async function showReport(person) {
  const r = await invoke("person_report", { course: state.course.id, person });
  const d = $("#detail");
  const blocks = r.halves.map((h) => el("div", {},
    el("h4", {}, `${h.half}. Halbjahr (${dateDe(h.start)} – ${dateDe(h.end)})`),
    h.set_grade && el("p", {}, `Gesetzte Note: ${minus(h.set_grade)}`),
    h.part_grades.length ? el("p", {}, h.part_grades.map(([p, v]) => `${p === "somi_q1" ? "SoMi 1. Q." : p === "somi_q2" ? "SoMi 2. Q." : "SoMi Hj."}: ${v}`).join(" · ")) : null,
    el("p", { class: "small" }, el("strong", {}, "Leistungen: "), h.scores.length ? h.scores.map((s) => `${dateDe(s.date)} ${s.label} ${minus(s.value)}`).join(" · ") : "keine"),
    el("p", { class: "small" }, el("strong", {}, `Eindrücke (${h.impressions.length}): `),
      h.impressions.map((i) => `${dateDe(i.date)} ${minus(i.value)}${i.comment ? " – " + i.comment : ""}`).join(" · ") || "keine"),
    el("p", { class: "small" }, el("strong", {}, "Fehlzeiten: "),
      `${h.absence_totals.total} Std. (entschuldigt ${h.absence_totals.excused}, unentschuldigt ${h.absence_totals.unexcused}, offen ${h.absence_totals.open})`)));
  d.replaceChildren(
    el("h3", {}, `Auskunft · ${r.first_name} ${r.last_name}`),
    el("p", { class: "muted small" }, `${r.course_label} · Mitglied seit ${dateDe(r.member_from)}${r.member_to ? " bis " + dateDe(r.member_to) : ""}`),
    r.year_grade && el("p", {}, `Jahresnote: ${minus(r.year_grade)}`),
    blocks,
    el("p", { class: "note" }, "Als PDF erzeugst du die Auskunft am iPad (Rechenweg-Blatt → Auskunft als PDF)."),
    el("button", { class: "ghost", onclick: closeDetail }, "Schließen"));
}

// ------------------------------------------------------------ Stunden-Matrix

async function renderMatrix() {
  const [m, b] = await Promise.all([
    invoke("lesson_matrix", { course: state.course.id, half: state.half }),
    invoke("gradebook", { course: state.course.id, half: state.half, part: 0 }),
  ]);
  const lessons = m.matrix.lessons;
  const cell = new Map(m.matrix.cells.map(([p, l, v]) => [`${p}|${l}`, v]));
  const head = el("tr", {}, el("th", { class: "name" }, "Name"),
    lessons.map(([, d, s, status]) => el("th", { class: `lesson${status === "cancelled" ? " cancel" : ""}`, title: `${dateDe(d)} ${s}` },
      `${d.slice(8, 10)}.${d.slice(5, 7)}.`)));
  const csv = [["Name", "Vorname", ...lessons.map(([, d]) => dateDe(d))]];
  const rows = b.rows.map((r) => {
    const vals = lessons.map(([l]) => cell.get(`${r.person_id}|${l}`) ?? "");
    csv.push([r.last_name, r.first_name, ...vals]);
    return el("tr", {}, el("td", { class: "name" }, `${r.last_name}, ${r.first_name}`),
      vals.map((v) => {
        if (v === "fehlt") return el("td", { class: "val cell-abs" }, "f");
        if (v === "verspätet") return el("td", { class: "val cell-late" }, "v");
        const cls = v.startsWith("+") ? "pos" : v.startsWith("-") ? "neg" : "";
        return el("td", { class: `val ${cls}` }, minus(v));
      }));
  });
  state.table = { name: `Stunden ${state.course.label} ${state.half}. Hj`, rows: csv };
  $("#view").replaceChildren(
    el("p", { class: "muted small", style: "margin: 8px 16px" }, `${lessons.length} Stunden · f = fehlt, v = verspätet, durchgestrichen = entfallen`),
    el("table", {}, el("thead", {}, head), el("tbody", {}, rows)));
}

// ------------------------------------------------------------ Fehlzeiten

async function renderAbsences() {
  const rows = await invoke("absences", { course: state.course.id, half: state.half });
  const csv = [["Name", "Vorname", "Stunden", "entschuldigt", "unentschuldigt", "offen"]];
  const tr = rows.map((r) => {
    const t = r.totals;
    csv.push([r.last_name, r.first_name, t.total, t.excused, t.unexcused, t.open]);
    return el("tr", {}, el("td", { class: "name" }, `${r.last_name}, ${r.first_name}`),
      el("td", { class: "val" }, t.total || "–"), el("td", { class: "val" }, t.excused || ""),
      el("td", { class: "val neg" }, t.unexcused || ""), el("td", { class: "val unc" }, t.open || ""));
  });
  state.table = { name: `Fehlzeiten ${state.course.label} ${state.half}. Hj`, rows: csv };
  $("#view").replaceChildren(
    el("p", { class: "muted small", style: "margin: 8px 16px" }, "Einzelstunden (Doppelstunde = 2). Gründe und Atteste speichert NoKuS nicht."),
    el("table", {}, el("thead", {}, el("tr", {}, el("th", { class: "name" }, "Name"), el("th", {}, "Stunden"),
      el("th", {}, "entschuldigt"), el("th", {}, "unentschuldigt"), el("th", {}, "offen"))), el("tbody", {}, tr)));
}

// ------------------------------------------------------------ Jahresnote

async function renderYear() {
  const o = await invoke("year_overview", { course: state.course.id });
  if (!o.applicable) {
    $("#view").replaceChildren(el("p", { class: "empty" }, "In der Qualifikationsphase gilt das Halbjahresprinzip (§ 13 Abs. 1 APO-GOSt): keine Jahresnote."));
    return;
  }
  const csv = [["Name", "Vorname", "1. Halbjahr", "2. Halbjahr", "Vorschlag", "Jahresnote"]];
  const rows = o.rows.map((r) => {
    const prop = r.proposal ? minus(r.proposal.label) + (r.proposal.alternative ? " / " + minus(r.proposal.alternative) : "") : "";
    csv.push([r.last_name, r.first_name, r.half1 ?? "", r.half2 ?? "", prop, r.year_grade ?? ""]);
    const tr = el("tr", {}, el("td", { class: "name" }, `${r.last_name}, ${r.first_name}`),
      el("td", { class: "val" }, minus(r.half1 ?? "–")),
      el("td", { class: "val" }, minus(r.half2 ?? "–"), r.half2_is_set ? "" : el("span", { class: "muted" }, "*")),
      el("td", { class: "prop" }, prop ? `≈ ${prop}` : ""), el("td", { class: "grade" }, minus(r.year_grade ?? "")));
    tr.addEventListener("click", () => {
      const d = $("#detail");
      d.classList.remove("hidden");
      d.replaceChildren(el("h3", {}, `${r.first_name} ${r.last_name}`), el("pre", {}, r.explanation.join("\n")),
        el("button", { class: "ghost", onclick: closeDetail }, "Schließen"));
    });
    return tr;
  });
  state.table = { name: `Jahresnoten ${state.course.label}`, rows: csv };
  const share = o.share ? `Anteil 2. Halbjahr: ${Math.round(o.share[0] * 100)} % (festgelegt am ${dateDe(o.share[1])})` : "Anteil 2. Halbjahr noch nicht festgelegt (am iPad: Kursmenü → Jahresnote).";
  $("#view").replaceChildren(
    el("div", { class: "list" }, el("p", { class: "note" }, el("strong", {}, o.norm_title), el("br"), o.norm_text),
      el("p", {}, share), el("p", { class: "muted small" }, "* 2. Halbjahr noch ohne gesetzte Note – es zählt der Vorschlag.")),
    el("table", {}, el("thead", {}, el("tr", {}, el("th", { class: "name" }, "Name"), el("th", {}, "1. Halbjahr"),
      el("th", {}, "2. Halbjahr"), el("th", {}, "Vorschlag"), el("th", {}, "Jahresnote"))), el("tbody", {}, rows)));
}

// ------------------------------------------------------------ Fristen

async function renderDeadlines() {
  const items = await invoke("deadlines");
  if (!items.length) {
    $("#view").replaceChildren(el("p", { class: "empty" }, "Keine Fristen im aktuellen Halbjahr."));
    return;
  }
  const kind = { Mahnung: "Mahnung", Vermerk: "Zeugnisvermerk prüfen", Rueckmeldung: "Quartalsrückmeldung" };
  const today = new Date().toISOString().slice(0, 10);
  // Gruppen je Lerngruppe und Art: offene Personen aufgelistet, erledigte gezählt
  const groups = new Map();
  for (const i of items) {
    const k = `${i.course_label}|${i.kind}`;
    if (!groups.has(k)) groups.set(k, []);
    groups.get(k).push(i);
  }
  const blocks = [...groups.values()].map((g) => {
    const first = g[0];
    const open = g.filter((i) => !i.done_on);
    const done = g.length - open.length;
    const over = open.length && first.deadline < today;
    const people = open.map((i) => i.kind === "Rueckmeldung"
      ? `${i.last_name}, ${i.first_name}`
      : `${i.last_name}, ${i.first_name} (${minus(i.current)}${i.first_half ? ", Hj. " + minus(i.first_half) : ""})`);
    return el("div", { class: "item" },
      el("div", { class: "h" }, `${kind[first.kind]} · ${first.course_label}`,
        open.length === 0 ? el("span", { class: "badge done" }, "alle erledigt")
          : over ? el("span", { class: "badge over" }, `Frist ${dateDe(first.deadline)} überschritten`)
          : el("span", { class: "badge" }, `Frist ${dateDe(first.deadline)}`)),
      el("div", { class: "small" }, open.length ? `offen (${open.length}): ${people.join(" · ")}` : ""),
      el("div", { class: "muted small" }, `${done ? done + " erledigt · " : ""}NRW · ${first.norm}`));
  });
  $("#view").replaceChildren(el("div", { class: "list" }, blocks,
    el("p", { class: "note" }, "NoKuS erinnert nur. Erledigt vermerkst du am iPad.")));
}
