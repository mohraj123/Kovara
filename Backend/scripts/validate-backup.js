#!/usr/bin/env node
/* Validate a backup file against its manifest (#681), and optionally a restore.
 *
 * Usage:
 *   node scripts/validate-backup.js <dump> <manifest.json> [restored-counts.json]
 *
 * With RESTORED_DATABASE_URL set, row counts are read from that database
 * instead of a counts file. Exits 0 only when every check passes.
 */
const fs = require("node:fs");
const { readManifest, readTableCounts, readExactTableCounts } = require("./backup-lib");

function loadRestoredCounts(countsPath) {
  if (countsPath) return JSON.parse(fs.readFileSync(countsPath, "utf8"));
  const url = process.env.RESTORED_DATABASE_URL;
  if (!url) return null;
  // Count only tables that exist, so a missing one is reported by name.
  return readExactTableCounts(url, readTableCounts(url));
}
const { readManifest, loadEncryptionKey } = require("./backup-lib");
const { verifyBackup, parseManifest } = require("../dist/backup/backup");

function main() {
  const { verifyManifest, parseManifest, validateRestore } = require("../dist/backup/backup");
  const [dumpPath, manifestPath, countsPath] = process.argv.slice(2);
  if (!dumpPath || !manifestPath) {
    console.error("usage: node scripts/validate-backup.js <dump> <manifest.json> [restored-counts.json]");
    process.exit(1);
  }

  if (!fs.existsSync(dumpPath)) {
    console.error(`dump not found: ${dumpPath}`);
    process.exit(1);
  }

  const manifest = readManifest(manifestPath, parseManifest);
  const failures = [...verifyManifest(manifest, fs.readFileSync(dumpPath)).failures];
  const restored = loadRestoredCounts(countsPath);
  if (restored) failures.push(...validateRestore(manifest, restored).failures);
  const dump = fs.readFileSync(dumpPath);
  const encryptionKey = loadEncryptionKey();
  const result = verifyBackup(manifest, dump, encryptionKey);

  if (failures.length === 0) {
    console.log(`OK: ${dumpPath} matches ${manifestPath}`);
    console.log(`  database: ${manifest.database}`);
    console.log(`  created:  ${manifest.createdAt}`);
    console.log(`  bytes:    ${manifest.bytes}`);
    console.log(`  sha256:   ${manifest.sha256}`);
    console.log(`  tables:   ${manifest.tables.length}`);
    console.log(`  restore:  ${restored ? "row counts verified" : "not checked"}`);
    if (manifest.encryption) {
      console.log(`  encrypted: ${manifest.encryption.algorithm} (${manifest.encryption.kdf})`);
    }
    return;
  }

  console.error(`FAILED: validation of ${dumpPath} against ${manifestPath}`);
  for (const failure of failures) {
    console.error(`  [${failure.check}] ${failure.detail}`);
  }
  process.exit(1);
}

main();
