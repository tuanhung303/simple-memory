"use strict";

const fs = require("node:fs");
const path = require("node:path");

// pnpm keeps the real files of a package under `node_modules/.pnpm`, or in a global install
// under its store: `.../pnpm/store/...`, or at a custom PNPM_HOME or store-dir
// `<any>/v<N>/links/...` (for example `$PNPM_HOME/store/v11/links` or `.pnpm-store/v11/links`).
function isPnpmPath(resolved) {
  const segments = resolved.split(path.sep);
  if (segments.includes(".pnpm")) {
    return true;
  }
  return segments.some(
    (segment, i) =>
      (segment === "pnpm" && segments[i + 1] === "store") ||
      ((segment === "store" || segment === ".pnpm-store") &&
        /^v\d+$/.test(segments[i + 1] || "") &&
        segments[i + 2] === "links")
  );
}

function detectInstallMethod(packageRoot, realpath = fs.realpathSync) {
  let resolved = packageRoot;
  try {
    resolved = realpath(packageRoot);
  } catch {
    resolved = packageRoot;
  }
  return isPnpmPath(resolved) ? "pnpm" : "npm";
}

module.exports = {
  detectInstallMethod,
};
