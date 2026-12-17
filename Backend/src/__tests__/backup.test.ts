/**
 * Backup/restore validation (#681).
 *
 * The scripts in `Backend/scripts/` shell out to `pg_dump`/`pg_restore`, which
 * no test environment has. The decisions that make a backup trustworthy —
 * checksum verification and post-restore row-count comparison — live in
 * `src/backup/backup.ts` and are tested here directly, matching the repo's
 * convention of mocking the database layer rather than requiring a live
 * PostgreSQL instance.
 */

import {
  BackupManifest,
  MANIFEST_VERSION,
  buildManifest,
  decryptBackupDump,
  encryptBackupDump,
  parseEncryptionMetadata,
  parseManifest,
  sha256,
  validateRestore,
  verifyBackup,
  verifyManifest,
} from "../backup/backup";

const DUMP = Buffer.from("-- fake pg_dump output\nCREATE TABLE posts (id bigint);\n");

function manifest(overrides: Partial<BackupManifest> = {}): BackupManifest {
  return {
    manifestVersion: MANIFEST_VERSION,
    createdAt: "2026-01-01T00:00:00.000Z",
    database: "Kovara",
    format: "custom",
    sha256: sha256(DUMP),
    bytes: DUMP.length,
    tables: [
      { table: "posts", rows: 3 },
      { table: "profiles", rows: 2 },
    ],
    ...overrides,
  };
}

describe("buildManifest", () => {
  it("records the checksum, size and database of the dump", () => {
    const built = buildManifest({
      createdAt: new Date("2026-01-01T00:00:00.000Z"),
      database: "Kovara",
      format: "custom",
      dump: DUMP,
      tables: [{ table: "posts", rows: 3 }],
    });

    expect(built.sha256).toBe(sha256(DUMP));
    expect(built.bytes).toBe(DUMP.length);
    expect(built.database).toBe("Kovara");
    expect(built.createdAt).toBe("2026-01-01T00:00:00.000Z");
    expect(built.manifestVersion).toBe(MANIFEST_VERSION);
  });

  it("sorts tables by name so two backups of the same data are byte-identical", () => {
    const built = buildManifest({
      createdAt: new Date("2026-01-01T00:00:00.000Z"),
      database: "Kovara",
      format: "custom",
      dump: DUMP,
      tables: [
        { table: "tips", rows: 1 },
        { table: "posts", rows: 3 },
        { table: "likes", rows: 2 },
      ],
    });

    expect(built.tables.map((t) => t.table)).toEqual(["likes", "posts", "tips"]);
  });
});

describe("verifyManifest", () => {
  it("accepts a dump that matches its manifest", () => {
    expect(verifyManifest(manifest(), DUMP)).toEqual({ ok: true, failures: [] });
  });

  it("rejects a dump whose contents changed", () => {
    const tampered = Buffer.from(DUMP.toString("utf8").replace("posts", "posts_evil"));
    const result = verifyManifest(manifest(), tampered);

    expect(result.ok).toBe(false);
    expect(result.failures.map((f) => f.check)).toContain("checksum");
  });

  it("reports a truncated dump as a size failure, not just a checksum failure", () => {
    const truncated = DUMP.subarray(0, 5);
    const result = verifyManifest(manifest(), truncated);

    expect(result.ok).toBe(false);
    expect(result.failures.map((f) => f.check)).toContain("size");
  });

  it("rejects a manifest written by an unsupported version", () => {
    const result = verifyManifest(manifest({ manifestVersion: 999 }), DUMP);

    expect(result.ok).toBe(false);
    expect(result.failures.map((f) => f.check)).toContain("manifest_version");
  });
});

describe("backup encryption", () => {
  const KEY = "test-backup-encryption-key";
  const OTHER_KEY = "different-backup-encryption-key";

  function encryptedBackup(key = KEY) {
    const { data, encryption } = encryptBackupDump(DUMP, key);
    const built = buildManifest({
      createdAt: new Date("2026-01-01T00:00:00.000Z"),
      database: "Kovara",
      format: "custom",
      dump: DUMP,
      tables: [
        { table: "posts", rows: 3 },
        { table: "profiles", rows: 2 },
      ],
      encryption,
    });
    return { data, encryption, manifest: built };
  }

  it("encrypts and decrypts a dump with the same external key", () => {
    const { data, encryption } = encryptBackupDump(DUMP, KEY);

    expect(data.equals(DUMP)).toBe(false);
    expect(encryption).toMatchObject({ algorithm: "aes-256-gcm", kdf: "scrypt" });
    expect(decryptBackupDump(data, encryption, KEY).equals(DUMP)).toBe(true);
  });

  it("supports explicitly labelled hex: and base64: keys", () => {
    const raw = Buffer.alloc(32, 7);
    const hexKey = `hex:${raw.toString("hex")}`;
    const base64Key = `base64:${raw.toString("base64")}`;

    const fromHex = encryptBackupDump(DUMP, hexKey);
    const fromBase64 = encryptBackupDump(DUMP, base64Key);

    expect(decryptBackupDump(fromHex.data, fromHex.encryption, hexKey).equals(DUMP)).toBe(true);
    expect(decryptBackupDump(fromBase64.data, fromBase64.encryption, base64Key).equals(DUMP)).toBe(true);
  });

  it("rejects decryption with a different key", () => {
    const { data, encryption } = encryptBackupDump(DUMP, KEY);

    expect(() => decryptBackupDump(data, encryption, OTHER_KEY)).toThrow(/decrypt/i);
  });

  it("rejects a tampered ciphertext or authentication tag", () => {
    const { data, encryption } = encryptBackupDump(DUMP, KEY);
    const tampered = Buffer.from(data);
    tampered[0] ^= 0xff;

    expect(() => decryptBackupDump(tampered, encryption, KEY)).toThrow(/corrupted|decrypt/i);
    expect(() =>
      decryptBackupDump(data, { ...encryption, authTag: Buffer.alloc(16).toString("base64") }, KEY)
    ).toThrow(/corrupted|decrypt/i);
  });

  it("records encryption metadata in the manifest and verifies with the key", () => {
    const { data, manifest: encrypted } = encryptedBackup();

    expect(encrypted.encryption).toMatchObject({ algorithm: "aes-256-gcm", kdf: "scrypt" });
    expect(encrypted.sha256).toBe(sha256(DUMP));
    expect(encrypted.bytes).toBe(DUMP.length);

    const result = verifyBackup(encrypted, data, KEY);
    expect(result.ok).toBe(true);
    expect(result.dump?.equals(DUMP)).toBe(true);
    expect(verifyManifest(encrypted, data, KEY)).toEqual({ ok: true, failures: [] });
  });

  it("reports a missing decryption key instead of a corrupt backup", () => {
    const { data, manifest: encrypted } = encryptedBackup();

    const result = verifyBackup(encrypted, data);

    expect(result.ok).toBe(false);
    expect(result.failures.map((f) => f.check)).toEqual(["encryption_key"]);
    expect(result.failures[0].detail).toContain("BACKUP_ENCRYPTION_KEY");
    expect(result.dump).toBeUndefined();
  });

  it("reports a wrong key as a decryption failure", () => {
    const { data, manifest: encrypted } = encryptedBackup();

    const result = verifyBackup(encrypted, data, OTHER_KEY);

    expect(result.ok).toBe(false);
    expect(result.failures.map((f) => f.check)).toEqual(["decryption"]);
    expect(result.dump).toBeUndefined();
  });

  it("does not verify a tampered encrypted dump even with the right key", () => {
    const { data, manifest: encrypted } = encryptedBackup();
    const tampered = Buffer.from(data);
    tampered[tampered.length - 1] ^= 0xff;

    const result = verifyBackup(encrypted, tampered, KEY);

    expect(result.ok).toBe(false);
    expect(result.failures.map((f) => f.check)).toContain("decryption");
  });

  it("round-trips encryption metadata through parseManifest", () => {
    const { manifest: encrypted } = encryptedBackup();

    const parsed = parseManifest(JSON.stringify(encrypted));

    expect(parsed).toEqual(encrypted);
    expect(parsed.encryption).toEqual(encrypted.encryption);
  });

  it("rejects malformed encryption metadata", () => {
    expect(() => parseEncryptionMetadata(null)).toThrow(/object/);
    expect(() =>
      parseEncryptionMetadata({ algorithm: "aes-128-cbc", kdf: "scrypt" })
    ).toThrow(/algorithm/);
    expect(() =>
      parseEncryptionMetadata({
        algorithm: "aes-256-gcm",
        kdf: "scrypt",
        salt: "not base64!",
        iv: Buffer.alloc(12).toString("base64"),
        authTag: Buffer.alloc(16).toString("base64"),
      })
    ).toThrow(/salt/);
    expect(() =>
      parseEncryptionMetadata({
        algorithm: "aes-256-gcm",
        kdf: "argon2",
        salt: Buffer.alloc(16).toString("base64"),
        iv: Buffer.alloc(12).toString("base64"),
        authTag: Buffer.alloc(16).toString("base64"),
      })
    ).toThrow(/kdf/);
  });
});

describe("validateRestore", () => {
  it("passes when every recorded table is present with the same count", () => {
    const result = validateRestore(manifest(), [
      { table: "posts", rows: 3 },
      { table: "profiles", rows: 2 },
    ]);

    expect(result).toEqual({ ok: true, failures: [] });
  });

  it("fails when a table is missing after the restore", () => {
    const result = validateRestore(manifest(), [{ table: "posts", rows: 3 }]);

    expect(result.ok).toBe(false);
    expect(result.failures).toEqual([
      expect.objectContaining({ check: "missing_table" }),
    ]);
    expect(result.failures[0].detail).toContain("profiles");
  });

  it("fails when a table's row count differs after the restore", () => {
    const result = validateRestore(manifest(), [
      { table: "posts", rows: 2 },
      { table: "profiles", rows: 2 },
    ]);

    expect(result.ok).toBe(false);
    expect(result.failures).toEqual([
      expect.objectContaining({ check: "row_count" }),
    ]);
    expect(result.failures[0].detail).toContain("posts");
  });

  it("ignores extra tables the restored database has beyond the backup", () => {
    const result = validateRestore(manifest(), [
      { table: "posts", rows: 3 },
      { table: "profiles", rows: 2 },
      { table: "reconciliation_runs", rows: 10 },
    ]);

    expect(result.ok).toBe(true);
  });
});

describe("parseManifest", () => {
  it("round-trips a manifest through JSON", () => {
    const original = manifest();
    expect(parseManifest(JSON.stringify(original))).toEqual(original);
  });

  it("rejects invalid JSON", () => {
    expect(() => parseManifest("{not json")).toThrow(/not valid JSON/);
  });

  it("rejects a manifest missing required fields", () => {
    expect(() => parseManifest(JSON.stringify({ manifestVersion: 1 }))).toThrow(
      /missing required field "createdAt"/
    );
  });

  it("rejects a malformed checksum", () => {
    expect(() => parseManifest(JSON.stringify(manifest({ sha256: "nope" })))).toThrow(
      /sha256/
    );
  });

  it("rejects an unknown format", () => {
    expect(() =>
      parseManifest(JSON.stringify({ ...manifest(), format: "tar" }))
    ).toThrow(/format/);
  });

  it("rejects a table entry with a non-integer row count", () => {
    expect(() =>
      parseManifest(JSON.stringify({ ...manifest(), tables: [{ table: "posts", rows: 1.5 }] }))
    ).toThrow(/rows/);
  });

  it("rejects unsupported manifest versions", () => {
    expect(() =>
      parseManifest(JSON.stringify(manifest({ manifestVersion: 999 })))
    ).toThrow(/not supported/);
  });

  it("rejects duplicate table entries", () => {
    expect(() =>
      parseManifest(JSON.stringify(manifest({
        tables: [{ table: "posts", rows: 3 }, { table: "posts", rows: 4 }],
      })))
    ).toThrow(/duplicate table/);
  });

  it("rejects invalid timestamps and empty database names", () => {
    expect(() =>
      parseManifest(JSON.stringify(manifest({ createdAt: "not-a-date" })))
    ).toThrow(/createdAt/);
    expect(() =>
      parseManifest(JSON.stringify(manifest({ database: "" })))
    ).toThrow(/database/);
  });
});

describe("incomplete restore diagnostics", () => {
  const { validateRestore: check } = require("../backup/backup");

  it("names the missing table and the short one", () => {
    const manifest = {
      tables: [
        { table: "posts", rows: 3 },
        { table: "likes", rows: 2 },
      ],
    };
    const result = check(manifest, [{ table: "posts", rows: 1 }]);
    expect(result.ok).toBe(false);
    expect(result.failures.map((f: { check: string }) => f.check)).toEqual([
      "row_count",
      "missing_table",
    ]);
    expect(result.failures[1].detail).toContain("likes");
  });
});
