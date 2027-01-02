import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, "..");
const manifestPath = path.join(repoRoot, "src-tauri", "Cargo.toml");
const targetRoot = path.join(repoRoot, "src-tauri", "target");
const binariesDir = path.join(repoRoot, "src-tauri", "binaries");

function parseArgs(argv) {
  let debug = false;
  let ifMissing = false;
  let dryRun = false;
  let skipBuild = false;
  let target = null;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--debug") {
      debug = true;
    } else if (arg === "--if-missing") {
      ifMissing = true;
    } else if (arg === "--dry-run") {
      dryRun = true;
    } else if (arg === "--skip-build") {
      skipBuild = true;
    } else if (arg === "--target") {
      const next = argv[i + 1];
      if (!next || next.startsWith("--")) {
        throw new Error("--target にはターゲットトリプルを指定してください。");
      }
      target = next.trim();
      i += 1;
    } else if (arg.startsWith("--target=")) {
      target = arg.slice("--target=".length).trim();
    } else {
      throw new Error(`不明な引数: ${arg}`);
    }
  }

  return { debug, ifMissing, dryRun, skipBuild, target };
}

function getHostTargetTriple() {
  const out = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const match = out.match(/^host:\s*(\S+)\s*$/m);
  if (!match) {
    throw new Error("`rustc -vV` からホストターゲットトリプルを取得できませんでした。");
  }
  return match[1];
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const envTarget = (process.env.TAURI_ENV_TARGET_TRIPLE ?? "").trim();
  const hostTriple = getHostTargetTriple();
  const targetTriple = opts.target || envTarget || hostTriple;
  const explicitTarget = Boolean(opts.target || envTarget) || targetTriple !== hostTriple;
  const profile = opts.debug ? "debug" : "release";
  const isWindowsTarget = targetTriple.toLowerCase().includes("windows");
  const ext = isWindowsTarget ? ".exe" : "";
  const binName = `css-cli${ext}`;
  const destPath = path.join(binariesDir, `css-cli-${targetTriple}${ext}`);

  const srcPath = explicitTarget
    ? path.join(targetRoot, targetTriple, profile, binName)
    : path.join(targetRoot, profile, binName);

  const cargoArgs = ["build", "--manifest-path", manifestPath, "--bin", "css-cli"];
  if (!opts.debug) {
    cargoArgs.push("--release");
  }
  if (explicitTarget) {
    cargoArgs.push("--target", targetTriple);
  }

  if (opts.dryRun) {
    console.log(
      JSON.stringify(
        {
          hostTriple,
          targetTriple,
          explicitTarget,
          profile,
          cargoArgs,
          srcPath,
          destPath,
          ifMissing: opts.ifMissing,
          skipBuild: opts.skipBuild,
        },
        null,
        2,
      ),
    );
    return;
  }

  if (opts.ifMissing && fs.existsSync(destPath)) {
    console.log(`[sidecar] 既存のためスキップ: ${destPath}`);
    return;
  }

  if (!opts.skipBuild) {
    // tauri_build::build() validates bundle.externalBin paths even when building `--bin css-cli`.
    // Create a temporary placeholder only if missing so a clean checkout can bootstrap cleanly.
    const createdPlaceholder = !fs.existsSync(destPath);
    if (createdPlaceholder) {
      fs.mkdirSync(binariesDir, { recursive: true });
      fs.writeFileSync(destPath, "");
    }
    try {
      console.log(`[sidecar] ビルド実行: cargo ${cargoArgs.join(" ")}`);
      execFileSync("cargo", cargoArgs, { stdio: "inherit", cwd: repoRoot });
    } catch (err) {
      if (createdPlaceholder && fs.existsSync(destPath)) {
        fs.unlinkSync(destPath);
      }
      throw err;
    }
  }

  if (!fs.existsSync(srcPath)) {
    throw new Error(
      `期待するターゲット成果物が見つかりません: ${srcPath}（ホスト成果物へのフォールバックは行いません）`,
    );
  }

  fs.mkdirSync(binariesDir, { recursive: true });
  fs.copyFileSync(srcPath, destPath);
  if (!isWindowsTarget) {
    fs.chmodSync(destPath, 0o755);
  }
  console.log(`[sidecar] 配置完了: ${srcPath} -> ${destPath}`);
}

main();
