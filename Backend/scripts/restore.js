#!/usr/bin/env node
/* Restore a database backup and validate the result (#681).
 *
 * Usage:
 *   DATABASE_URL=postgresql://… node scripts/restore.js <dump> <manifest.json> [--yes] [--dry-run]
 *
 * For an encrypted backup, supply the key that created it through
 * `BACKUP_ENCRYPTION_KEY` or `BACKUP_ENCRYPTION_KEY_FILE`. The dump is
 * decrypted in memory, verified against the manifest, and restored through a
 * private temporary file that is deleted immediately afterwards.
 *
 * With `--dry-run` the dump and manifest are validated and the planned restore
 * is printed, but no database writes are made.
 *
 * The process is deliberately gated:
 *
 *   1. The dump is verified against its manifest *before* anything is touched.
 *      Restoring a corrupt dump over a live database is worse than not
 *      restoring at all.
 *   2. The target database is named and the operator must confirm (or pass
 *      `--yes` for automation).
 *   3. `pg_restore`/`psql` runs with `--clean --if-exists` so the restore is
 *      idempotent and re-runnable.
 *   4. Row counts are read back and compared to the manifest. A mismatch is a
 *      non-zero exit: the restore is not "done" until the data is proven back.
 *
 * See docs/backend/runbook.md §9 for the operator procedure.
 */
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const readline = require("node:readline");
const {
  requireDatabaseUrl,
  databaseName,
  run,
  readExactTableCounts,
  readManifest,
  loadEncryptionKey,
} = require("./backup-lib");
const { verifyBackup, validateRestore, parseManifest } = require("../dist/backup/backup");

function parseArgs(argv) {
  const args = { yes: false, dryRun: false, positional: [] };
  for (const arg of argv) {
    if (arg === "--yes" || arg === "-y") args.yes = true;
    else if (arg === "--dry-run") args.dryRun = true;
    else args.positional.push(arg);
  }
  return args;
}

async function confirm(prompt) {
  const rl = readline.createInterface({ input: process.stdin, output: process.stdout });
  const answer = await new Promise((resolve) => rl.question(prompt, resolve));
  rl.close();
  return /^y(es)?$/i.test(answer.trim());
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  const [dumpPath, manifestPath] = args.positional;
  if (!dumpPath || !manifestPath) {
    console.error("usage: node scripts/restore.js <dump> <manifest.json> [--yes] [--dry-run]");
    process.exit(1);
  }

  const databaseUrl = requireDatabaseUrl();

  if (!fs.existsSync(dumpPath)) {
    console.error(`dump not found: ${dumpPath}`);
    process.exit(1);
  }

  const manifest = readManifest(manifestPath, parseManifest);
  const storedDump = fs.readFileSync(dumpPath);
  const encryptionKey = loadEncryptionKey();

  // Step 1: never restore an unverified dump. Encrypted backups are decrypted
  // with the externally supplied key and checked against the plaintext checksum.
  const verification = verifyBackup(manifest, storedDump, encryptionKey);
  if (!verification.ok || !verification.dump) {
    console.error("Refusing to restore: the dump does not match its manifest.");
    for (const failure of verification.failures) {
      console.error(`  [${failure.check}] ${failure.detail}`);
    }
    process.exit(1);
  }
  const dump = verification.dump;
  console.log(`Verified ${dumpPath} against ${manifestPath}`);

  const target = databaseName(databaseUrl);

  // Dry run: report the validated plan and stop before any database write.
  if (args.dryRun) {
    console.log("Dry run complete. No database writes were made.");
    console.log(`  target database: ${target}`);
    console.log(`  dump:            ${dumpPath} (${manifest.format}, ${manifest.bytes} bytes)`);
    console.log(`  encrypted:       ${manifest.encryption ? `${manifest.encryption.algorithm} (${manifest.encryption.kdf})` : "no"}`);
    console.log(`  tables:          ${manifest.tables.length}`);
    console.log("  planned steps:");
    if (manifest.encryption) {
      console.log("    - decrypt the dump in memory with the supplied key");
    }
    console.log("    - restore the dump into the target database");
    if (manifest.format === "custom") {
      console.log("      pg_restore --clean --if-exists --no-owner --no-privileges");
    } else {
      console.log("      psql -v ON_ERROR_STOP=1 -f <dump>");
    }
    console.log("    - compare restored row counts with the manifest");
    return;
  }

  // Step 2: confirm the target.
  if (!args.yes) {
    const ok = await confirm(
      `Restore backup of "${manifest.database}" into database "${target}"? This overwrites existing data. [y/N] `
    );
    if (!ok) {
      console.error("Aborted.");
      process.exit(1);
    }
  }

  // Step 3: restore. For an encrypted backup, write the verified plaintext to
  // a private temporary file (pg_restore/psql need a path) and remove it as
  // soon as the restore command finishes.
  console.log(`Restoring into "${target}"…`);
  let tempDumpPath;
  let restorePath = dumpPath;
  if (manifest.encryption) {
    tempDumpPath = path.join(
      os.tmpdir(),
      `kovara-restore-${process.pid}-${Date.now()}.${manifest.format === "custom" ? "dump" : "sql"}`
    );
    fs.writeFileSync(tempDumpPath, dump, { mode: 0o600 });
    restorePath = tempDumpPath;
  }

  try {
    if (manifest.format === "custom") {
      run("pg_restore", [
        "--clean",
        "--if-exists",
        "--no-owner",
        "--no-privileges",
        "--dbname",
        databaseUrl,
        restorePath,
      ]);
    } else {
      run("psql", [databaseUrl, "-v", "ON_ERROR_STOP=1", "-f", restorePath]);
    }
  } finally {
    if (tempDumpPath) {
      try {
        fs.unlinkSync(tempDumpPath);
      } catch {
        // Best effort cleanup; the restore result is what matters.
      }
    }
  }

  // Step 4: prove the data came back.
  console.log("Validating restored row counts…");
  const restored = readExactTableCounts(databaseUrl, manifest.tables);
  const validation = validateRestore(manifest, restored);

  if (!validation.ok) {
    console.error("Restore validation FAILED:");
    for (const failure of validation.failures) {
      console.error(`  [${failure.check}] ${failure.detail}`);
    }
    process.exit(1);
  }

  console.log(`Restore validated: ${manifest.tables.length} tables match the backup.`);
}

main().catch((err) => {
  console.error(err.message || err);
  process.exit(1);
});
