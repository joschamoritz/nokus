// Prüft ohne Swift-Compiler, ob die iPad-App den Rust-Kern richtig aufruft:
// Funktionsname und Argument-Labels jedes Aufrufs gegen die erzeugten UniFFI-Bindings.
// Aufruf über scripts/check-swift-calls.sh (erzeugt die Bindings vorher).
//
//   node scripts/check-swift-calls.js <nokus_ffi.swift> <Swift-Quellordner>
//
// Geprüft werden Aufrufe am Speicher ($0., store., s.) und die freien Funktionen der
// Schnittstelle. Gleichnamige Methoden eigener App-Klassen bleiben außen vor.
"use strict";
const fs = require("fs");
const path = require("path");

const [bindingsFile, srcDir] = process.argv.slice(2);
if (!bindingsFile || !srcDir) {
  console.error("Aufruf: node check-swift-calls.js <nokus_ffi.swift> <Swift-Quellordner>");
  process.exit(2);
}
const B = fs.readFileSync(bindingsFile, "utf8");

// Signaturen der Schnittstelle (interne Hilfsfunktionen von UniFFI ausgenommen)
const skip = /^(uniffi|ffi|FfiConverter|lift$|lower$|read$|write$|check$|hash$|allocationSize$|tryLift|tryRead|rustCall|makeRustCall|createReader|createWriter)/;
const sigs = {};
const sigRe = /(?:public |open )?func ([a-zA-Z0-9_]+)\(([^)]*)\)/g;
let m;
while ((m = sigRe.exec(B))) {
  const name = m[1];
  if (skip.test(name)) continue;
  const labels = m[2].trim()
    ? m[2].split(",").map((p) => p.trim().split(":")[0].trim().split(/\s+/)[0])
    : [];
  (sigs[name] ??= []).push(labels);
}
const free = new Set([...B.matchAll(/^public func ([a-zA-Z0-9_]+)\(/gm)]
  .map((x) => x[1])
  .filter((n) => !skip.test(n) && !n.startsWith("FfiConverter")));

// Argumente eines Aufrufs ab der öffnenden Klammer (Klammern und Strings beachten)
function args(text, start) {
  let depth = 0;
  let cur = "";
  const out = [];
  for (let i = start; i < text.length; i++) {
    const c = text[i];
    if (c === '"') {
      let j = i + 1;
      while (j < text.length && text[j] !== '"') {
        if (text[j] === "\\") j++;
        j++;
      }
      cur += text.slice(i, j + 1);
      i = j;
      continue;
    }
    if ("([{".includes(c)) {
      depth++;
      if (depth === 1) continue;
    }
    if (")]}".includes(c)) {
      depth--;
      if (depth === 0) {
        if (cur.trim()) out.push(cur);
        return out;
      }
    }
    if (c === "," && depth === 1) {
      out.push(cur);
      cur = "";
      continue;
    }
    cur += c;
  }
  return out;
}

let calls = 0;
const problems = [];
for (const f of fs.readdirSync(srcDir).filter((x) => x.endsWith(".swift")).sort()) {
  const t = fs.readFileSync(path.join(srcDir, f), "utf8");
  for (const [name, variants] of Object.entries(sigs)) {
    const callRe = new RegExp("[.\\s(!]" + name + "\\(", "g");
    let k;
    while ((k = callRe.exec(t))) {
      const recv = t.slice(Math.max(0, k.index - 20), k.index + 1);
      if (/func\s*$/.test(recv)) continue;
      const onStore = /(\$0|store\??|store!|\bs)\.$/.test(recv);
      const isFree = free.has(name) && (!/\.$/.test(recv) || /NoKuS\.$/.test(recv));
      if (!onStore && !isFree) continue;
      calls++;
      const labels = args(t, k.index + name.length + 1).map((x) => {
        const mm = x.match(/^\s*([a-zA-Z_][a-zA-Z0-9_]*)\s*:(?!:)/);
        return mm ? mm[1] : "_";
      });
      const ok = variants.some((v) => v.length === labels.length && v.every((l, i) => l === labels[i] || l === "_"));
      if (!ok) {
        const line = t.slice(0, k.index).split("\n").length;
        const want = [...new Set(variants.map((v) => "(" + v.join(", ") + ")"))].join(" | ");
        problems.push(`${f}:${line}  ${name}(${labels.join(", ")})  – Schnittstelle: ${want}`);
      }
    }
  }
}

if (problems.length) {
  console.log(problems.join("\n"));
  console.log(`\n${problems.length} Abweichung(en) bei ${calls} geprüften Aufrufen.`);
  process.exit(1);
}
console.log(`Keine Abweichungen (${calls} Aufrufe geprüft).`);
