/**
 * Database backup and restore validation (#681).
 *
 * The runbook has always said "back it up with `pg_dump`" and stopped there.
 * That is a procedure, not a controlled process: nothing records what was
 * dumped, nothing proves the dump is complete, and nothing checks the database
 * after a restore. A backup you have never restored is a hope, not a backup.
 *
 * This module is the pure, testable core of the process. It does not shell out
 * to `pg_dump`/`pg_restore` itself — the operator scripts in `Backend/scripts/`
 * do that — so the parts that decide *whether a backup is trustworthy* can be
 * unit-tested without a live PostgreSQL instance (the repo's DB layer is mocked
 * everywhere; see the comment at the top of `src/db.ts`).
 *
 * Three pieces:
 *
 *   1. {@link buildManifest} — the durable record of a backup: when it was
 *      taken, from which database, which tables it claims to contain, and the
 *      SHA-256 of the dump file. Without the checksum a truncated or corrupted
 *      dump is indistinguishable from a good one.
 *   2. {@link verifyManifest} — recompute the checksum and compare it to the
 *      manifest. This is the "is this file the backup it says it is" check.
 *   3. {@link validateRestore} — compare the row counts recorded at backup time
 *      against the counts read back after a restore. This is the "did the
 *      restore actually put the data back" check, and it is the one that
 *      catches a restore that silently dropped a table.
 *
 * The manifest is JSON so it can be stored beside the dump, committed to an
 * artifact store, or diffed between two backups.
 */

import {
  createCipheriv,
  createDecipheriv,
  createHash,
  randomBytes,
  scryptSync,
} from "crypto";

/** Bump when the manifest shape changes incompatibly. */
export const MANIFEST_VERSION = 1;

/** Encryption metadata stored in a manifest so a backup can be decrypted. */
export interface BackupEncryption {
  /** Authenticated encryption algorithm used for the dump. */
  algorithm: "aes-256-gcm";
  /** Key derivation function used to turn the external key into an AES key. */
  kdf: "scrypt";
  /** Base64-encoded random salt for scrypt. */
  salt: string;
  /** Base64-encoded 12-byte GCM nonce. */
  iv: string;
  /** Base64-encoded 16-byte GCM authentication tag. */
  authTag: string;
}

/** Environment variable that supplies the backup encryption key. */
export const BACKUP_ENCRYPTION_KEY_ENV = "BACKUP_ENCRYPTION_KEY";

const SALT_BYTES = 16;
const IV_BYTES = 12;
const AUTH_TAG_BYTES = 16;
const ENCRYPTION_KEY_BYTES = 32;

/** One table's row count, as recorded at backup time and re-read after restore. */
export interface TableCount {
  table: string;
  rows: number;
}

/** The durable record written beside every dump. */
export interface BackupManifest {
  manifestVersion: number;
  /** ISO-8601 timestamp of when the dump was taken. */
  createdAt: string;
  /** Database the dump was taken from (name only — never the full URL). */
  database: string;
  /** `pg_dump` format used: `custom` (default) or `plain`. */
  format: "custom" | "plain";
  /** SHA-256 of the dump file, hex-encoded. */
  sha256: string;
  /** Size of the dump file in bytes. */
  bytes: number;
  /** Row counts per table, captured before the dump. */
  tables: TableCount[];
  /**
   * Present when the dump file is encrypted. `sha256` and `bytes` still
   * describe the plaintext dump, so verification proves the decrypted bytes
   * are exactly what was backed up.
   */
  encryption?: BackupEncryption;
}

/** A single failed check, with enough context to act on it. */
export interface ValidationFailure {
  check: string;
  detail: string;
}

/** The outcome of a validation step. */
export interface ValidationResult {
  ok: boolean;
  failures: ValidationFailure[];
}

/** SHA-256 of a buffer, hex-encoded. */
export function sha256(data: Buffer | string): string {
  return createHash("sha256").update(data).digest("hex");
}

/** Turn an externally supplied key string into scrypt key material. */
function keyMaterial(key: string): Buffer {
  if (typeof key !== "string" || key.trim().length === 0) {
    throw new Error("backup encryption key must be a non-empty string");
  }
  const trimmed = key.trim();
  if (trimmed.startsWith("hex:")) {
    const hex = trimmed.slice(4);
    if (hex.length === 0 || hex.length % 2 !== 0 || !/^[0-9a-fA-F]+$/.test(hex)) {
      throw new Error("backup encryption key has an invalid hex: prefix");
    }
    return Buffer.from(hex, "hex");
  }
  if (trimmed.startsWith("base64:")) {
    const encoded = trimmed.slice(7);
    if (encoded.length === 0 || !/^[A-Za-z0-9+/]+={0,2}$/.test(encoded)) {
      throw new Error("backup encryption key has an invalid base64: prefix");
    }
    const decoded = Buffer.from(encoded, "base64");
    if (decoded.length === 0) {
      throw new Error("backup encryption key has an invalid base64: prefix");
    }
    return decoded;
  }
  return Buffer.from(trimmed, "utf8");
}

function deriveEncryptionKey(key: string, salt: Buffer): Buffer {
  return scryptSync(keyMaterial(key), salt, ENCRYPTION_KEY_BYTES);
}

function decodeBase64Field(value: unknown, field: string, expectedBytes: number): Buffer {
  if (typeof value !== "string" || value.length === 0 || !/^[A-Za-z0-9+/]+={0,2}$/.test(value)) {
    throw new Error(`manifest encryption ${field} must be a base64 string`);
  }
  const decoded = Buffer.from(value, "base64");
  if (decoded.length !== expectedBytes) {
    throw new Error(
      `manifest encryption ${field} must decode to ${expectedBytes} bytes, got ${decoded.length}`
    );
  }
  return decoded;
}

/** Validate and normalize the encryption section of a manifest. */
export function parseEncryptionMetadata(value: unknown): BackupEncryption {
  if (typeof value !== "object" || value === null) {
    throw new Error("manifest encryption must be an object");
  }
  const encryption = value as Record<string, unknown>;
  if (encryption.algorithm !== "aes-256-gcm") {
    throw new Error(
      `manifest encryption algorithm must be "aes-256-gcm", got ${JSON.stringify(encryption.algorithm)}`
    );
  }
  if (encryption.kdf !== "scrypt") {
    throw new Error(
      `manifest encryption kdf must be "scrypt", got ${JSON.stringify(encryption.kdf)}`
    );
  }
  const salt = decodeBase64Field(encryption.salt, "salt", SALT_BYTES);
  const iv = decodeBase64Field(encryption.iv, "iv", IV_BYTES);
  const authTag = decodeBase64Field(encryption.authTag, "authTag", AUTH_TAG_BYTES);

  return {
    algorithm: "aes-256-gcm",
    kdf: "scrypt",
    salt: salt.toString("base64"),
    iv: iv.toString("base64"),
    authTag: authTag.toString("base64"),
  };
}

/**
 * Encrypt a plaintext dump with an externally supplied key.
 *
 * AES-256-GCM provides both confidentiality and integrity: a wrong key or a
 * modified ciphertext fails authentication instead of producing garbage that
 * might be restored over a live database.
 */
export function encryptBackupDump(
  dump: Buffer,
  key: string
): { data: Buffer; encryption: BackupEncryption } {
  const salt = randomBytes(SALT_BYTES);
  const iv = randomBytes(IV_BYTES);
  const derivedKey = deriveEncryptionKey(key, salt);
  const cipher = createCipheriv("aes-256-gcm", derivedKey, iv);
  const data = Buffer.concat([cipher.update(dump), cipher.final()]);
  const authTag = cipher.getAuthTag();

  return {
    data,
    encryption: {
      algorithm: "aes-256-gcm",
      kdf: "scrypt",
      salt: salt.toString("base64"),
      iv: iv.toString("base64"),
      authTag: authTag.toString("base64"),
    },
  };
}

/** Decrypt an encrypted dump using the same external key that created it. */
export function decryptBackupDump(
  encrypted: Buffer,
  encryption: BackupEncryption,
  key: string
): Buffer {
  const metadata = parseEncryptionMetadata(encryption);
  const salt = Buffer.from(metadata.salt, "base64");
  const iv = Buffer.from(metadata.iv, "base64");
  const authTag = Buffer.from(metadata.authTag, "base64");
  const derivedKey = deriveEncryptionKey(key, salt);

  try {
    const decipher = createDecipheriv("aes-256-gcm", derivedKey, iv);
    decipher.setAuthTag(authTag);
    return Buffer.concat([decipher.update(encrypted), decipher.final()]);
  } catch {
    throw new Error("failed to decrypt backup: wrong encryption key or corrupted ciphertext");
  }
}

/**
 * Build a manifest for a completed dump.
 *
 * `tables` is sorted by name so two backups of the same database produce
 * byte-identical manifests and a diff between them is meaningful — the same
 * determinism argument the reconciliation report makes.
 */
export function buildManifest(input: {
  createdAt: Date;
  database: string;
  format: "custom" | "plain";
  /** Plaintext dump bytes; the checksum and size always describe these bytes. */
  dump: Buffer;
  tables: TableCount[];
  encryption?: BackupEncryption;
}): BackupManifest {
  const manifest: BackupManifest = {
    manifestVersion: MANIFEST_VERSION,
    createdAt: input.createdAt.toISOString(),
    database: input.database,
    format: input.format,
    sha256: sha256(input.dump),
    bytes: input.dump.length,
    tables: [...input.tables]
      .sort((a, b) => (a.table < b.table ? -1 : a.table > b.table ? 1 : 0))
      .map((t) => ({ table: t.table, rows: t.rows })),
  };
  if (input.encryption) {
    manifest.encryption = parseEncryptionMetadata(input.encryption);
  }
  return manifest;
}

/** The outcome of opening a backup, including its plaintext dump when valid. */
export interface BackupVerification extends ValidationResult {
  /** Decrypted (or unencrypted) dump bytes, present only when verification passed. */
  dump?: Buffer;
}

/**
 * Verify a stored dump file against its manifest.
 *
 * For an encrypted backup the stored bytes are decrypted first with the
 * externally supplied key, then the plaintext is checked against the recorded
 * size and SHA-256. A missing or wrong key is reported as its own failure so an
 * operator can distinguish a key problem from a corrupt backup.
 */
export function verifyBackup(
  manifest: BackupManifest,
  stored: Buffer,
  key?: string
): BackupVerification {
  const failures: ValidationFailure[] = [];

  if (manifest.manifestVersion !== MANIFEST_VERSION) {
    failures.push({
      check: "manifest_version",
      detail: `manifest version ${manifest.manifestVersion} is not supported (expected ${MANIFEST_VERSION})`,
    });
  }

  let dump = stored;
  if (manifest.encryption) {
    if (typeof key !== "string" || key.trim().length === 0) {
      failures.push({
        check: "encryption_key",
        detail: `backup is encrypted but no decryption key was supplied (set ${BACKUP_ENCRYPTION_KEY_ENV})`,
      });
      return { ok: false, failures };
    }
    try {
      dump = decryptBackupDump(stored, manifest.encryption, key);
    } catch (err) {
      failures.push({
        check: "decryption",
        detail: err instanceof Error ? err.message : String(err),
      });
      return { ok: false, failures };
    }
  }

  if (dump.length !== manifest.bytes) {
    failures.push({
      check: "size",
      detail: `dump is ${dump.length} bytes but the manifest records ${manifest.bytes} (truncated or wrong file)`,
    });
  }

  const actual = sha256(dump);
  if (actual !== manifest.sha256) {
    failures.push({
      check: "checksum",
      detail: `dump sha256 ${actual} does not match manifest ${manifest.sha256}`,
    });
  }

  if (failures.length > 0) return { ok: false, failures };
  return { ok: true, failures, dump };
}

/**
 * Verify a dump file against its manifest.
 *
 * Kept as the validation-only entry point; callers that need the verified
 * plaintext (the restore script) use {@link verifyBackup}.
 */
export function verifyManifest(
  manifest: BackupManifest,
  dump: Buffer,
  key?: string
): ValidationResult {
  const { ok, failures } = verifyBackup(manifest, dump, key);
  return { ok, failures };
}

/**
 * Compare the counts recorded at backup time against the counts read back after
 * a restore.
 *
 * Every table in the manifest must be present after the restore with the same
 * count. A table that is missing entirely is reported as `missing_table` rather
 * than a count of zero, because "the restore dropped this table" and "the table
 * was empty" are different problems. Extra tables in the restored database are
 * ignored: a restore into a database that already had migrations applied will
 * legitimately have more tables than the dump contained.
 */
export function validateRestore(
  manifest: BackupManifest,
  restored: TableCount[]
): ValidationResult {
  const failures: ValidationFailure[] = [];
  const restoredByTable = new Map(restored.map((t) => [t.table, t.rows]));

  for (const expected of manifest.tables) {
    if (!restoredByTable.has(expected.table)) {
      failures.push({
        check: "missing_table",
        detail: `table "${expected.table}" is absent after restore (expected ${expected.rows} rows)`,
      });
      continue;
    }

    const actual = restoredByTable.get(expected.table)!;
    if (actual !== expected.rows) {
      failures.push({
        check: "row_count",
        detail: `table "${expected.table}" has ${actual} rows after restore but the backup recorded ${expected.rows}`,
      });
    }
  }

  return { ok: failures.length === 0, failures };
}

/**
 * Parse a manifest from JSON, rejecting anything that is not a manifest we can
 * act on. A malformed manifest must fail loudly: silently treating it as empty
 * would make every restore "valid".
 */
export function parseManifest(json: string): BackupManifest {
  let parsed: unknown;
  try {
    parsed = JSON.parse(json);
  } catch (err) {
    throw new Error(`manifest is not valid JSON: ${(err as Error).message}`);
  }

  if (typeof parsed !== "object" || parsed === null) {
    throw new Error("manifest must be a JSON object");
  }

  const m = parsed as Record<string, unknown>;
  const required = ["manifestVersion", "createdAt", "database", "format", "sha256", "bytes", "tables"];
  for (const key of required) {
    if (!(key in m)) throw new Error(`manifest is missing required field "${key}"`);
  }

  if (typeof m.manifestVersion !== "number" || !Number.isInteger(m.manifestVersion)) {
    throw new Error("manifest manifestVersion must be an integer");
  }
  if (m.manifestVersion !== MANIFEST_VERSION) {
    throw new Error(
      `manifest version ${m.manifestVersion} is not supported (expected ${MANIFEST_VERSION})`
    );
  }
  if (typeof m.createdAt !== "string" || Number.isNaN(Date.parse(m.createdAt))) {
    throw new Error("manifest createdAt must be a valid ISO-8601 timestamp");
  }
  if (typeof m.database !== "string" || m.database.length === 0) {
    throw new Error("manifest database must be a non-empty string");
  }
  if (m.format !== "custom" && m.format !== "plain") {
    throw new Error(`manifest format must be "custom" or "plain", got ${JSON.stringify(m.format)}`);
  }
  if (typeof m.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(m.sha256)) {
    throw new Error("manifest sha256 must be a 64-character hex string");
  }
  if (typeof m.bytes !== "number" || !Number.isInteger(m.bytes) || m.bytes < 0) {
    throw new Error("manifest bytes must be a non-negative integer");
  }
  if (!Array.isArray(m.tables)) {
    throw new Error("manifest tables must be an array");
  }

  const tables: TableCount[] = m.tables.map((entry, i) => {
    if (typeof entry !== "object" || entry === null) {
      throw new Error(`manifest tables[${i}] must be an object`);
    }
    const t = entry as Record<string, unknown>;
    if (typeof t.table !== "string" || t.table.length === 0) {
      throw new Error(`manifest tables[${i}].table must be a non-empty string`);
    }
    if (typeof t.rows !== "number" || !Number.isInteger(t.rows) || t.rows < 0) {
      throw new Error(`manifest tables[${i}].rows must be a non-negative integer`);
    }
    return { table: t.table, rows: t.rows };
  });
  const names = new Set<string>();
  for (const table of tables) {
    if (names.has(table.table)) {
      throw new Error(`manifest contains duplicate table "${table.table}"`);
    }
    names.add(table.table);
  }
  tables.sort((a, b) => (a.table < b.table ? -1 : a.table > b.table ? 1 : 0));

  const manifest: BackupManifest = {
    manifestVersion: Number(m.manifestVersion),
    createdAt: String(m.createdAt),
    database: String(m.database),
    format: m.format,
    sha256: m.sha256,
    bytes: m.bytes,
    tables,
  };
  if (m.encryption !== undefined) {
    manifest.encryption = parseEncryptionMetadata(m.encryption);
  }
  return manifest;
}
