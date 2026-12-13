// Tauri requires build.frontendDist to exist, but the shell never navigates there: it opens the main window directly at the sidecar URL once serve.py answers (see src-tauri/src/lib.rs).
// app/dist is gitignored, so this recreates the placeholder before tauri dev or tauri build runs.
const fs = require("fs");
const path = require("path");

const distDir = path.join(__dirname, "..", "dist");
const indexPath = path.join(distDir, "index.html");

fs.mkdirSync(distDir, { recursive: true });
if (!fs.existsSync(indexPath)) {
  fs.writeFileSync(
    indexPath,
    "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Lensed</title>\n</head>\n<body>\n<!-- Placeholder only. See app/scripts/ensure-dist.js. -->\n</body>\n</html>\n",
  );
}

// The bundle resources also name app/src-tauri/pyenv-stage (tools/stage_python.py fills it for a release).
// A build without a staged Python gets an empty staging folder and a placeholder notices file, so a development build runs; tools/package.py refuses to release an installer built with the placeholder.
const stage = path.join(__dirname, "..", "src-tauri", "pyenv-stage");
fs.mkdirSync(path.join(stage, "python"), { recursive: true });
const notices = path.join(stage, "THIRD_PARTY_NOTICES.txt");
if (!fs.existsSync(notices)) {
  fs.writeFileSync(notices, "Placeholder: run tools/stage_python.py to write the third party notices of a release build.\n");
}
