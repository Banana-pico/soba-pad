// バージョン番号の確認と一括更新。
//
// 版は各 Cargo.toml と Cargo.lock に書かれている。タグを付ける前に、これらがずれていないことを確かめる。
//
//   node scripts/version.mjs            … 現在の版と、ずれがないかを表示(ずれていれば終了コード 1)
//   node scripts/version.mjs 1.0.0      … すべてをまとめて 1.0.0 にする
//
// Git のタグは `v` + 版(例: v0.2.0)。

import { readFileSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const SEMVER = /^\d+\.\d+\.\d+$/;

/** Cargo.toml の [package] の version(先頭の version = "..." が本体) */
const TOML_VERSION = /^(version\s*=\s*")(\d+\.\d+\.\d+)(")/m;

/** Cargo.lock の指定パッケージのエントリ */
const lockOf = (name) => new RegExp(`(name = "${name}"\\r?\\nversion = ")(\\d+\\.\\d+\\.\\d+)(")`);

const FILES = [
  // アプリ本体と共有コア
  { path: "crates/sobapad-core/Cargo.toml", re: TOML_VERSION, label: "core Cargo.toml" },
  { path: "crates/sobapad-win/Cargo.toml", re: TOML_VERSION, label: "win Cargo.toml" },
  { path: "crates/sobapad-win/Cargo.lock", re: lockOf("sobapad-win"), label: "win Cargo.lock" },
  { path: "crates/sobapad-win/Cargo.lock", re: lockOf("sobapad-core"), label: "win lock (core)" },
  { path: "crates/sobapad-core/Cargo.lock", re: lockOf("sobapad-core"), label: "core Cargo.lock" },
];

/** 各ファイルの現在の版を { label: version } で返す。読めなければ null */
export function readVersions(root) {
  const out = {};
  for (const f of FILES) {
    const m = f.re.exec(readFileSync(join(root, f.path), "utf8"));
    out[f.label] = m ? m[2] : null;
  }
  return out;
}

/** すべて同じ版か。同じなら { ok: true, version }、ずれていれば { ok: false, versions } */
export function checkVersions(root) {
  const versions = readVersions(root);
  const set = new Set(Object.values(versions));
  return set.size === 1 && !set.has(null) ? { ok: true, version: [...set][0], versions } : { ok: false, versions };
}

/** すべての場所を指定の版にそろえる。不正な版は例外 */
export function setVersions(root, version) {
  if (!SEMVER.test(version)) throw new Error(`版は x.y.z の形で指定してください: ${version}`);
  for (const f of FILES) {
    const p = join(root, f.path);
    const text = readFileSync(p, "utf8");
    if (!f.re.test(text)) throw new Error(`${f.label} から版を見つけられません`);
    writeFileSync(p, text.replace(f.re, `$1${version}$3`));
  }
}

// ---- コマンドライン ----
if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const root = join(dirname(fileURLToPath(import.meta.url)), "..");
  const arg = process.argv[2];
  try {
    if (arg) {
      setVersions(root, arg);
      console.log(`版を ${arg} にそろえました。変更をコミットして、タグ v${arg} を付けてください。`);
    }
    const r = checkVersions(root);
    for (const [k, v] of Object.entries(r.versions)) console.log(`  ${k.padEnd(16)} ${v ?? "(読めません)"}`);
    if (r.ok) console.log(`OK: すべて ${r.version}(タグは v${r.version})`);
    else {
      console.error("NG: 版がそろっていません");
      process.exit(1);
    }
  } catch (e) {
    console.error(String(e.message ?? e));
    process.exit(1);
  }
}
