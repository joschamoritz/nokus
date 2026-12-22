// NoKuS Desktop – eigene Datenbank, Abgleich mit iPad und iPhone, Bearbeiten am Schreibtisch.
"use strict";

const { invoke } = window.__TAURI__.core;
const dialog = window.__TAURI__.dialog;
const events = window.__TAURI__.event;

const state = {
  overview: null, // Antwort von init(): Schuljahr, Lerngruppen, Kopplung, Einstellungen
  courses: [],
  course: null, // { id, label }
  view: "today", // "today" | "course" | "open" | "settings" (wie die Seitenleiste am iPad)
  settingsPage: null, // Unterseite der Einstellungen
  mode: localStorage.getItem("todayMode") || "day", // Tag oder Woche
  half: 1,
  part: 0,
  tab: "book",
  table: null, // aktuelle Tabelle für CSV: { name, rows: [[...]] }
  book: null, // zuletzt geladenes Notenbuch (für „+ Leistung“)
  picked: null,
  pairing: null, // { code, svg } während einer Kopplung
  pairPoll: null,
  asGrades: localStorage.getItem("pointsAsGrades") === "1", // Oberstufe: Punkte als Noten zeigen
  bookScale: null, // Skala des geöffneten Notenbuchs
  privacy: false, // Sichtschutz: Namen, Noten und Markierungen verborgen
  webuntis: null, // letzter WebUntis-Abruf
  day: null, // Unterrichtstag (JJJJ-MM-TT)
  lesson: null, // gewählte Stunde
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

// NoKuS-Marke wie am iPad (NoKuSMark.swift): fünf Punkte über einer Grundlinie, der zweite als Ring
// auf der Linie; Verbinder und Grundlinie 45 %. Farbe über `color` (currentColor). Nie neben Werten,
// nie im Sichtschutz (DESIGN.md, „NoKuS-Marke“). Optische Größen wie am iPad: unter 48 px Punkte
// größer, Ring mindestens 1,5 px, unter 24 px ohne Verbinder.
let markCount = 0;
function markSvg(width) {
  const id = `nkm${++markCount}`;
  const unit = 924 / width; // Icon-Pixel je Bildschirmpixel
  const R = 60 * (width < 48 ? 1.15 : 1);
  const ring = Math.max(18, 1.5 * unit);
  const dots = [[172, 512], [342, 632], [512, 392], [682, 512], [852, 392]];
  const lineW = (w) => Math.max(w, unit);
  const html = `<svg class="mark" width="${width}" height="${Math.round(width * 384 / 924)}" viewBox="50 320 924 384" aria-hidden="true">
    <mask id="${id}"><rect x="0" y="0" width="1024" height="1024" fill="#fff"/><circle cx="342" cy="632" r="${R}" fill="#000"/></mask>
    <g opacity=".45" mask="url(#${id})" stroke="currentColor" fill="none" stroke-linecap="round">
      <path d="M62 632H962" stroke-width="${lineW(12)}" stroke-linecap="butt"/>
      ${width < 24 ? "" : `<path d="M${dots.map((p) => p.join(" ")).join("L")}" stroke-width="${lineW(10)}" stroke-linejoin="round"/>`}
    </g>
    ${dots.map(([x, y], i) => i === 1
      ? `<circle cx="${x}" cy="${y}" r="${R - ring / 2}" fill="none" stroke="currentColor" stroke-width="${ring}"/>`
      : `<circle cx="${x}" cy="${y}" r="${R}" fill="currentColor"/>`).join("")}
  </svg>`;
  return document.createRange().createContextualFragment(html).firstElementChild;
}

// Platzhalter <span data-mark="72"> in index.html füllen
document.querySelectorAll("[data-mark]").forEach((s) => {
  const svg = markSvg(Number(s.dataset.mark));
  svg.classList.add(...s.classList);
  s.replaceWith(svg);
});
const minus = (s) => (s ?? "").replaceAll("-", "−");
/// Laufende Nummer vor dem Namen in Kurslisten (alphabetische Reihenfolge der Liste)
const nr = (i) => el("span", { class: "nr" }, `${i + 1}`);
/// Stellen einer Liste: Index der Person oder null (gelöschte Person, ausgegraute Zeile).
const mergeGaps = (members, gaps) => {
  const set = new Set(gaps);
  let next = 0;
  return Array.from({ length: members + gaps.length }, (_, pos) =>
    (next >= members || set.has(pos) ? null : next++));
};
const fmt2 = (v) => v.toFixed(2).replace(".", ",");
const dateDe = (iso) => {
  if (!iso) return "";
  const [y, m, d] = iso.split("-");
  return `${d}.${m}.${y}`;
};
const isoToday = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};
/// Vorgabe für „gilt ab“: heute, vor Schuljahresbeginn (Einrichtung in den Ferien) der erste Schultag.
const yearFrom = (yid) => {
  const o = state.overview;
  const sy = (o?.school_years ?? []).find((y) => y.id === (yid ?? o?.school_year_id));
  const t = isoToday();
  return sy && sy.start > t ? sy.start : t;
};
const showError = (target, e) => { $(target).textContent = e ? String(e) : ""; };
let toastTimer = null;
function toast(msg) {
  const t = $("#toast");
  t.textContent = msg;
  t.classList.remove("hidden");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.add("hidden"), 6000);
}

// ------------------------------------------------------------ App-Sperre (S5)

// Gesperrt wird beim Start und nach Leerlauf; durchgesetzt im Rust-Teil (kein Datenzugriff),
// hier nur der Sperrbildschirm und die Leerlaufuhr.
const lock = { minutes: 0, last: Date.now(), locked: false, timer: null };
for (const ev of ["pointerdown", "pointermove", "keydown", "wheel"]) {
  window.addEventListener(ev, () => { lock.last = Date.now(); }, { passive: true });
}

function showLock() {
  lock.locked = true;
  if ($("#dlg").open) $("#dlg").close();
  showError("#lockError", "");
  $("#lockScreen").classList.remove("hidden");
  $("#unlockBtn").focus();
}

async function tryUnlock() {
  showError("#lockError", "");
  $("#unlockBtn").disabled = true;
  try {
    if (await invoke("unlock")) {
      lock.locked = false;
      lock.last = Date.now();
      $("#lockScreen").classList.add("hidden");
      if (!state.overview) await boot();
      return;
    }
    showError("#lockError", "Nicht bestätigt. Versuche es noch einmal.");
  } catch (e) {
    showError("#lockError", e);
  } finally {
    $("#unlockBtn").disabled = false;
  }
}
$("#unlockBtn").addEventListener("click", tryUnlock);

/// Leerlaufuhr neu stellen (beim Start und nach Änderung der Einstellung).
function watchIdle(minutes) {
  lock.minutes = minutes;
  clearInterval(lock.timer);
  if (!minutes) return;
  lock.timer = setInterval(async () => {
    if (lock.locked || Date.now() - lock.last < lock.minutes * 60000) return;
    if (await invoke("lock_now").catch(() => false)) showLock();
  }, 15000);
}

// ------------------------------------------------------------ Start

async function boot() {
  const ls = await invoke("lock_state").catch(() => null);
  if (ls) watchIdle(ls.available ? ls.minutes : 0);
  if (ls?.locked) {
    showLock();
    tryUnlock(); // gleich fragen, wie am iPad mit Face ID
    return;
  }
  try {
    apply(await invoke("init"));
  } catch (e) {
    $("#start").classList.remove("hidden");
    showError("#startError", e);
    // Ausweg statt Sackgasse; bei einer Datenbank aus einer neueren Fassung nur aktualisieren
    if (!String(e).includes("aktualisieren")) $("#startFailed").classList.remove("hidden");
    await showCopyOffer();
    return;
  }
  $("#startFailed").classList.add("hidden");
  if (state.overview.school_year) {
    showMain();
    state.view = "today";
    await startDay();
    await applyStartView();
    render();
  } else {
    $("#start").classList.remove("hidden");
  }
  autoSync();
  syncNotes(true);
  await openedFromFile();
}

/// Mit Doppelklick auf eine .nokus-backup-Datei gestartet: gleich die Passwortabfrage zeigen
/// (einmal je Start; bei vorhandenen Daten erst nachfragen, wie unter Einstellungen › Gerät).
async function openedFromFile() {
  if (state.openedChecked) return;
  state.openedChecked = true;
  const path = await invoke("opened_file").catch(() => null);
  if (!path) return;
  if (state.overview?.school_year && !confirm("Diese Sicherung ersetzt alles auf diesem PC und hebt die Kopplung auf. Fortfahren?")) return;
  showBackupForm(path);
}

$("#privacyBtn").addEventListener("click", () => setPrivacy(!state.privacy));

function apply(o) {
  state.overview = o;
  state.courses = o.courses;
  const other = o.school_year_id && o.running_year_id && o.school_year_id !== o.running_year_id;
  const shown = (o.school_years ?? []).find((y) => y.id === o.school_year_id);
  const note = other ? (shown && shown.end < isoToday() ? " · abgeschlossen" : " · kommend") : "";
  $("#yearLabel").textContent = o.school_year ? `${o.demo ? "Beispiel · " : ""}Schuljahr ${o.school_year}${note}` : "Noch keine Daten";
  const mode = { off: "Abgleich aus", folder: "Abgleich: Cloud-Ordner", wlan: "Abgleich: WLAN" }[o.settings.mode] ?? "";
  $("#syncLabel").textContent = o.demo ? "Abgleich im Beispiel gesperrt" : o.pairings.length ? mode : "nicht gekoppelt";
  $("#demoBand").classList.toggle("hidden", !o.demo);
  $("#conflictCount").textContent = o.conflicts || "";
  renderCourses();
  markNav();
}

function showMain() {
  $("#start").classList.add("hidden");
  $("#main").classList.remove("hidden");
}

async function refresh() {
  apply(await invoke("init"));
  if (state.overview.school_year && !$("#start").classList.contains("hidden")) {
    showMain();
    state.view = "today";
    return render();
  }
}

$("#startPair").addEventListener("click", () => {
  showMain();
  state.view = "settings";
  state.settingsPage = "sync";
  render();
});

$("#startImport").addEventListener("click", pickBackup);
$("#startDemo").addEventListener("click", () => startDemo());
$("#endDemo").addEventListener("click", () => endDemo());

// ------------------------------------------------------------ Beispiel

/// „Beispiel ansehen“: erfundenes Schuljahr in eigener Datenbank, frisch zum heutigen Datum.
async function startDemo() {
  clearInterval(autoTimer);
  showError("#startError", "");
  try {
    apply(await invoke("start_demo"));
  } catch (e) {
    showError("#startError", e);
    showError("#error", e);
    return;
  }
  setPrivacy(false);
  showMain();
  state.view = "today";
  state.settingsPage = null;
  await startDay();
  render();
}

/// „Beispiel beenden“: zurück zu den echten Daten bzw. zum Startbildschirm.
async function endDemo() {
  apply(await invoke("end_demo"));
  state.settingsPage = null;
  if (state.overview.school_year) {
    state.view = "today";
    await startDay();
    render();
  } else {
    $("#main").classList.add("hidden");
    $("#start").classList.remove("hidden");
  }
  autoSync();
}

async function pickBackup() {
  showError("#startError", "");
  const path = await dialog.open({
    multiple: false,
    filters: [{ name: "NoKuS-Sicherung", extensions: ["nokus-backup"] }],
  });
  if (!path) return;
  showBackupForm(path);
}

/// Passwortabfrage für eine Sicherung auf der Startkarte
function showBackupForm(path) {
  state.picked = path;
  $("#main").classList.add("hidden");
  $("#start").classList.remove("hidden");
  $("#pickedName").textContent = path;
  $("#pwform").classList.remove("hidden");
  $("#pw").focus();
}

/// Startfehler: die jüngste automatische Wochenkopie anbieten, wenn es eine gibt (H3)
async function showCopyOffer() {
  const btn = $("#startCopy");
  const stamp = await invoke("auto_copy_info").catch(() => null);
  state.copyStamp = stamp;
  btn.classList.toggle("hidden", !stamp || $("#startFailed").classList.contains("hidden"));
  if (stamp) btn.textContent = `Kopie vom ${copyDate(stamp)} übernehmen …`;
}

function copyDate(stamp) {
  return new Date(stamp * 1000).toLocaleDateString("de-DE", { day: "numeric", month: "long", year: "numeric" });
}

$("#startCopy").addEventListener("click", async () => {
  if (!confirm(`Die automatische Kopie vom ${copyDate(state.copyStamp)} übernehmen? Was danach eingetragen wurde, fehlt in ihr. Der bisherige Stand wird nicht gelöscht, sondern im Datenordner zur Seite gelegt. Danach den Abgleich neu koppeln; das gekoppelte Gerät liefert dabei Neueres nach.`)) return;
  showError("#startError", "");
  try {
    apply(await invoke("restore_auto_copy"));
    $("#startFailed").classList.add("hidden");
    boot();
  } catch (e) {
    showError("#startError", e);
  }
});

$("#startRetry").addEventListener("click", () => { showError("#startError", ""); boot(); });
$("#startFresh").addEventListener("click", async () => {
  if (!confirm("Mit leeren Daten neu beginnen? Die bisherige Datenbank wird nicht gelöscht, sondern im Datenordner zur Seite gelegt.")) return;
  showError("#startError", "");
  try {
    apply(await invoke("start_fresh"));
    $("#startFailed").classList.add("hidden");
  } catch (e) {
    showError("#startError", e);
  }
});

$("#cancelPw").addEventListener("click", () => {
  state.picked = null;
  $("#pwform").classList.add("hidden");
  if (state.overview?.school_year) showMain();
});

$("#pwform").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  showError("#startError", "");
  try {
    apply(await invoke("import_backup", { path: state.picked, password: $("#pw").value }));
    $("#pw").value = "";
    $("#pwform").classList.add("hidden");
    showMain();
    state.view = "today";
    render();
    toast("Sicherung übernommen. Zum Abgleich den PC jetzt mit iPad oder iPhone koppeln.");
  } catch (e) {
    showError("#startError", e);
  }
});

// Abgleich im Hintergrund (WLAN): Ergebnis anzeigen und neu laden
events.listen("nokus-synced", async (ev) => {
  toast(ev.payload.message);
  await refresh();
  render();
});

// Cloud-Ordner: beim Start, dann alle 5 Sekunden nachsehen (billig, ohne Entschlüsseln) und
// abgleichen, sobald ein anderes Gerät etwas in den Ordner gelegt hat oder hier gespeichert
// wurde (entprellt: erst, wenn 5 Sekunden lang nichts Neues dazukam). Spätestens jede Minute.
const AUTO_CHECK_MS = 5000;
const AUTO_SYNC_MAX_MS = 60000;
let autoTimer = null;

/// Entscheidet anhand des Stands, ob jetzt abgeglichen wird. `seen`: Stand nach dem letzten
/// Abgleich, `prev`: Stand beim letzten Nachsehen.
function syncDue(stamp, seen, prev, sinceMs) {
  if (!seen) return true;
  if (stamp.folder !== seen.folder) return true;
  if (stamp.local !== seen.local && prev && stamp.local === prev.local) return true;
  return sinceMs >= AUTO_SYNC_MAX_MS;
}

function autoSync() {
  clearInterval(autoTimer);
  const o = state.overview;
  if (o.demo || o.settings.mode !== "folder" || !o.settings.folder) return;
  let seen = null; // Stand nach dem letzten Abgleich
  let prev = null; // Stand beim letzten Nachsehen
  let last = 0;
  let busy = false;
  const tick = async () => {
    if (busy || lock.locked) return;
    busy = true;
    try {
      const stamp = await invoke("sync_stamp");
      const due = syncDue(stamp, seen, prev, Date.now() - last);
      prev = stamp;
      if (due) {
        await run();
        last = Date.now();
        seen = prev = await invoke("sync_stamp");
      }
    } catch (e) {
      toast(String(e));
    } finally {
      busy = false;
    }
  };
  const run = async () => {
    try {
      const msg = await invoke("sync_folder");
      const before = state.overview.school_year;
      await refresh();
      if (!msg.startsWith("nichts Neues") || !before) {
        toast(msg);
        if (state.settingsPage !== "sync") render();
      }
    } catch (e) {
      toast(String(e));
    }
  };
  tick();
  autoTimer = setInterval(tick, AUTO_CHECK_MS);
}

// ------------------------------------------------------------ Navigation

function renderCourses() {
  const box = $("#courses");
  box.replaceChildren(
    ...state.courses.map((c) =>
      el("button", { class: "navitem", "data-id": c.id, onclick: () => selectCourse(c) },
        el("span", {}, subjectDot(c.label), c.label), el("span", { class: "count" }, c.members))
    )
  );
}

function markNav() {
  document.querySelectorAll(".navitem").forEach((b) => {
    const on = state.view === "course" ? b.dataset.id === state.course?.id : b.dataset.view === state.view;
    b.classList.toggle("on", on);
    // Lerngruppe der geöffneten Stunde leicht hervorheben: schnell ins Notenbuch (wie am iPad)
    if (b.dataset.id) {
      const lc = state.lessonCourse;
      const inLesson = state.view === "today" && !!state.lesson && lc?.lesson === state.lesson && lc.course === b.dataset.id;
      b.classList.toggle("lesson", inLesson);
      b.title = inLesson ? "Stunde geöffnet – zum Notenbuch" : "";
    }
  });
  const courseView = state.view === "course" && !!state.course;
  const book = courseView && state.tab === "book";
  for (const id of ["#halfSeg", "#tabSeg", ".more"]) $(id).classList.toggle("hidden", !courseView);
  $("#modeSeg").classList.toggle("hidden", state.view !== "today" || !!state.lesson);
  $("#modeSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", x.dataset.mode === state.mode));
  $("#tabSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", x.dataset.tab === state.tab));
  $("#partSeg").classList.toggle("hidden", !book);
  $("#addAssessment").classList.toggle("hidden", !book);
  $("#pointsSeg").classList.toggle("hidden", !book || state.bookScale !== "Points");
  $("#pointsSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", (x.dataset.grades === "1") === state.asGrades));
}

async function selectCourse(c) {
  // Neue Lerngruppe: im laufenden Halbjahr öffnen (ab dem 2. Halbjahr nicht mehr im ersten)
  if (state.course?.id !== c.id) {
    state.tab = "book";
    state.part = 0;
    const p = await call("periods", { course_id: c.id }).catch(() => null);
    state.half = p?.half2_start && isoToday() >= p.half2_start ? 2 : 1;
    $("#halfSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", Number(x.dataset.half) === state.half));
    $("#partSeg").querySelectorAll("button").forEach((x) => x.classList.toggle("on", Number(x.dataset.part) === 0));
  }
  state.course = c;
  state.view = "course";
  state.lesson = null;
  render();
}

// Oberstufe: Punkte oder Noten mit Tendenz anzeigen (nur Anzeige)
$("#pointsSeg").addEventListener("click", (ev) => {
  const b = ev.target.closest("button");
  if (!b) return;
  state.asGrades = b.dataset.grades === "1";
  localStorage.setItem("pointsAsGrades", state.asGrades ? "1" : "0");
  render();
});

// „Mehr …“: Seltenes, nach Häufigkeit geordnet
$("#moreBtn").addEventListener("click", (ev) => {
  ev.stopPropagation();
  $("#moreMenu").classList.toggle("hidden");
  $("#moreMenu").querySelector('[data-more="year"]').classList.toggle("hidden", state.bookScale === "Points");
  // Noten42 gibt es nur in NRW
  $("#moreMenu").querySelector('[data-more="noten42"]').classList.toggle("hidden", state.bookScale !== "Points" || !state.book?.nrw);
  call("pseudonyms_on", {}).then((on) => $("#moreMenu").querySelector('[data-more="codes"]').classList.toggle("hidden", !on), () => {});
});
document.addEventListener("click", () => $("#moreMenu").classList.add("hidden"));
$("#moreMenu").addEventListener("click", (ev) => {
  const b = ev.target.closest("button");
  if (!b) return;
  $("#moreMenu").classList.add("hidden");
  const what = b.dataset.more;
  if (what === "weights") return weightsDialog();
  if (what === "periods") return periodsDialog();
  if (what === "members") return membersDialog({ id: state.course.id, label: state.course.label });
  if (what === "csv") return saveCsv();
  if (what === "noten42") return noten42FillDialog();
  if (what === "closing") return closingDialog();
  if (what === "codes") return codesDialog();
  if (what === "checks") return checksDialog();
  state.tab = what;
  state.lesson = null;
  render();
});

for (const v of ["today", "open", "settings"]) {
  document.querySelector(`[data-view="${v}"]`).addEventListener("click", () => {
    state.view = v;
    state.lesson = null;
    state.settingsPage = null;
    render();
  });
}

$("#modeSeg").addEventListener("click", (ev) => {
  const b = ev.target.closest("button");
  if (!b) return;
  state.mode = b.dataset.mode;
  localStorage.setItem("todayMode", state.mode);
  render();
});

const segs = [["#halfSeg", "half"], ["#partSeg", "part"], ["#tabSeg", "tab"]];
for (const [sel, key] of segs) {
  $(sel).addEventListener("click", (ev) => {
    const b = ev.target.closest("button");
    if (!b) return;
    const v = b.dataset[key];
    state[key] = key === "tab" ? v : Number(v);
    if (key === "tab") state.lesson = null;
    $(sel).querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b));
    render();
  });
}

// Leerraum (Unicode White_Space), Steuerzeichen (Cc) und Formatzeichen (Cf, u. a. U+FEFF) als
// feste Liste (Unicode 16), gleich wie `csv_blank` in archive.rs und `csvBlank` in Export.swift.
const CSV_BLANK = [
  [0x0000, 0x0020], [0x007F, 0x00A0], [0x00AD, 0x00AD], [0x0600, 0x0605], [0x061C, 0x061C],
  [0x06DD, 0x06DD], [0x070F, 0x070F], [0x0890, 0x0891], [0x08E2, 0x08E2], [0x1680, 0x1680],
  [0x180E, 0x180E], [0x2000, 0x200F], [0x2028, 0x202F], [0x205F, 0x2064], [0x2066, 0x206F],
  [0x3000, 0x3000], [0xFEFF, 0xFEFF], [0xFFF9, 0xFFFB], [0x110BD, 0x110BD], [0x110CD, 0x110CD],
  [0x13430, 0x1343F], [0x1BCA0, 0x1BCA3], [0x1D173, 0x1D17A], [0xE0001, 0xE0001],
  [0xE0020, 0xE007F],
];

// Ein CSV-Feld, gleiche Regeln wie `csv_field` in archive.rs (dort beschrieben).
function csvField(v) {
  const formula = "=+-@";
  const skip = (c) => {
    if (c === '"') return true;
    const n = c.codePointAt(0);
    return CSV_BLANK.some(([a, b]) => n >= a && n <= b);
  };
  const chars = [...v];
  const first = chars.find((c) => !skip(c));
  let out = (first !== undefined && formula.includes(first)) || /^[\t\r]/.test(v) ? "'" : "";
  let pending = false;
  for (const c of chars) {
    if (pending) {
      if (formula.includes(c)) { out += "'"; pending = false; }
      else if (!skip(c)) pending = false;
    }
    out += c;
    // auch nach Tab (Tab als Trenner, Property-Test 19.12.2026)
    if (c === "," || c === "\t" || c === "\n" || c === "\r") pending = true;
  }
  return /[;,"\t\n\r]/.test(out) ? `"${out.replaceAll('"', '""')}"` : out;
}

async function saveCsv() {
  if (state.tab !== "book" && !state.table) { state.tab = "book"; await render(); }
  if (!state.table) return;
  const path = await dialog.save({
    defaultPath: `${state.table.name}.csv`,
    filters: [{ name: "CSV", extensions: ["csv"] }],
  });
  if (!path) return;
  // Gleiche Regeln wie im Kern (archive.rs, csv_field) und am iPad (Export.csv):
  // „+“, „-“, „=“, „@“ am Anfang liest Excel als Formel (Eindrücke): Apostroph davor, auch nach
  // Leerraum und nach jedem Komma (falls ein Programm Komma als Trenner nimmt); in
  // Anführungszeichen bei Semikolon, Komma, Anführungszeichen, Tab oder Zeilenumbruch
  // (Sicherheitsprüfung 14.12.2026, F-7dbd9cc723). Ebenso nach jedem Zeilenumbruch; davor
  // übersprungen werden Anführungszeichen und CSV_BLANK (zweite Prüfung 14.12.2026).
  const esc = csvField;
  // BOM, damit Excel die Umlaute als UTF-8 liest
  const text = "\uFEFF" + state.table.rows.map((r) => r.map((v) => esc(String(v ?? ""))).join(";")).join("\r\n");
  try {
    await invoke("write_text", { path, content: text });
    // Ablagehinweis: CSV ist unverschlüsselt, Cloud-Ordner synchronisieren sie sofort
    const cloud = /onedrive|icloud|dropbox|google ?drive|nextcloud|magentacloud/i.test(path);
    toast(cloud
      ? "Achtung: Der Ordner wird in eine Cloud abgeglichen. Die Datei enthält Schülerdaten unverschlüsselt – besser auf einem verschlüsselten Datenträger ablegen und nach Gebrauch löschen."
      : "Gespeichert. Die Datei enthält Schülerdaten unverschlüsselt – nur auf einem verschlüsselten Datenträger ablegen und nach Gebrauch löschen.");
  } catch (e) {
    showError("#error", e);
  }
}

async function render() {
  markNav();
  showError("#error", "");
  closeDetail();
  state.table = null;
  if (state.view !== "settings" || state.settingsPage !== "sync") stopPairPoll();
  try {
    // Höchstens alle 30 s neu rechnen (in der Stunde wird bei jedem Eindruck neu gezeichnet)
    if (state.view !== "open") refreshOpenCount(true);
    if (state.view === "today") return await renderToday();
    if (state.view === "open") return await renderOpen();
    if (state.view === "settings") return await renderSettings();
    if (!state.course) {
      $("#title").textContent = "";
      $("#view").replaceChildren(el("p", { class: "empty" }, "Noch keine Lerngruppen. Koppeln und abgleichen holt sie vom iPad oder iPhone."));
      return;
    }
    if (state.privacy) {
      $("#title").textContent = state.course.label;
      $("#view").replaceChildren(el("div", { class: "empty" }, el("p", {}, "Sichtschutz an – Notenbuch und Namen sind verborgen."),
        el("button", { class: "primary", onclick: () => setPrivacy(false) }, "Sichtschutz beenden")));
      return;
    }
    const sub = { matrix: "Anwesenheit und Eindrücke", absences: "Fehlzeiten", year: "Jahresnote", seats: "Sitzplan" }[state.tab];
    $("#title").replaceChildren(subjectDot(state.course.label), state.course.label, sub ? el("span", { class: "muted sub" }, ` · ${sub}`) : "");
    if (state.tab === "book") return await renderBook();
    if (state.tab === "course") return await renderCourseBook();
    if (state.tab === "matrix") return await renderMatrix();
    if (state.tab === "absences") return await renderAbsences();
    if (state.tab === "year") return await renderYear();
    if (state.tab === "seats") return await renderSeats();
  } catch (e) {
    $("#view").replaceChildren(el("p", { class: "empty" }, String(e)));
  }
}

// ------------------------------------------------------------ Bearbeiten: Zelle direkt ändern

/// Macht eine Tabellenzelle per Doppelklick editierbar; `save(text)` speichert (leer = löschen).
function editable(td, current, save, hint) {
  td.classList.add("edit");
  td.title = hint ?? "Doppelklick zum Ändern";
  td.addEventListener("dblclick", (ev) => {
    ev.stopPropagation();
    if (td.querySelector("input")) return;
    const input = el("input", { class: "cell", value: current ?? "" });
    td.replaceChildren(input);
    input.focus();
    input.select();
    let done = false;
    const finish = async (commit) => {
      if (done) return;
      done = true;
      const value = input.value.trim().replaceAll("−", "-");
      if (commit && value !== (current ?? "")) {
        try {
          await save(value);
          await render();
          return;
        } catch (e) {
          showError("#error", e);
        }
      }
      await render();
    };
    input.addEventListener("keydown", (k) => {
      if (k.key === "Enter") finish(true);
      if (k.key === "Escape") finish(false);
    });
    input.addEventListener("blur", () => finish(true));
  });
}

function openDialog(...children) {
  const d = $("#dlg");
  d.replaceChildren(...children);
  d.showModal();
  return d;
}


$("#addAssessment").addEventListener("click", () => {
  const b = state.book;
  if (!b) return;
  const nodes = b.nodes.filter((n) => n.kind === "Assessments");
  if (!nodes.length) return showError("#error", "Dieses Notenbuch hat keinen Bereich für Leistungen.");
  const label = el("input", { required: true, placeholder: "z. B. Klausur 2" });
  const on = el("input", { type: "date", value: isoToday(), required: true });
  const node = el("select", {}, nodes.map((n) => el("option", { value: n.id }, n.label)));
  const scale = el("select", {},
    el("option", { value: b.scale }, b.scale === "Points" ? "Punkte (0–15)" : b.scale === "Grades" ? "Ganze Noten (ohne Tendenz)" : "Noten mit Tendenz"),
    b.scale !== "Points" && el("option", { value: "Percent" }, "Prozent (über den Notenschlüssel)"));
  const errP = el("p", { class: "error" });
  // Bei „Prozent“ den Schlüssel zeigen, den diese Lerngruppe wirklich nutzt (nur Anzeige)
  const keyBox = el("div", { class: "ov-keybox hidden" });
  scale.addEventListener("change", async () => {
    keyBox.classList.toggle("hidden", scale.value !== "Percent");
    if (scale.value !== "Percent" || keyBox.childElementCount) return;
    try {
      const k = await call("course_grading_key", { course_id: state.course.id });
      keyBox.replaceChildren(
        el("span", { class: "muted small" }, k.points ? "Umrechnung in Punkte" : "Umrechnung in Noten"),
        gradingKeyView(coreKeySteps(k.steps), k.points),
        el("p", { class: "muted small" }, k.label));
    } catch (_) { /* nur Anzeige */ }
  });
  const form = el("form", { method: "dialog" },
    el("h3", {}, "Neue Leistung"),
    el("label", {}, "Bezeichnung", label),
    el("label", {}, "Datum", on),
    el("label", {}, "Bereich", node),
    el("label", {}, "Skala", scale),
    keyBox,
    errP,
    el("div", { class: "row" },
      el("button", { type: "submit", class: "primary" }, "Anlegen"),
      el("button", { type: "button", onclick: () => $("#dlg").close() }, "Abbrechen")));
  form.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    try {
      await invoke("add_assessment", { node: node.value, label: label.value, on: on.value, scale: scale.value });
      $("#dlg").close();
      render();
    } catch (e) {
      errP.textContent = String(e);
    }
  });
  openDialog(form);
  label.focus();
});

// ------------------------------------------------------------ Farben und eingeklappte Bereiche im Notenbuch

/// [[id, Farbe], …] aus dem Kern als Map
const colorMap = (list) => new Map((list ?? []).map(([id, c]) => [id, c]));

/// Eingeklappte Bereiche je Lerngruppe, nur auf diesem Gerät
function collapsedSet(courseId) {
  try { return new Set(JSON.parse(localStorage.getItem(`nokus.collapsed.${courseId}`) || "[]")); } catch { return new Set(); }
}
function saveCollapsed(courseId, set) {
  try { localStorage.setItem(`nokus.collapsed.${courseId}`, JSON.stringify([...set])); } catch { /* ohne Speicher bleibt es für diese Sitzung */ }
}

/// Farbknöpfe der Palette; `null` = keine eigene Farbe
function swatchRow(current, onPick, noneTitle) {
  const row = el("div", { class: "swatches" });
  const paint = (sel) => row.querySelectorAll(".swatch").forEach((x) => x.classList.toggle("on", Number(x.dataset.i) === sel));
  PALETTE.forEach(([name], i) => row.append(el("button", { type: "button", class: "swatch", "data-i": String(i), title: name, style: `background: ${paletteColor(i)}`, onclick: () => { paint(i); onPick(i); } })));
  row.append(el("button", { type: "button", class: "swatch none", "data-i": "-1", title: noneTitle, onclick: () => { paint(-1); onPick(null); } }, "–"));
  paint(current ?? -1);
  return row;
}

function nodeColorDialog(node, current) {
  let pick = current;
  const errP = el("p", { class: "error" });
  openDialog(
    el("h3", {}, `Farbe für „${node.label}“`),
    el("p", { class: "muted small" }, "Alle Leistungen in diesem Bereich bekommen die Farbe, solange sie keine eigene haben. Farben ändern keine Rechnung."),
    swatchRow(current, (c) => { pick = c; }, "keine Farbe"),
    errP,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: async () => {
        try {
          await call("set_node_color", { node_id: node.id, color: pick });
          $("#dlg").close();
          renderBook();
        } catch (e) { errP.textContent = String(e); }
      } }, "Übernehmen"),
      el("button", { onclick: () => $("#dlg").close() }, "Abbrechen")));
}

function editAssessment(a, d, color = null) {
  const label = el("input", { value: a.label, required: true });
  const on = el("input", { type: "date", value: d, required: true });
  const counts = el("input", { type: "checkbox" });
  counts.checked = a.counts;
  let pick = color;
  const errP = el("p", { class: "error" });
  // Oberstufe, Bereich „Klausuren“: Spalte im Noten42-Export wählen
  const node = state.book?.nodes.find((n) => n.id === a.node);
  const isKlausur = state.bookScale === "Points" && node && !node.parent && node.label === "Klausuren";
  const n42 = el("select", {}, [["0", "nach Datum"], ["1", "K1"], ["2", "K2"], ["3", "keine (z. B. Nachschreibklausur)"]].map(([v, t]) => el("option", { value: v }, t)));
  const n42Hint = el("span", { class: "muted small" });
  let n42Was = "0";
  if (isKlausur) {
    call("klausur_slots", { course_id: state.course.id, half: state.half }).then((list) => {
      const s = list.find((x) => x.assessment_id === a.id);
      if (!s) return;
      n42.value = n42Was = String(s.chosen);
      n42Hint.textContent = s.slot ? `zurzeit K${s.slot}` : "wird zurzeit nicht geschrieben";
    }).catch(() => {});
  }
  const form = el("form", { method: "dialog" },
    el("h3", {}, "Leistung bearbeiten"),
    el("label", {}, "Bezeichnung", label),
    el("label", {}, "Datum", on),
    el("label", { class: "check" }, counts, " zählt für die Note"),
    isKlausur ? el("label", {}, "Spalte in Noten42", n42, n42Hint) : null,
    el("div", { class: "field" }, el("span", {}, "Farbe der Spalte"),
      swatchRow(color, (c) => { pick = c; }, "keine eigene – Farbe des Bereichs")),
    errP,
    el("div", { class: "row" },
      el("button", { type: "submit", class: "primary" }, "Speichern"),
      el("button", { type: "button", onclick: () => showStats(a.id) }, "Notenspiegel"),
      el("button", { type: "button", class: "danger", onclick: async () => {
        if (!confirm(`„${a.label}“ samt allen eingetragenen Werten löschen? Sie bleibt 30 Tage im Papierkorb (Einstellungen).`)) return;
        try {
          await invoke("delete_assessment", { assessment: a.id });
          $("#dlg").close();
          toast(`„${a.label}“ gelöscht – 30 Tage im Papierkorb (Einstellungen).`);
          render();
        } catch (e) { errP.textContent = String(e); }
      } }, "Löschen"),
      el("button", { type: "button", onclick: () => $("#dlg").close() }, "Abbrechen")));
  form.addEventListener("submit", async (ev) => {
    ev.preventDefault();
    try {
      await invoke("update_assessment", { assessment: a.id, label: label.value, on: on.value, counts: counts.checked });
      if (pick !== color) await call("set_assessment_color", { assessment_id: a.id, color: pick });
      if (isKlausur && n42.value !== n42Was) await call("set_assessment_n42", { assessment_id: a.id, slot: Number(n42.value) });
      $("#dlg").close();
      render();
    } catch (e) {
      errP.textContent = String(e);
    }
  });
  openDialog(form);
}

// ------------------------------------------------------------ Notenspiegel (wie am iPad, ohne Namen)

/// Balken je Notenstufe; 5 und 6 abgesetzt.
function statsBars(s, height) {
  const labels = s.scale === "points" ? ["15–13", "12–10", "9–7", "6–4", "3–1", "0"] : ["1", "2", "3", "4", "5", "6"];
  const max = Math.max(1, ...s.counts);
  return el("div", { class: "bars", style: `height: ${height + 44}px` }, labels.map((t, i) => {
    const c = s.counts[i] ?? 0;
    return el("div", { class: "bar" },
      el("strong", { class: "mono" }, String(c)),
      el("div", { class: `fill${i >= 4 ? " low" : ""}`, style: `height: ${Math.max(2, (height * c) / max)}px` }),
      el("span", { class: "mono small" }, t));
  }));
}

function statsSummary(s) {
  const below = (s.counts[4] ?? 0) + (s.counts[5] ?? 0);
  const rest = [s.makeup && `${s.makeup} nachschreiben`, s.exempt && `${s.exempt} befreit`, s.missing && `${s.missing} ohne Eintrag`].filter(Boolean);
  return el("div", {},
    el("p", {}, `${s.n} Arbeiten bewertet${s.mean_display ? ` · Durchschnitt ${s.mean_display}` : ""}`),
    s.n ? el("p", {}, `unter ausreichend: ${below} (${Math.round((below / s.n) * 100)} %)`) : null,
    rest.length ? el("p", { class: "muted" }, rest.join(" · ")) : null);
}

async function showStats(assessmentId) {
  const s = await guarded(() => call("assessment_stats", { assessment_id: assessmentId }));
  if (!s) return;
  const head = `${s.course_label} · ${s.label} · ${dateDe(s.date)}`;
  const page = () => el("article", { class: "selfdoc statspage" },
    el("h1", {}, "Notenspiegel"), el("p", {}, head), statsBars(s, 220), statsSummary(s),
    el("p", { class: "muted small" }, `Erstellt mit NoKuS am ${dateDe(isoToday())}`));
  openDialog(
    el("h3", {}, "Notenspiegel"),
    el("p", { class: "muted small" }, head),
    s.n ? el("div", {}, statsBars(s, 140), statsSummary(s)) : el("p", { class: "muted" }, "Noch keine Werte eingetragen."),
    el("div", { class: "row" },
      s.n ? el("button", { class: "primary", onclick: () => { $("#dlg").close(); printElement(page()); } }, "Drucken oder als PDF …") : null,
      el("button", { onclick: () => $("#dlg").close() }, "Schließen")),
    el("p", { class: "muted small" }, "Ohne Namen – zum Aushang, für die Rückgabefolie oder die Akte. Im Druckdialog „Microsoft Print to PDF“ wählen."));
}

// ------------------------------------------------------------ Notenbuch

/// Oberstufe: Punkte als Note mit Tendenz (15 = 1+ … 0 = 6), nur Anzeige.
const POINT_LABELS = ["6", "5-", "5", "5+", "4-", "4", "4+", "3-", "3", "3+", "2-", "2", "2+", "1-", "1", "1+"];
function pointsLabel(x) {
  const t = String(x ?? "").trim();
  const n = Number(t);
  return t !== "" && Number.isInteger(n) && n >= 0 && n <= 15 ? minus(POINT_LABELS[n]) : minus(t);
}

/// Note zu einem Notenwert wie im Vorschlag: nächste Drittelstufe („2+“), ganze Note bzw. Punkte („11“).
function gradeOf(v, scale) {
  if (v === null || v === undefined) return "";
  if (scale === "Points") return String(Math.round(Math.min(15, Math.max(0, 17 - 3 * v)) + 1e-9));
  // wie grades::propose_whole: genau auf der Mitte (2,5) die schlechtere Note
  if (scale === "Grades") return String(Math.min(6, Math.max(1, Math.floor(v + 0.5))));
  const steps = Math.round(Math.min(6, Math.max(2 / 3, v)) * 3);
  const base = Math.floor((steps + 1) / 3);
  const r = steps - base * 3;
  return r === -1 ? `${base}+` : r === 1 ? `${base}−` : String(base);
}

/// Gerechneter Wert in einer Zelle: Note groß, darunter klein der genaue Wert.
function gradeStack(grade, detail) {
  if (!grade) return el("span", { class: "muted" }, "–");
  return el("span", { class: "gs" }, el("span", { class: "g" }, grade), detail ? el("span", { class: "d" }, detail) : null);
}

function display(v, scale) {
  if (v === null || v === undefined) return "";
  return scale === "Points" ? `${(17 - 3 * v).toFixed(1).replace(".", ",")} P` : fmt2(v);
}

async function renderBook() {
  const b = await invoke("gradebook", { course: state.course.id, half: state.half, part: state.part });
  state.book = b;
  state.bookScale = b.scale;
  markNav();
  // Oberstufe: auf Wunsch alles als Note mit Tendenz (gerechnet wird weiter in Punkten)
  const g = b.scale === "Points" && state.asGrades;
  const disp = (v) => (v === null || v === undefined ? "" : g ? fmt2(v) : display(v, b.scale));
  const pts = (x) => (g ? pointsLabel(x) : minus(x));
  const big = (v) => (v === null || v === undefined ? "" : pts(gradeOf(v, b.scale)));
  const stack = (v) => gradeStack(big(v), disp(v));
  const parts = await invoke("part_grades", { course: state.course.id, half: state.half });
  const partOf = (p, key) => parts.find(([q, k]) => q === p && k === key)?.[2] ?? "";
  // Gesetzte Teilnoten. Im Halbjahr stehen auch die beiden Quartalsnoten (Rückmeldung vom
  // 21.12.2026); „klausur“ ist die Klausurnote KG für Noten42 (gesetzt, nie berechnet).
  // Sek I: Quartalsnote als Gesamtnote, nur zur Übersicht (Entscheidung 21.12.2026).
  const q0 = state.half === 1 ? 0 : 2;
  const PART = {
    somi_q1: [`SoMi ${q0 + 1}. Q.`, "Quartalsnote für die sonstige Mitarbeit"],
    somi_q2: [`SoMi ${q0 + 2}. Q.`, "Quartalsnote für die sonstige Mitarbeit"],
    note_q1: [`${q0 + 1}. Quartal`, "Quartalsnote (Gesamtnote)"],
    note_q2: [`${q0 + 2}. Quartal`, "Quartalsnote (Gesamtnote)"],
    somi: ["SoMi Hj.", "Halbjahresnote für die sonstige Mitarbeit"],
    klausur: ["Klausurnote", "Klausurnote des Halbjahres (KG in Noten42)"],
  };
  const quarterKey = b.template.startsWith("Oberstufe") ? "somi_q" : "note_q";
  const hasQuarters = state.part === 0
    && !!(await call("periods", { course_id: state.course.id }).catch(() => null))?.q1_end;
  const partKeys = state.part ? [`${quarterKey}${state.part}`]
    : [...[`${quarterKey}1`, `${quarterKey}2`].filter((k) => hasQuarters || parts.some(([, x]) => x === k)),
      ...(b.template === "OberstufeSchriftlich" ? ["somi", "klausur"] : [])];
  const partHeads = (attrs) => partKeys.map((k) => el("th", { ...attrs, title: PART[k][1] }, PART[k][0]));
  const top = b.nodes.filter((n) => !n.parent).sort((a, c) => a.position - c.position);
  const order = [];
  const walk = (p) => b.nodes.filter((n) => n.parent === p).sort((a, c) => a.position - c.position)
    .forEach((n) => (n.kind === "Group" ? walk(n.id) : n.kind === "Assessments" && order.push(n)));
  walk(null);
  const allCols = order.flatMap((n) => b.assessments.filter(([a]) => a.node === n.id).map(([a, d]) => ({ a, d, node: n })));
  const hasImp = b.nodes.some((n) => n.kind === "Impressions");

  // Farben: Spalte (eigene oder vom Bereich geerbt), Bereich (eigene oder vom übergeordneten)
  const colColor = colorMap(b.colors?.columns);
  const ownNode = colorMap(b.colors?.nodes);
  const ownAss = colorMap(b.colors?.assessments);
  const nodeColor = (id) => {
    for (let n = b.nodes.find((x) => x.id === id), guard = 0; n && guard < 32; n = b.nodes.find((x) => x.id === n.parent), guard++) {
      if (ownNode.has(n.id)) return ownNode.get(n.id);
    }
    return null;
  };
  const tint = (c) => (c === null || c === undefined ? {} : { "data-color": String(c), style: `--col: ${paletteColor(c)}` });
  const tinted = (c) => (c === null || c === undefined ? "" : " tinted");

  // Bereiche einklappen: dann steht statt der Spalten nur der Wert des Bereichs
  const collapsed = collapsedSet(state.course.id);
  const toggle = (id) => {
    if (collapsed.has(id)) collapsed.delete(id); else collapsed.add(id);
    saveCollapsed(state.course.id, collapsed);
    renderBook();
  };
  const groups = order.map((n) => ({ node: n, cols: allCols.filter((c) => c.node.id === n.id) })).filter((g) => g.cols.length);
  const pathOf = (n) => { const p = b.nodes.find((x) => x.id === n.parent); return p ? `${p.label} · ${n.label}` : n.label; };
  const groupHead = groups.map(({ node, cols: gc }) => {
    const shut = collapsed.has(node.id);
    const c = nodeColor(node.id);
    return el("th", {
      class: `group${shut ? " shut" : ""}${tinted(c)}`, colspan: String(shut ? 1 : gc.length), ...tint(c),
      title: `${pathOf(node)} · Klick: ${shut ? "aufklappen" : "einklappen"} · Rechtsklick: Farbe`,
      onclick: () => toggle(node.id),
      oncontextmenu: (e) => { e.preventDefault(); nodeColorDialog(node, ownNode.get(node.id) ?? null); },
    }, `${shut ? "▸" : "▾"} ${node.label}`, shut ? el("span", { class: "muted small" }, ` (${gc.length})`) : null);
  });
  const anyGroups = groups.length > 0;
  const r2 = anyGroups ? { rowspan: "2" } : {};

  const groupRow = anyGroups && el("tr", { class: "groups" },
    el("th", { class: "name", ...r2 }, "Name"),
    hasImp && el("th", r2, "Eindrücke"),
    groupHead,
    el("th", { class: "addcol", ...r2 }, el("button", { class: "ghost", title: "Leistung hinzufügen", onclick: () => $("#addAssessment").click() }, "+")),
    top.map((n) => el("th", r2, `Σ ${n.label}`)),
    el("th", r2, "Vorschlag"), partHeads(r2), state.part === 0 && el("th", r2, "Note"));

  const colHeads = groups.flatMap(({ node, cols: gc }) => collapsed.has(node.id)
    ? [el("th", { class: `shut${tinted(nodeColor(node.id))}`, ...tint(nodeColor(node.id)), title: `Wert des Bereichs ${pathOf(node)}` }, "Ø")]
    : gc.map(({ a, d }) => el("th", {
      class: `edit${a.counts ? "" : " dim"}${tinted(colColor.get(a.id))}`, ...tint(colColor.get(a.id)),
      title: `${pathOf(node)} · ${dateDe(d)} · Doppelklick zum Bearbeiten`, ondblclick: () => editAssessment(a, d, ownAss.get(a.id) ?? null),
    }, a.label)));
  const head = anyGroups
    ? [groupRow, el("tr", { class: "cols" }, colHeads)]
    : [el("tr", {},
      el("th", { class: "name" }, "Name"),
      hasImp && el("th", {}, "Eindrücke"),
      el("th", { class: "addcol" }, el("button", { class: "ghost", title: "Leistung hinzufügen", onclick: () => $("#addAssessment").click() }, "+")),
      top.map((n) => el("th", {}, `Σ ${n.label}`)),
      el("th", {}, "Vorschlag"), partHeads({}), state.part === 0 && el("th", {}, "Note"))];

  const csv = [["Name", "Vorname", ...(hasImp ? ["Eindrücke"] : []), ...allCols.map((c) => c.a.label),
    ...top.map((n) => `Σ ${n.label}`), "Vorschlag",
    // Im Quartal ist die Quartalsnote die Note der Liste, die Halbjahresnote gehört nicht hinein
    ...partKeys.map((k) => (state.part ? "Quartalsnote" : PART[k][0])), ...(state.part ? [] : ["Note"])]];

  // Ausgegraute Zeilen gelöschter Personen an ihrer alten Stelle (wie `retention::merge_gaps`)
  const slots = mergeGaps(b.rows.length, b.gaps ?? []);
  const posOf = new Map(slots.flatMap((s, p) => (s === null ? [] : [[s, p]])));
  const klausurNode = top.find((n) => n.label === "Klausuren")?.id;
  const rows = b.rows.map((r, i) => {
    const imp = r.impression_result;
    const cell = ({ a, d }) => {
      const s = r.scores[a.id];
      const [raw, status] = s ?? ["", "Value"];
      const pg = r.percent_grades?.[a.id];
      const txt = !s ? "" : status === "MakeupPending" ? "nachschr." : status === "Exempt" ? "befreit"
        : a.scale === "Percent" ? `${raw} %${pg ? " · " + minus(pg) : ""}` : a.scale === "Points" ? pts(raw) : minus(raw);
      // Nicht fällig: vor dem ersten Tag, nach dem Austritt, bei „mündlich“ die Klausuren
      const nd = (r.joined && d < r.joined) ? "vor dem ersten Tag – nicht fällig" : (r.left && d > r.left) ? "nach dem Austritt – nicht fällig"
        : (r.pauses ?? []).some((p) => p.start <= d && d <= p.end) ? "in einer Pause – nicht fällig"
        : (r.oral && a.node === klausurNode) ? "mündlich – Klausur entfällt" : "";
      const td = el("td", { class: `val${a.counts ? "" : " dim"}${nd ? " nd" : ""}${tinted(colColor.get(a.id))}`, ...tint(colColor.get(a.id)), ...(nd ? { "data-nd": nd } : {}) }, txt);
      const current = status === "MakeupPending" ? "n" : status === "Exempt" ? "b" : raw;
      editable(td, current, (v) => {
        const st = v.toLowerCase() === "n" ? "MakeupPending" : v.toLowerCase() === "b" ? "Exempt" : "Value";
        return invoke("set_score", { assessment: a.id, person: r.person_id, raw: st === "Value" ? v : "", status: st });
      }, nd ? `${nd} · Doppelklick: trotzdem eintragen` : "Doppelklick: Wert eintragen (n = nachschreiben, b = befreit, leer = löschen)");
      return td;
    };
    const cells = groups.flatMap((gr) => {
      if (!collapsed.has(gr.node.id)) return gr.cols.map(cell);
      const nv = r.evaluation.nodes.find((x) => x.node === gr.node.id);
      const c = nodeColor(gr.node.id);
      return [el("td", { class: `sum shut${tinted(c)}`, ...tint(c), title: `${gr.node.label} – zum Eintragen aufklappen` }, stack(nv?.value))];
    });
    const sums = top.map((n) => {
      const nv = r.evaluation.nodes.find((x) => x.node === n.id);
      return el("td", { class: "sum" }, stack(nv?.value));
    });
    const pl = (x) => (b.scale === "Points" ? pts(x) : minus(x));
    const prop = r.proposal ? `${pl(r.proposal.label)}${r.proposal.alternative ? " / " + pl(r.proposal.alternative) : ""}` : "";
    csv.push([r.last_name, r.first_name, ...(hasImp ? [imp ? display(imp.value, b.scale) : ""] : []),
      ...allCols.map(({ a }) => { const s = r.scores[a.id]; return s ? s[0] : ""; }),
      ...top.map((n) => display(r.evaluation.nodes.find((x) => x.node === n.id)?.value, b.scale)),
      prop, ...partKeys.map((k) => partOf(r.person_id, k)), ...(state.part ? [] : [r.set_grade ?? ""])]);
    const tr = el("tr", { class: r.ungraded ? "ungraded" : "" },
      el("td", { class: "name" }, nr(posOf.get(i) ?? i), el("a", { href: "#", class: "plink", title: "Profil öffnen", onclick: (e) => { e.preventDefault(); e.stopPropagation(); openProfile(r.person_id); } }, `${r.last_name}, ${r.first_name}`), r.left ? el("span", { class: "muted small", title: r.moved_to ? `nach ${r.moved_to} gewechselt – die Note gibt die neue Lerngruppe` : "im Halbjahr ausgetreten" }, ` bis ${dateDe(r.left)}${r.moved_to ? ` → ${r.moved_to}` : ""}`) : null,
        r.joined ? el("span", { class: "muted small", title: "im Halbjahr dazugekommen" }, ` ab ${dateDe(r.joined)}`) : null,
        (r.pauses ?? []).length ? el("span", { class: "muted small", title: r.pauses.map((p) => `Pause ${dateDe(p.start)} – ${dateDe(p.end)}`).join(", ") }, " · Pause") : null,
        // Kurswechsel: Noten aus der alten Lerngruppe zum Nachsehen (verrechnet wird nichts)
        ...(r.earlier ?? []).map((e) => el("span", { class: "muted small earlier",
          title: [`bis ${dateDe(e.left)} in ${e.course_label}`, ...e.entries.map((x) => `${x.label} (${dateDe(x.date)}): ${x.value}`), "Nicht verrechnet – die Note hier bildest du selbst."].join("\n") },
          ` · vorher ${e.course_label}${e.grade ? ": " + e.grade : ""}`)),
        r.ungraded ? el("span", { class: "tag", title: "In diesem Halbjahr nicht benotet – fehlt in Prüfliste und Noten42" }, "nicht benotet") : null,
        r.oral ? el("span", { class: "tag", title: "mündlich – ohne Klausuren" }, "mündlich") : null),
      hasImp && el("td", { class: "val", title: imp ? `${imp.count} Eindrücke` : "" }, imp ? gradeStack(big(imp.value), `${disp(imp.value)} · ${imp.count}×`) : "–",
        imp?.below_threshold ? el("span", { class: "unc", title: "zu wenige Eindrücke" }, " !") : null),
      cells, el("td", { class: "addcol" }), sums,
      el("td", { class: "prop", title: "So wurde gerechnet" }, gradeStack(prop, disp(r.evaluation.value)), r.evaluation.uncertain ? el("span", { class: "unc" }, " !") : null),
      partKeys.map((key) => {
        const now = partOf(r.person_id, key);
        const td = el("td", { class: "grade" }, pts(now));
        editable(td, now, (v) => invoke("set_part_grade", { course: state.course.id, half: state.half, part: key, person: r.person_id, value: v || null }), `Doppelklick: ${PART[key][1]} setzen (leer = löschen)`);
        return td;
      }),
      state.part === 0 && (() => {
        const td = el("td", { class: "grade" }, b.scale === "Points" ? pts(r.set_grade ?? "") : minus(r.set_grade ?? ""));
        editable(td, r.set_grade ?? "", (v) => invoke("set_grade", { course: state.course.id, half: state.half, person: r.person_id, value: v || null }), "Doppelklick: Note setzen (leer = löschen)");
        return td;
      })());
    tr.addEventListener("click", () => {
      document.querySelectorAll("tr.sel").forEach((x) => x.classList.remove("sel"));
      tr.classList.add("sel");
      showExplanation(b, r, disp, big);
    });
    return tr;
  });
  const span = rows[0]?.children.length ?? 1;
  const body = slots.map((s, p) => (s !== null ? rows[s]
    : el("tr", { class: "gap", title: "Daten nach der Löschfrist gelöscht" },
      el("td", { class: "name" }, nr(p), el("span", { class: "muted" }, "gelöscht")),
      span > 1 ? el("td", { colspan: span - 1 }) : null)));

  state.table = { name: `Notenliste ${state.course.label} ${state.part ? `${q0 + state.part}. Quartal` : `${state.half}. Hj`}`, rows: csv };
  const period = state.part ? `Zwischenstand ${dateDe(b.start)} – ${dateDe(b.end)}` : `${dateDe(b.start)} – ${dateDe(b.end)}`;
  $("#view").replaceChildren(
    el("p", { class: "muted small", style: "margin: 8px 16px" }, `${period} · Name anklicken für das Profil · Doppelklick auf eine Zelle zum Eintragen · Zeile anklicken für „So wurde gerechnet“`,
      // Kursdurchschnitt der gerechneten Werte (Kern), nur zur Übersicht, keine Note
      b.mean ? el("span", { title: `${b.mean.n} von ${b.mean.of} mit gerechnetem Wert` }, ` · Kursdurchschnitt Ø ${disp(b.mean.value)}`) : null),
    slots.length ? el("div", { class: "tablewrap" }, el("table", { class: "book" }, el("thead", {}, head), el("tbody", {}, body))) : el("p", { class: "empty" }, "Noch keine Personen in dieser Lerngruppe. Sie kommen über den Abgleich vom iPad oder iPhone."));
}

// ------------------------------------------------------------ Bausteine der Übersichten (13.12.2026)
// Gleiche Sprache wie „So wurde gerechnet“: Anteilsbalken in Abstufungen von --accent, Pills mit
// Text (Bedeutung nie nur über Farbe), Fortschritt, Legende. CSS-Klassen mit Präfix .ov-.

/// Abstufungen von --accent für Anteile (100/65/42/28/18 % Deckkraft, DESIGN.md „Rechenweg“).
const OV_TONES = [1, 0.65, 0.42, 0.28, 0.18];

/// Anteilsbalken: parts = [{ value, color?, tone?, label? }]; Teile ohne Wert fallen weg.
/// `thin` = 4 px statt 8 px (Zeitleiste). `color` ist eine CSS-Farbe, Vorgabe var(--accent).
function segBar(parts, thin = false) {
  const shown = parts.filter((p) => (p.value ?? 0) > 0);
  const total = shown.reduce((s, p) => s + p.value, 0) || 1;
  return el("div", { class: `ov-bar${thin ? " thin" : ""}`, role: "img",
    "aria-label": shown.filter((p) => p.label).map((p) => `${p.label} ${Math.round(p.value / total * 100)} %`).join(", ") || null },
  ...shown.map((p) => el("span", { style: `flex:${p.value / total};background:${p.color ?? "var(--accent)"}${p.tone != null ? `;opacity:${p.tone}` : ""}` })));
}

/// Kapsel mit Text; kind = "neg" | "late" | "pos" | "accent" | "neutral".
function pill(text, kind = "neutral") {
  return el("span", { class: `ov-pill ${kind}` }, text);
}

/// Fortschritt „X von Y erledigt“ mit dünner Leiste; `word` ersetzt „erledigt“ (z. B. „abgehakt“).
function progress(done, total, word = "erledigt") {
  const share = total ? Math.min(1, done / total) : 0;
  return el("div", { class: "ov-progress" },
    el("span", { class: "ov-track" }, el("span", { class: "ov-fill", style: `width:${Math.round(share * 100)}%` })),
    el("span", { class: "mono" }, word ? `${done} von ${total} ${word}` : `${done} von ${total}`));
}

/// Legende: items = [{ text, color?, tone? }]; Einträge ohne Text fallen weg.
function legend(items) {
  return el("div", { class: "ov-legend" }, ...items.filter((i) => i.text).map((i) => legendItem(i.text, i.color, i.tone)));
}
function legendItem(text, color = "var(--accent)", tone = null) {
  return el("span", { class: "ov-leg" },
    el("span", { class: "ov-sw", style: `background:${color}${tone != null ? `;opacity:${tone}` : ""}` }), text);
}

/// Notenschlüssel-Text („45 4−“ je Zeile) lesen: [{ from, grade }] absteigend; ungültige Zeilen fallen weg.
/// Vorläufig im JS, bis der Kern die Stufen liefert.
function parseGradingKey(text) {
  const out = [];
  for (const raw of (text ?? "").split(/\r?\n/)) {
    const m = raw.trim().match(/^(?:ab\s+)?(\d{1,3}(?:[.,]\d+)?)\s*%?\s+(\S+)$/i);
    if (!m) continue;
    const from = Number(m[1].replace(",", "."));
    if (!(from >= 0 && from <= 100)) continue;
    out.push({ from, grade: minus(m[2]) });
  }
  return out.sort((a, b) => b.from - a.from);
}

/// Abstufung je Note: 1 kräftig … 5/6 hell; bei Punkten (0–15) in Dreierschritten.
function keyTone(grade, points) {
  const g = parseInt(grade, 10);
  if (Number.isNaN(g)) return OV_TONES[4];
  const i = points ? Math.min(4, Math.max(0, Math.floor((15 - g) / 3))) : Math.min(4, Math.max(0, g - 1));
  return OV_TONES[i];
}

/// Stufen aus dem Kern ([{ min_percent, grade }]) in die Form von parseGradingKey bringen.
const coreKeySteps = (list) => (list ?? []).map((s) => ({ from: s.min_percent, grade: minus(s.grade) })).sort((a, b) => b.from - a.from);

/// Stufen eines Schlüsseltexts über den Kern (`grading_key_steps`); scheitert der Aufruf, der JS-Parser.
async function keyStepsOf(text) {
  try { return coreKeySteps(await call("grading_key_steps", { text })); } catch (_) { return parseGradingKey(text); }
}

/// Notenschlüssel als Band 0–100 % (Schwellen als Teilung, Note darunter) und kompakte Tabelle
/// „ab 93 % → 1“. Nur Anzeige. `input` = Stufen [{ from, grade }] oder Text (dann JS-Parser);
/// `points` = Punkte statt Noten (sonst aus den Werten geraten). Ohne gültige Stufe ein Hinweis.
function gradingKeyView(input, points = null) {
  const steps = typeof input === "string" ? parseGradingKey(input) : (input ?? []);
  if (!steps.length) return el("p", { class: "muted small" }, "Keine gültige Zeile – Schema „45 4−“.");
  if (points === null) points = steps.some((s) => parseInt(s.grade, 10) > 6);
  // aufsteigend von 0 bis 100: je Stufe von ihrer Schwelle bis zur nächsthöheren
  const asc = [...steps].reverse().map((s, i, a) => ({ ...s, to: i + 1 < a.length ? a[i + 1].from : 100 }))
    .filter((s) => s.to > s.from);
  const parts = asc.map((s) => ({ value: s.to - s.from, tone: keyTone(s.grade, points), label: `${s.grade} ab ${String(s.from).replace(".", ",")} %` }));
  const labels = el("div", { class: "ov-keylabels", "aria-hidden": "true" },
    ...asc.map((s) => el("span", { style: `flex:${s.to - s.from}`, title: `ab ${String(s.from).replace(".", ",")} % → ${s.grade}` }, s.grade)));
  const scale = el("div", { class: "ov-cap mono" }, el("span", {}, "0 %"), el("span", {}, "100 %"));
  const table = el("div", { class: "ov-keytable" },
    ...steps.map((s) => el("div", { class: "ov-keyrow" },
      el("span", { class: "mono muted" }, `ab ${String(s.from).replace(".", ",")} %`),
      el("span", { class: "ov-arrow", "aria-hidden": "true" }, "→"),
      el("strong", { class: "mono" }, s.grade))));
  return el("div", { class: "ov-key" }, segBar(parts), labels, scale, table);
}

/// „So wurde gerechnet“ als Aufstellung (13.12.2026, wie am iPad): Ergebnis, Anteilsbalken,
/// je Bereich Gewicht und Wert, Hinweise als Sätze, die Formeln nur aufgeklappt.
function breakdownView(r, disp, big) {
  const ev = r.evaluation;
  const rows = ev.breakdown ?? [];
  const pct = (v) => `${Math.round(v)} %`;
  const leaves = rows.filter((x) => !x.group && (x.total_share ?? 0) > 0);
  const tones = [1, 0.65, 0.42, 0.28, 0.18];
  const toneOf = (x) => { const i = leaves.indexOf(x); return i < 0 ? null : tones[i % tones.length]; };
  const swatch = (t) => el("span", { class: "bd-sw", style: `opacity:${t}` });
  const alt = r.proposal?.alternative ? " / " + minus(r.proposal.alternative) : "";
  const head = el("div", { class: "bd-result" },
    el("span", { class: "muted small" }, "Ergebnis"),
    el("span", {}, el("strong", { class: "bd-total" }, disp(ev.value) || "–"),
      r.proposal ? el("span", { class: "mono muted" }, ` ≈ ${minus(r.proposal.label)}${alt}`) : null));
  const total = leaves.reduce((s, x) => s + x.total_share, 0) || 1;
  const bar = leaves.length > 1 ? el("div", {},
    el("div", { class: "bd-bar", title: leaves.map((x) => `${x.label} ${pct(x.total_share)}`).join(", ") },
      ...leaves.map((x) => el("span", { style: `flex:${x.total_share / total};opacity:${toneOf(x)}` }))),
    el("p", { class: "muted small" }, "So viel zählt jeder Teil an der Note")) : null;
  const weight = (x) => {
    if (x.share === null || x.share === undefined) return el("s", { class: "muted mono" }, pct(x.weight));
    return el("span", { class: "muted mono" }, Math.abs(x.share - x.weight) >= 0.5 ? `${Math.round(x.weight)} → ${pct(x.share)}` : pct(x.weight));
  };
  const lines = rows.map((x) => {
    const t = toneOf(x);
    const showGrade = x.depth === 0 || x.group;
    return el("div", { class: `bd-row${x.depth === 0 ? " top" : ""}${x.share == null ? " off" : ""}`, style: `padding-left:${x.depth * 16}px` },
      el("div", { class: "bd-line" },
        el("span", { class: "bd-label" }, t !== null ? swatch(t) : null, x.label),
        weight(x),
        el("span", { class: "mono bd-val" }, x.value == null ? "–" : disp(x.value), showGrade && x.value != null ? el("span", { class: "muted" }, ` ${big(x.value)}`) : null)),
      x.detail ? el("div", { class: "muted small bd-sub" }, x.fixed ? `${x.detail}: ${minus(x.fixed)}` : x.detail) : null,
      ...x.items.map((it) => el("div", { class: `bd-item small${it.counts ? "" : " off"}` },
        el("span", {}, it.label),
        el("span", {}, it.note ? el("span", { class: "muted" }, it.note + " ") : null,
          it.value != null ? el(it.counts ? "span" : "s", { class: "mono" }, disp(it.value)) : null))));
  });
  const notes = (ev.notes ?? []).map((n) => el("p", { class: "muted small" }, n));
  const formula = ev.explanation.length ? el("details", {}, el("summary", {}, "Rechnung zeigen"), el("pre", {}, ev.explanation.map(minus).join("\n"))) : null;
  if (!rows.length) return el("p", { class: "muted" }, "Noch keine Werte.");
  return el("div", { class: "bd" }, head, bar, ...lines, ...notes, formula);
}

async function showExplanation(b, r, disp, big) {
  const d = $("#detail");
  d.classList.remove("hidden");
  const prop = r.proposal ? `${minus(r.proposal.label)}${r.proposal.alternative ? " / " + minus(r.proposal.alternative) + " (Grenzfall – du entscheidest)" : ""}` : "–";
  d.replaceChildren(
    el("h3", {}, `${r.first_name} ${r.last_name}`),
    el("p", { class: "muted small" }, "So wurde gerechnet"),
    breakdownView(r, disp, big),
    el("p", {}, "Vorschlag: ", el("strong", { class: "mono" }, prop)),
    el("p", {}, "Gesetzte Note: ", el("strong", { class: "mono" }, minus(r.set_grade ?? "–"))),
    el("p", { class: "note" }, "Die Note setzt die Lehrkraft. NoKuS speichert nur die gesetzte Note, nie den Vorschlag."),
    flagSwitches(b, r),
    el("button", { class: "primary", onclick: () => openProfile(r.person_id) }, "Profil öffnen"),
    el("button", { onclick: () => showReport(r.person_id) }, "Auskunft anzeigen (§ 120 Abs. 9 SchulG)"),
    el("button", { onclick: () => holdDialog(r.person_id, `${r.first_name} ${r.last_name}`) }, "Löschung zurückstellen …"),
    el("button", { class: "ghost", onclick: closeDetail }, "Schließen"));
}

/// Vermerke für dieses Halbjahr: „nicht benotet“, in der Oberstufe auch „mündlich“.
function flagSwitches(b, r) {
  const sw = (kind, label, hint, on) => {
    const box = el("input", { type: "checkbox" });
    box.checked = on;
    box.addEventListener("change", () => guarded(
      () => call("set_grade_flag", { course_id: state.course.id, half: state.half, person_id: r.person_id, kind, on: box.checked }),
      () => { closeDetail(); renderBook(); }));
    return el("label", { class: "check", title: hint }, box, ` ${label}`);
  };
  const oberstufe = b.scale === "Points" && b.nodes.some((n) => !n.parent && n.label === "Klausuren");
  return el("div", { class: "field" },
    el("span", { class: "muted small" }, `Im ${state.half}. Halbjahr`),
    sw("ungraded", "nicht benotet (Gast, Austausch)", "Fällt aus Prüfliste und Noten42-Export, bleibt in Anwesenheit und Sitzplan", r.ungraded),
    oberstufe ? sw("oral", "mündlich (ohne Klausuren)", "Klausuren entfallen; der Vorschlag rechnet nur mit der Sonstigen Mitarbeit", r.oral) : null);
}

function closeDetail() { $("#detail").classList.add("hidden"); }

/// Name einer gesetzten Quartals- oder Teilnote (wie `part_label` im Kern).
function partName(p, half) {
  const q = (half - 1) * 2 + (p.endsWith("2") ? 2 : 1);
  return p.startsWith("note_q") ? `Quartalsnote ${q}. Quartal` : p.startsWith("somi_q") ? `SoMi ${q}. Quartal`
    : p === "klausur" ? "Klausuren (KG)" : "SoMi Halbjahr";
}

async function showReport(person) {
  const r = await invoke("person_report", { course: state.course.id, person });
  const d = $("#detail");
  const blocks = r.halves.map((h) => el("div", {},
    el("h4", {}, `${h.half}. Halbjahr (${dateDe(h.start)} – ${dateDe(h.end)})`),
    h.set_grade && el("p", {}, `Gesetzte Note: ${minus(h.set_grade)}`),
    h.part_grades.length ? el("p", {}, h.part_grades.map(([p, v]) => `${partName(p, h.half)}: ${minus(v)}`).join(" · ")) : null,
    el("p", { class: "small" }, el("strong", {}, "Leistungen: "), h.scores.length ? h.scores.map((s) => `${dateDe(s.date)} ${s.label} ${minus(s.value)}`).join(" · ") : "keine"),
    el("p", { class: "small" }, el("strong", {}, `Eindrücke (${h.impressions.length}): `),
      h.impressions.map((i) => `${dateDe(i.date)} ${minus(i.value)}${i.comment ? " – " + i.comment : ""}`).join(" · ") || "keine"),
    el("p", { class: "small" }, el("strong", {}, "Fehlzeiten: "),
      `${h.absence_totals.total} Std. (entschuldigt ${h.absence_totals.excused}, unentschuldigt ${h.absence_totals.unexcused}, offen ${h.absence_totals.open})`)));
  // replaceChildren nimmt weder Listen noch null: erst auflösen
  d.replaceChildren(...[
    el("h3", {}, `Auskunft · ${r.first_name} ${r.last_name}`),
    el("p", { class: "muted small" }, `${r.course_label} · Mitglied seit ${dateDe(r.member_from)}${r.member_to ? " bis " + dateDe(r.member_to) : ""}${(r.pauses ?? []).map((p) => ` · Pause ${dateDe(p.start)} – ${dateDe(p.end)}`).join("")}`),
    r.year_grade && el("p", {}, `Jahresnote: ${minus(r.year_grade)}`),
    (r.warnings ?? []).map((w) => el("p", { class: "small" }, warningText(w))),
    blocks,
    (r.notes ?? []).length ? el("p", { class: "small" }, el("strong", {}, "Gesprächsnotizen: "), r.notes.map((n) => `${dateDe(n.date)} ${n.text}`).join(" · ")) : null,
    (r.extra ?? []).length ? el("p", { class: "small" }, el("strong", {}, "Weitere Angaben: "), r.extra.join(" · ")) : null,
    el("div", { class: "row" },
      el("button", { class: "primary", onclick: () => printReport(r) }, "Drucken oder als PDF …"),
      el("button", { class: "ghost", onclick: closeDetail }, "Schließen")),
  ].flat().filter(Boolean));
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
  const rows = b.rows.map((r, i) => {
    const vals = lessons.map(([l]) => cell.get(`${r.person_id}|${l}`) ?? "");
    csv.push([r.last_name, r.first_name, ...vals]);
    return el("tr", {}, el("td", { class: "name" }, nr(i), `${r.last_name}, ${r.first_name}`),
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

/// Teile der Fehlzeiten (entschuldigt pos, unentschuldigt neg, offen late); Nullen fallen weg.
function absenceParts(t) {
  return [
    { value: t.excused, color: "var(--pos)", text: `entschuldigt ${t.excused}`, label: "entschuldigt" },
    { value: t.unexcused, color: "var(--neg)", text: `unentschuldigt ${t.unexcused}`, label: "unentschuldigt" },
    { value: t.open, color: "var(--late)", text: `offen ${t.open}`, label: "offen" },
  ].filter((x) => (x.value ?? 0) > 0);
}

const ABS_SORTS = [["name", "Name"], ["hours", "meiste Stunden"], ["open", "offen zuerst"]];

/// Fehlzeiten-Übersicht (13.12.2026): je Person Name, kleiner Balken aus drei Teilen, Summe.
/// Balkenlänge im Verhältnis zur höchsten Summe, damit die Zeilen vergleichbar sind.
async function renderAbsences() {
  const rows = await invoke("absences", { course: state.course.id, half: state.half });
  const csv = [["Name", "Vorname", "Stunden", "entschuldigt", "unentschuldigt", "offen"]];
  for (const r of rows) {
    const t = r.totals;
    csv.push([r.last_name, r.first_name, t.total, t.excused, t.unexcused, t.open]);
  }
  const sort = state.absSort ?? "name";
  const sorted = rows.map((r, i) => ({ r, i })).sort((a, b) => {
    const ta = a.r.totals, tb = b.r.totals;
    if (sort === "hours") return (tb.total - ta.total) || (a.i - b.i);
    if (sort === "open") return (tb.open - ta.open) || (tb.total - ta.total) || (a.i - b.i);
    return a.i - b.i;
  }).map((x) => x.r);
  const max = Math.max(1, ...rows.map((r) => r.totals.total || 0));
  const tr = sorted.map((r, i) => {
    const t = r.totals;
    const bar = t.total
      ? el("div", { class: "ov-absrow", style: `width:${Math.max(6, Math.round(t.total / max * 100))}%` },
        segBar(absenceParts(t).map((x) => ({ value: x.value, color: x.color, label: x.text }))))
      : null;
    return el("tr", { onclick: () => absenceDetail(r) },
      el("td", { class: "name" }, nr(i), `${r.last_name}, ${r.first_name}`),
      el("td", { class: "ov-abscell" }, bar),
      el("td", { class: "val mono" }, t.total ? `${t.total} Std.` : el("span", { class: "muted" }, "–")));
  });
  state.table = { name: `Fehlzeiten ${state.course.label} ${state.half}. Hj`, rows: csv };
  const seg = el("div", { class: "seg" }, ABS_SORTS.map(([k, t]) => el("button", {
    class: k === sort ? "on" : "", onclick: () => { state.absSort = k; renderAbsences(); },
  }, t)));
  $("#view").replaceChildren(
    el("div", { class: "ov-head", style: "margin: 8px 16px" },
      legend([{ text: "entschuldigt", color: "var(--pos)" }, { text: "unentschuldigt", color: "var(--neg)" }, { text: "offen", color: "var(--late)" }]),
      el("span", { class: "row", style: "margin-top: 0" }, el("span", { class: "muted small" }, "Sortieren"), seg)),
    el("table", { class: "ov-abstable" }, el("thead", {}, el("tr", {}, el("th", { class: "name" }, "Name"), el("th", {}, "Zusammensetzung"),
      el("th", {}, "Stunden"))), el("tbody", {}, tr)),
    el("p", { class: "muted small", style: "margin: 8px 16px" }, "Einzelstunden (Doppelstunde = 2). Zeile anklicken zum Entschuldigen. Gründe und Atteste speichert NoKuS nicht."));
}

// ------------------------------------------------------------ Jahresnote

async function renderYear() {
  const o = await invoke("year_overview", { course: state.course.id });
  if (!o.applicable) {
    $("#view").replaceChildren(el("p", { class: "empty" }, "In der Qualifikationsphase gilt das Halbjahresprinzip (§ 13 Abs. 1 APO-GOSt): keine Jahresnote."));
    return;
  }
  const csv = [["Name", "Vorname", "1. Halbjahr", "2. Halbjahr", "Vorschlag", "Jahresnote"]];
  const rows = o.rows.map((r, i) => {
    const prop = r.proposal ? minus(r.proposal.label) + (r.proposal.alternative ? " / " + minus(r.proposal.alternative) : "") : "";
    csv.push([r.last_name, r.first_name, r.half1 ?? "", r.half2 ?? "", prop, r.year_grade ?? ""]);
    const tr = el("tr", {}, el("td", { class: "name" }, nr(i), `${r.last_name}, ${r.first_name}`),
      el("td", { class: "val ov-trend" },
        el("span", { class: r.half1 ? "" : "muted" }, minus(r.half1 ?? "–")),
        el("span", { class: "ov-arrow", "aria-hidden": "true" }, "→"),
        yearHalf2(r)),
      el("td", { class: "prop" }, prop ? `≈ ${prop}` : ""), (() => {
        const td = el("td", { class: "grade" }, r.year_grade ? minus(r.year_grade) : el("span", { class: "ov-empty", "aria-label": "noch keine Jahresnote" }));
        editable(td, r.year_grade ?? "", (v) => invoke("set_year_grade", { course: state.course.id, person: r.person ?? r.person_id, value: v || null }), "Doppelklick: Jahresnote setzen (leer = löschen)");
        return td;
      })());
    tr.addEventListener("click", () => {
      document.querySelectorAll("tr.sel").forEach((x) => x.classList.remove("sel"));
      tr.classList.add("sel");
      const d = $("#detail");
      d.classList.remove("hidden");
      d.replaceChildren(el("h3", {}, `${r.first_name} ${r.last_name}`), el("p", { class: "muted small" }, "So wird die Jahresnote gerechnet"),
        yearDetail(r, o), el("button", { class: "ghost", onclick: closeDetail }, "Schließen"));
    });
    return tr;
  });
  state.table = { name: `Jahresnoten ${state.course.label}`, rows: csv };
  const s2 = o.uses_share && o.share ? o.share[0] : null;
  const share = o.share ? `Anteil 2. Halbjahr: ${Math.round(o.share[0] * 100)} % (festgelegt am ${dateDe(o.share[1])})` : "Anteil 2. Halbjahr noch nicht festgelegt.";
  const shareBar = s2 !== null ? el("div", { class: "ov-year" },
    segBar([{ value: 1 - s2, tone: 0.42, label: "1. Halbjahr" }, { value: s2, tone: 1, label: "2. Halbjahr" }]),
    el("div", { class: "ov-cap" },
      legend([{ text: "1. Hj.", tone: 0.42 }, { text: "2. Hj.", tone: 1 }]),
      el("span", { class: "mono" }, `${Math.round((1 - s2) * 100)} % · ${Math.round(s2 * 100)} %`))) : null;
  const foot = o.rows.some((r) => !r.half2_is_set) ? "≈ beim 2. Halbjahr: noch keine gesetzte Note, es zählt der Vorschlag." : "";
  $("#view").replaceChildren(
    el("div", { class: "list" }, el("p", { class: "note" }, el("strong", {}, o.norm_title), el("br"), o.norm_text),
      o.uses_share
        ? el("p", {}, share, " ", el("button", { onclick: () => yearShareDialog(o.share?.[0], o.min_share) }, o.share ? "Ändern …" : "Festlegen …"))
        : el("p", {}, "Vorschlag aus allen Leistungen beider Halbjahre (Zeile anklicken für die Rechnung)."),
      shareBar),
    el("table", { class: "year" }, el("thead", {}, el("tr", {}, el("th", { class: "name" }, "Name"), el("th", {}, "1. → 2. Halbjahr"),
      el("th", {}, "Vorschlag"), el("th", {}, "Jahresnote"))), el("tbody", {}, rows)),
    foot ? el("p", { class: "muted small", style: "margin: 8px 16px" }, foot) : "");
}

/// 2. Halbjahr in der Jahresübersicht: gesetzt = gepunktet unterstrichen, sonst Vorschlag mit ≈.
function yearHalf2(r) {
  if (!r.half2) return el("span", { class: "muted" }, "–");
  return r.half2_is_set
    ? el("span", { title: "Halbjahresnote gesetzt" }, minus(r.half2))
    : el("span", { class: "ov-prop3", title: "noch keine gesetzte Note – es zählt der Vorschlag" }, `≈ ${minus(r.half2)}`);
}

/// Rechenweg der Jahresnote wie „So wurde gerechnet“: Ergebnis, zwei Zeilen mit Anteil, Balken,
/// die Rechnung des Kerns nur aufgeklappt.
function yearDetail(r, o) {
  const s2 = o.uses_share && o.share ? o.share[0] : null;
  const pct = (v) => `${Math.round(v * 100)} %`;
  const alt = r.proposal?.alternative ? " / " + minus(r.proposal.alternative) : "";
  const prop = r.proposal ? `≈ ${minus(r.proposal.label)}${alt}` : "";
  const head = el("div", { class: "bd-result" },
    el("span", { class: "muted small" }, r.year_grade ? "Jahresnote" : "Vorschlag"),
    el("span", {},
      el("strong", { class: "bd-total" }, r.year_grade ? minus(r.year_grade) : prop || "–"),
      r.year_grade && prop ? el("span", { class: "mono muted" }, ` ${prop}`) : null));
  const line = (label, share, tone, value, hint) => el("div", { class: "bd-row" },
    el("div", { class: "bd-line" },
      el("span", { class: "bd-label" }, share !== null ? el("span", { class: "bd-sw", style: `opacity:${tone}` }) : null, label),
      el("span", { class: "muted mono" }, share !== null ? pct(share) : ""),
      el("span", { class: "mono bd-val" }, value)),
    hint ? el("div", { class: "muted small bd-sub" }, hint) : null);
  const h2Hint = !r.half2 ? "noch ohne Wert" : r.half2_is_set ? "gesetzt" : "Vorschlag, noch nicht gesetzt";
  const lines = [
    line("1. Halbjahr", s2 !== null ? 1 - s2 : null, 0.42, r.half1 ? minus(r.half1) : "–", r.half1 ? "Halbjahreszeugnis" : "noch nicht gesetzt"),
    line("2. Halbjahr", s2, 1, yearHalf2(r), h2Hint),
  ];
  const bar = s2 !== null ? el("div", {},
    segBar([{ value: 1 - s2, tone: 0.42, label: "1. Halbjahr" }, { value: s2, tone: 1, label: "2. Halbjahr" }]),
    el("p", { class: "muted small" }, `So viel zählt jedes Halbjahr: ${pct(1 - s2)} · ${pct(s2)}`))
    : el("p", { class: "muted small" }, o.uses_share ? "Anteil des 2. Halbjahres noch nicht festgelegt." : "Vorschlag aus allen Leistungen beider Halbjahre.");
  const formula = (r.explanation ?? []).length
    ? el("details", {}, el("summary", {}, "Rechnung zeigen"), el("pre", {}, r.explanation.map(minus).join("\n"))) : null;
  return el("div", { class: "bd" }, head, bar, ...lines, formula);
}

// ------------------------------------------------------------ Abgleich mit iPad und iPhone

const CLOUD_HINT = "Die Handreichung des Landes NRW untersagt Kopien schulischer Daten in Cloud-Diensten wie iCloud oder OneDrive. NoKuS legt dort nur Ende-zu-Ende-verschlüsselte Pakete ab; der Anbieter kann sie nicht lesen. Er erhält die Verbindungs- und Kontodaten (z. B. Zeitpunkt und Größe der Dateien); seine Speicherorte können außerhalb der EU liegen. Ob das an deiner Schule zulässig ist, entscheidet die Schulleitung mit der behördlichen Datenschutzbeauftragten bzw. dem behördlichen Datenschutzbeauftragten. Hole die Zustimmung vorher ein und nenne den Dienst in deiner Genehmigung nach § 2 Abs. 2 VO-DV I. Ohne Zustimmung nutze den Abgleich im WLAN.";

function stopPairPoll() {
  clearInterval(state.pairPoll);
  state.pairPoll = null;
}

async function saveSettings(patch) {
  const settings = { ...state.overview.settings, ...patch };
  apply(await invoke("set_sync_settings", { settings }));
  autoSync();
}

async function startPairing() {
  try {
    const o = state.overview;
    // Im WLAN muss der PC warten, damit das Gerät seine Hallo-Nachricht loswird
    if (o.settings.mode === "wlan" && !o.wlan_port) apply(await invoke("wlan", { on: true }));
    state.pairing = await invoke("start_pairing");
    const before = new Set(o.pairings.map((p) => `${p.peer}|${p.check_code}`));
    stopPairPoll();
    state.pairPoll = setInterval(async () => {
      try {
        if (state.overview.settings.mode === "folder" && state.overview.settings.folder) await invoke("sync_folder");
        apply(await invoke("init"));
        // neu gekoppelt: neues Gerät oder neuer Schlüssel für ein bekanntes
        const fresh = state.overview.pairings.find((p) => !before.has(`${p.peer}|${p.check_code}`));
        if (fresh) {
          stopPairPoll();
          state.pairing = null;
          state.justPaired = fresh;
          setTimeout(() => { state.justPaired = null; }, 60000);
          renderSync();
        }
      } catch (e) {
        showError("#error", e);
      }
    }, 3000);
    renderSync();
  } catch (e) {
    showError("#error", e);
  }
}

/// Prüfcode stimmt auf beiden Geräten: Kopplung hier bestätigen. Erst dann gehen Daten hin und her.
async function confirmPairing(p) {
  try {
    // Den angezeigten Prüfcode mitschicken: Hat sich der Schlüssel inzwischen geändert, bestätigt
    // der Kern nicht (Gegenprüfung 14.12.2026, F3)
    apply(await invoke("confirm_pairing", { peer: p.peer, checkCode: p.check_code }));
    if (state.justPaired && state.justPaired.peer === p.peer) {
      state.justPaired = state.overview.pairings.find((q) => q.peer === p.peer) || null;
    }
    renderSync();
    autoSync();
  } catch (e) {
    showError("#error", e);
    // neuen Prüfcode zeigen
    try {
      apply(await invoke("init"));
      if (state.justPaired && state.justPaired.peer === p.peer) {
        state.justPaired = state.overview.pairings.find((q) => q.peer === p.peer) || null;
      }
      renderSync();
    } catch (_) { /* Fehler steht schon da */ }
  }
}

async function unpairDevice(p) {
  if (!confirm(`Kopplung mit ${p.label} aufheben? Danach gleicht dieser PC nicht mehr direkt mit diesem Gerät ab. Die Daten auf allen Geräten bleiben.`)) return;
  try {
    apply(await invoke("unpair", { peer: p.peer }));
    if (state.justPaired && state.justPaired.peer === p.peer) state.justPaired = null;
    renderSync();
  } catch (e) {
    showError("#error", e);
  }
}

async function cancelPairing() {
  stopPairPoll();
  state.pairing = null;
  try { await invoke("cancel_pairing"); } catch (_) { /* egal */ }
  renderSync();
}

function cloudHint(onAccept) {
  const consent = el("input", { type: "checkbox" });
  const ok = el("button", { type: "button", class: "primary", disabled: true, onclick: () => { $("#dlg").close(); onAccept(); } }, "Einschalten");
  consent.addEventListener("change", () => { ok.disabled = !consent.checked; });
  openDialog(
    el("h3", {}, "Cloud-Ordner"),
    el("p", {}, CLOUD_HINT),
    el("label", { class: "check" }, consent, " Die Zustimmung liegt vor"),
    el("div", { class: "row" }, ok, el("button", { type: "button", onclick: () => { $("#dlg").close(); renderSync(); } }, "Abbrechen")));
}

async function chooseMode(mode) {
  const s = state.overview.settings;
  if (mode === "folder" && !s.cloud_accepted) {
    return cloudHint(() => saveSettings({ mode, cloud_accepted: true }).then(renderSync));
  }
  await saveSettings({ mode });
  renderSync();
}

async function chooseFolder() {
  const dir = await dialog.open({ directory: true, multiple: false });
  if (!dir) return;
  await saveSettings({ folder: dir });
  renderSync();
}

/// „vor 5 Min. abgeglichen“ bzw. Datum; Hinweis, wenn noch kein Abgleich war.
function lastSyncText(iso, now = new Date()) {
  if (!iso) return "noch nicht abgeglichen";
  const t = new Date(iso);
  if (Number.isNaN(t.getTime())) return "";
  const min = Math.round((now - t) / 60000);
  if (min < 1) return "gerade abgeglichen";
  if (min < 60) return `vor ${min} Min. abgeglichen`;
  if (min < 24 * 60) return `vor ${Math.round(min / 60)} Std. abgeglichen`;
  return `zuletzt am ${t.toLocaleDateString("de-DE")} abgeglichen`;
}

/// Gekoppeltes Gerät seit über 60 Tagen still: vermutlich nicht mehr in Gebrauch.
function staleText(iso, now = new Date()) {
  if (!iso) return "";
  const t = new Date(iso);
  if (Number.isNaN(t.getTime()) || now - t < 60 * 86400000) return "";
  return "Seit über zwei Monaten kein Abgleich. Ist das Gerät nicht mehr in Gebrauch, hebe die Kopplung auf – sonst bewahrt NoKuS Löschmarken für dieses Gerät auf, und die Abgleichpakete wachsen.";
}

async function renderSync() {
  const o = state.overview;
  const pair = o.pairings.length > 0;
  const blocks = [];

  // Moment nach dem Koppeln: dieselbe Marke wie am iPad, ohne Bewegung (eine Minute lang)
  if (state.justPaired) {
    const p = state.justPaired;
    blocks.push(el("div", { class: "item paired" }, markSvg(56),
      el("div", { class: "h" }, `Gekoppelt mit ${p.label}`),
      el("p", { class: "small" }, "Prüfcode ", el("strong", { class: "mono" }, p.check_code), " – auf dem anderen Gerät muss derselbe stehen."),
      p.confirmed
        ? el("p", { class: "muted small" }, "Bestätigt. Bestätige den Prüfcode auch auf dem anderen Gerät, dann gleichen beide ab.")
        : [el("p", { class: "small" }, "Erst wenn du den Prüfcode auf beiden Geräten bestätigst, gehen Daten hin und her. Steht dort ein anderer, hebe die Kopplung auf."),
           el("div", { class: "row" },
             el("button", { class: "primary", onclick: () => confirmPairing(p) }, "Prüfcode stimmt überein"),
             el("button", { class: "danger", onclick: () => unpairDevice(p) }, "Stimmt nicht – aufheben"))]));
  }

  // Kopplung
  if (state.pairing) {
    const qr = el("div", { class: "qr" });
    qr.innerHTML = state.pairing.svg; // SVG aus dem Kern (nur Pfade, kein Skript)
    blocks.push(el("div", { class: "item" },
      el("div", { class: "h" }, "QR-Code am iPad oder iPhone scannen"),
      el("p", { class: "small" }, "iPad oder iPhone: Einstellungen → Abgleich → Gerät koppeln → QR-Code scannen. Der Code gilt 15 Minuten."),
      qr,
      el("details", {}, el("summary", { class: "small" }, "Code als Text (zum Einfügen am iPad oder iPhone)"),
        el("code", { class: "small mono", style: "word-break: break-all" }, state.pairing.code)),
      el("p", { class: "muted small" }, o.settings.mode === "folder"
        ? "Nach dem Scannen: dort „Jetzt abgleichen“ – der PC sieht die Kopplung im Ordner. Danach den Prüfcode auf beiden Geräten vergleichen und bestätigen."
        : o.settings.mode === "wlan"
          ? "Nach dem Scannen: dort „Jetzt abgleichen“ – der PC wartet im WLAN. Danach den Prüfcode auf beiden Geräten vergleichen und bestätigen."
          : "Wähle unten zuerst einen Weg (WLAN oder Cloud-Ordner), damit die Kopplung beim PC ankommt."),
      el("button", { onclick: cancelPairing }, "Abbrechen")));
  } else if (pair) {
    blocks.push(el("div", { class: "item" },
      el("div", { class: "h" }, "Gekoppelte Geräte"),
      o.pairings.map((p) => el("div", { class: "row pairing" },
        el("span", {}, el("strong", {}, p.label), " ", el("span", { class: p.confirmed ? "badge done" : "badge" }, `Prüfcode ${p.check_code}`),
          el("span", { class: "muted small" }, p.confirmed ? ` · ${lastSyncText(p.last_sync)}` : " · Prüfcode noch nicht bestätigt, es wird nicht abgeglichen"),
          staleText(p.last_sync) ? el("div", { class: "neg small" }, staleText(p.last_sync)) : null),
        p.confirmed ? null : el("button", { onclick: () => confirmPairing(p) }, "Prüfcode bestätigen"),
        el("button", { class: "danger", onclick: () => unpairDevice(p) }, "Aufheben"))),
      el("p", { class: "muted small" }, "Änderungen wandern auch über ein drittes Gerät weiter: Ist das iPhone nur mit dem iPad gekoppelt, kommen seine Einträge über das iPad hier an."),
      el("button", { onclick: startPairing }, "Weiteres Gerät koppeln …")));
  } else {
    blocks.push(el("div", { class: "item" },
      el("div", { class: "h" }, "Noch nicht gekoppelt"),
      el("p", { class: "small" }, "Der PC zeigt einen QR-Code, iPad oder iPhone scannen ihn. Danach ist alles, was zwischen den Geräten wandert, Ende-zu-Ende verschlüsselt."),
      el("button", { class: "primary", onclick: startPairing }, "Mit iPad oder iPhone koppeln …")));
  }

  // Weg
  const radio = (value, label) => {
    const r = el("input", { type: "radio", name: "mode", value });
    r.checked = o.settings.mode === value;
    r.addEventListener("change", () => chooseMode(value));
    return el("label", { class: "check" }, r, " ", label);
  };
  const way = [el("div", { class: "h" }, "Weg"), radio("off", "Aus"), radio("wlan", "WLAN (ohne Cloud)"), radio("folder", "Cloud-Ordner (verschlüsselt)")];
  if (o.settings.mode === "wlan") {
    way.push(el("p", { class: "small" }, o.wlan_port
      ? `Der PC wartet auf iPad und iPhone (Port ${o.wlan_port}${o.wlan_visible ? ", im Netz sichtbar" : ", Bonjour nicht verfügbar"}). Dort „Jetzt abgleichen“.`
      : "Zum Abgleichen den PC warten lassen und am iPad oder iPhone „Jetzt abgleichen“ tippen."),
      el("button", { class: o.wlan_port ? "" : "primary", onclick: async () => { apply(await invoke("wlan", { on: !o.wlan_port })); renderSync(); } },
        o.wlan_port ? "Warten beenden" : "Mit iPad/iPhone abgleichen (warten)"),
      el("p", { class: "muted small" }, "Beide Geräte im selben Netz, kein öffentliches WLAN. Windows fragt beim ersten Mal nach der Firewall: nur „Private Netzwerke“ erlauben. Schul-WLANs trennen Geräte oft voneinander – dann den Cloud-Ordner nehmen."));
  }
  if (o.settings.mode === "folder") {
    way.push(el("p", { class: "small" }, o.settings.folder ? `Ordner: ${o.settings.folder}` : "Noch kein Ordner gewählt."),
      el("div", { class: "row" },
        el("button", { onclick: chooseFolder }, o.settings.folder ? "Anderen Ordner …" : "Ordner wählen …"),
        o.settings.folder && pair && el("button", { class: "primary", onclick: async () => {
          try { toast(await invoke("sync_folder")); await refresh(); renderSync(); } catch (e) { showError("#error", e); }
        } }, "Jetzt abgleichen")),
      el("p", { class: "muted small" }, "Am iPad und iPhone denselben Ordner wählen (z. B. iCloud Drive/NoKuS). Dort liegen nur verschlüsselte Dateien. Der PC gleicht beim Start ab und sobald hier oder auf einem anderen Gerät etwas geändert wurde."));
  }
  blocks.push(el("div", { class: "item" }, way));

  // Bitte entscheiden
  const list = await invoke("conflicts");
  const decide = list.filter((c) => c.needs_decision);
  const notes = list.filter((c) => !c.needs_decision);
  const after = async () => { await refresh(); renderSync(); };
  blocks.push(el("div", { class: "item" },
    el("div", { class: "h" }, "Bitte entscheiden", decide.length ? el("span", { class: "badge over" }, decide.length) : el("span", { class: "badge done" }, "nichts offen")),
    decide.map((c) => el("div", { class: "conflict" },
      el("strong", {}, c.subject), el("div", { class: "muted small" }, c.text),
      el("div", { class: "row" },
        el("button", { onclick: async () => { await invoke("resolve_conflict", { id: c.id, keepLocal: true }); after(); } }, `Hier: ${minus(c.local_value)}`),
        el("button", { onclick: async () => { await invoke("resolve_conflict", { id: c.id, keepLocal: false }); after(); } }, `Vom anderen Gerät: ${minus(c.remote_value)}`)))),
    notes.length ? el("div", { class: "h", style: "margin-top: 12px" }, "Hinweise") : null,
    notes.map((c) => el("div", { class: "conflict" },
      el("strong", {}, c.subject), el("div", { class: "muted small" }, c.text),
      el("button", { class: "ghost", onclick: async () => { await invoke("dismiss_conflict", { id: c.id }); after(); } }, "Ausblenden")))));

  // Notbremse und Sicherung
  blocks.push(el("div", { class: "item" },
    el("div", { class: "h" }, "Weitere"),
    el("div", { class: "row" },
      el("button", { onclick: async () => {
        if (!confirm("Stand vor dem letzten Abgleich zurückholen? Alles, was seitdem auf diesem PC geändert wurde, geht verloren. Der Abgleich wird ausgeschaltet.")) return;
        try { apply(await invoke("restore_snapshot")); toast("Stand vor dem letzten Abgleich wiederhergestellt. Abgleich ist aus."); render(); } catch (e) { showError("#error", e); }
      } }, "Stand vor dem letzten Abgleich …"),
      el("button", { onclick: () => {
        if (state.overview.school_year && !confirm("Eine Sicherung ersetzt alles auf diesem PC und hebt die Kopplung auf. Fortfahren?")) return;
        pickBackup();
      } }, "Sicherung von iPad oder iPhone übernehmen …"))));

  $("#view").replaceChildren(backBar(), el("div", { class: "list" }, blocks));
}

boot();
