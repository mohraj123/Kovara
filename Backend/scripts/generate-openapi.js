/* Build-time OpenAPI artifact generation. Backend/openapi.yaml is the reviewed
 * source contract; this checks it against the mounted routers and copies it
 * beside compiled JS so deployments can serve the exact spec for their build
 * without depending on the repository layout.
 *
 * `--check` runs the validation only. */
const fs = require("node:fs");
const path = require("node:path");

const root = path.resolve(__dirname, "..");

/** Documented path prefixes that no router mounts. */
function findDrift(spec, appSource) {
  const documented = new Set(
    [...spec.matchAll(/^ {2}\/([A-Za-z0-9_-]+)[^\n]*:\s*$/gm)].map((match) => match[1])
  );
  return [...documented].filter(
    (segment) => !new RegExp(`["'\`]/${segment}["'\`]`).test(appSource)
  );
}

function main() {
  const spec = fs.readFileSync(path.join(root, "openapi.yaml"), "utf8");
  if (!/^openapi:\s*["']?3\./m.test(spec) || !/^paths:\s*$/m.test(spec) || !/^components:\s*$/m.test(spec)) {
    throw new Error("openapi.yaml must declare an OpenAPI 3.x document with paths and components");
  }
  const appSource = fs.readFileSync(path.join(root, "src", "api", "index.ts"), "utf8");
  const drift = findDrift(spec, appSource);
  if (drift.length > 0) {
    throw new Error(`openapi.yaml documents routes the API does not mount: /${drift.join(", /")}`);
  }
  if (process.argv.includes("--check")) return;

  const outputDir = path.join(root, "dist");
  fs.mkdirSync(outputDir, { recursive: true });
  fs.writeFileSync(path.join(outputDir, "openapi.yaml"), spec);
  console.log("Generated dist/openapi.yaml from openapi.yaml");
}

module.exports = { findDrift };

if (require.main === module) main();
