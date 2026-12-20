// Teil von scripts/lizenzen.sh: führt die Ausgabe von cargo-about mit core/licenses/zusatz.json
// zusammen und schreibt je Plattform eine Datei für „Lizenzen und Hinweise“.
// Aufruf: node scripts/lizenzen.js <Repo-Stamm> <Ordner mit ios.json, pc.json, meta-*.json> [--check]
"use strict";
const fs = require("fs");
const path = require("path");

const [root, tmp, mode] = process.argv.slice(2);
const check = mode === "--check";

const ZIELE = {
  ios: path.join(root, "apps/ios/Sources/Lizenzen.json"),
  pc: path.join(root, "apps/desktop/ui/lizenzen.json"),
};

const zusatz = JSON.parse(fs.readFileSync(path.join(root, "core/licenses/zusatz.json"), "utf8"));

/** Zeilenenden vereinheitlichen, Leerraum am Zeilenende und leere Rand-Zeilen entfernen. */
function sauber(text) {
  return text
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .map((z) => z.replace(/[ \t]+$/, ""))
    .join("\n")
    .replace(/^\n+/, "")
    .replace(/\n+$/, "");
}

function crateQuelle(name, version) {
  return `https://crates.io/crates/${name}/${version}`;
}

/** Ordner und Fassung eines Crates aus `cargo metadata` (bei mehreren Fassungen die höchste). */
function crateInfo(meta, name) {
  const pakete = meta.packages.filter((p) => p.name === name);
  if (pakete.length === 0) throw new Error(`Crate ${name} fehlt in cargo metadata`);
  pakete.sort((a, b) => a.version.localeCompare(b.version, "en", { numeric: true }));
  const p = pakete[pakete.length - 1];
  return { dir: path.dirname(p.manifest_path), version: p.version };
}

function bauen(plattform) {
  const about = JSON.parse(fs.readFileSync(path.join(tmp, `${plattform}.json`), "utf8"));
  const meta = JSON.parse(fs.readFileSync(path.join(tmp, `meta-${plattform}.json`), "utf8"));

  // Gruppen aus cargo-about; gleiche Texte zusammenlegen. Liefert ein Crate keine eigene
  // Lizenzdatei, nimmt cargo-about den Mustertext mit „<year> <owner>“; dann steht dort die
  // Autorenangabe aus dem Crate (ohne Mailadressen), damit kein Platzhalter angezeigt wird.
  const PLATZHALTER = /^(Copyright\s*(\(c\))?)\s*(<year>|\[year\]).*$/im;
  // Crates, deren Texte ganz aus zusatz.json kommen („ersetzt_crate“)
  const ersetzt = new Set(
    zusatz.bausteine.filter((z) => z.ersetzt_crate && z.plattformen.includes(plattform)).map((z) => z.aus_crate.crate),
  );
  const nachText = new Map();
  for (const l of about.licenses) {
    const grundtext = sauber(l.text);
    for (const u of l.used_by) {
      const c = u.crate;
      if (ersetzt.has(c.name)) continue;
      let text = grundtext;
      if (PLATZHALTER.test(text)) {
        const autoren = (c.authors || []).map((a) => a.replace(/\s*<[^>]*>/g, "").trim()).filter(Boolean);
        const wer = autoren.length ? autoren.join(", ") : `the ${c.name} authors`;
        text = text.replace(PLATZHALTER, (_, kopf) => `${kopf.trim()} ${wer}`);
      }
      let g = nachText.get(text);
      if (!g) {
        g = { titel: l.name, id: l.id, text, bausteine: [] };
        nachText.set(text, g);
      }
      if (!g.bausteine.some((b) => b.name === c.name && b.version === c.version)) {
        g.bausteine.push({ name: c.name, version: c.version, quelle: crateQuelle(c.name, c.version) });
      }
    }
  }
  const gruppen = [...nachText.values()];

  // Bestandteile, die cargo-about nicht sieht
  const vorne = [];
  for (const z of zusatz.bausteine) {
    if (!z.plattformen.includes(plattform)) continue;
    const info = z.aus_crate ? crateInfo(meta, z.aus_crate.crate) : null;
    let version = info ? info.version : "";
    const v = z.aus_crate && z.aus_crate.version;
    if (v && v.aus === "build-metadata") {
      version = version.split("+")[1] || version;
    } else if (v && v.datei) {
      const inhalt = fs.readFileSync(path.join(info.dir, v.datei), "latin1");
      const m = inhalt.match(new RegExp(v.muster));
      if (!m) throw new Error(`Fassung von ${z.name} nicht gefunden (${v.datei})`);
      version = m[1];
    } else if (z.version_text && info) {
      version = `${z.version_text} ${info.version}`;
    }
    const baustein = { name: z.name, version, quelle: z.quelle };

    if (z.gruppe) {
      // an den vorhandenen Text des genannten Crates anhängen (z. B. MPL-2.0 von uniffi)
      const g = gruppen.find((x) => x.id === z.gruppe && x.bausteine.some((b) => b.name === z.gruppe_crate));
      if (!g) throw new Error(`Gruppe ${z.gruppe} mit ${z.gruppe_crate} fehlt für ${z.name}`);
      g.bausteine.push(baustein);
      continue;
    }
    const teile = [];
    if (z.vortext) teile.push(z.vortext);
    if (z.text) teile.push(z.text);
    if (z.datei) teile.push(fs.readFileSync(path.join(root, "core/licenses", z.datei), "utf8"));
    for (const d of (z.aus_crate && z.aus_crate.dateien) || []) {
      teile.push(fs.readFileSync(path.join(info.dir, d), "utf8"));
    }
    if (teile.length === 0) throw new Error(`Kein Text für ${z.name}`);
    vorne.push({ titel: z.lizenzname, id: z.lizenz, text: sauber(teile.map(sauber).join("\n\n")), bausteine: [baustein] });
  }

  const nachName = (a, b) => a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en", { numeric: true });
  for (const g of gruppen) g.bausteine.sort(nachName);
  gruppen.sort((a, b) => a.titel.localeCompare(b.titel, "en") || nachName(a.bausteine[0], b.bausteine[0]));

  const lizenzen = [...vorne, ...gruppen];
  return {
    _hinweis: "Erzeugt mit scripts/lizenzen.sh – nicht von Hand ändern.",
    plattform,
    bausteine: lizenzen.reduce((n, l) => n + l.bausteine.length, 0),
    lizenzen,
  };
}

let veraltet = false;
for (const [plattform, ziel] of Object.entries(ZIELE)) {
  const inhalt = JSON.stringify(bauen(plattform), null, 1) + "\n";
  const alt = fs.existsSync(ziel) ? fs.readFileSync(ziel, "utf8").replace(/\r\n/g, "\n") : null;
  if (check) {
    if (alt !== inhalt) {
      console.error(`veraltet: ${path.relative(root, ziel)} – bash scripts/lizenzen.sh ausführen und committen`);
      veraltet = true;
    }
  } else {
    fs.writeFileSync(ziel, inhalt);
    const n = JSON.parse(inhalt);
    console.log(`${path.relative(root, ziel)}: ${n.bausteine} Bausteine, ${n.lizenzen.length} Lizenztexte`);
  }
}
if (veraltet) process.exit(1);
