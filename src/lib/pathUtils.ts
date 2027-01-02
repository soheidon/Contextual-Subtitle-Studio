export type FinalOutputDest = "both" | "work_dir" | "source_dir";
export type OutputDestTarget = "work_dir" | "source_dir";
export type TempFileCleanup = "keep" | "after_transcribe" | "after_export";

export function isOutputDestSelected(
  dest: FinalOutputDest,
  target: OutputDestTarget,
): boolean {
  return dest === "both" || dest === target;
}

export function toggleOutputDest(
  current: FinalOutputDest,
  target: OutputDestTarget,
): FinalOutputDest {
  const hasWork = isOutputDestSelected(current, "work_dir");
  const hasSource = isOutputDestSelected(current, "source_dir");
  const nextWork = target === "work_dir" ? !hasWork : hasWork;
  const nextSource = target === "source_dir" ? !hasSource : hasSource;
  // Always keep at least one destination active.
  if (!nextWork && !nextSource) return current;
  if (nextWork && nextSource) return "both";
  return nextWork ? "work_dir" : "source_dir";
}

export function isUncPath(path: string): boolean {
  const trimmed = path.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (lower.startsWith("\\\\?\\unc\\") || lower.startsWith("//?/unc/")) {
    return true;
  }
  return (
    (trimmed.startsWith("\\\\") && !trimmed.startsWith("\\\\?\\")) ||
    (trimmed.startsWith("//") && !trimmed.startsWith("//?/"))
  );
}

export function getParentDir(filePath: string): string {
  const trimmed = filePath.trim();
  const idx = Math.max(trimmed.lastIndexOf("\\"), trimmed.lastIndexOf("/"));
  if (idx <= 0) return "";
  return trimmed.slice(0, idx);
}

export function joinDirPath(dir: string, name: string): string {
  const trimmed = dir.replace(/[\\/]+$/, "");
  const sep = trimmed.includes("\\") || /^[a-zA-Z]:/.test(trimmed) ? "\\" : "/";
  return `${trimmed}${sep}${name}`;
}

export function normalizeDirKey(dir: string): string {
  return dir.trim().replace(/[\\/]+$/, "").replace(/\//g, "\\").toLowerCase();
}

export function resolveFinalOutputDirs(
  dest: FinalOutputDest,
  sourceAudioPath: string,
  workDir: string | null | undefined,
): string[] {
  const sourceDir = getParentDir(sourceAudioPath);
  const trimmedWorkDir = (workDir ?? "").trim();
  const workOutDir = trimmedWorkDir ? joinDirPath(trimmedWorkDir, "output") : "";

  const candidates: string[] = [];
  if (dest === "both") {
    if (workOutDir) candidates.push(workOutDir);
    if (sourceDir) candidates.push(sourceDir);
  } else if (dest === "work_dir") {
    if (workOutDir) candidates.push(workOutDir);
  } else if (dest === "source_dir") {
    if (sourceDir) candidates.push(sourceDir);
  }

  const seen = new Set<string>();
  const unique: string[] = [];
  for (const dir of candidates) {
    const key = normalizeDirKey(dir);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    unique.push(dir);
  }
  return unique;
}

export function resolveHandoffOutputDirs(
  dest: FinalOutputDest,
  bundleOutDir: string,
  videoFolderPath: string | null | undefined,
): string[] {
  const trimmedBundleOut = bundleOutDir.trim();
  const trimmedVideoDir = (videoFolderPath ?? "").trim();

  const candidates: string[] = [];
  if (dest === "both") {
    if (trimmedBundleOut) candidates.push(trimmedBundleOut);
    if (trimmedVideoDir) candidates.push(trimmedVideoDir);
  } else if (dest === "work_dir") {
    if (trimmedBundleOut) candidates.push(trimmedBundleOut);
  } else if (dest === "source_dir") {
    if (trimmedVideoDir) candidates.push(trimmedVideoDir);
  }

  const seen = new Set<string>();
  const unique: string[] = [];
  for (const dir of candidates) {
    const key = normalizeDirKey(dir);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    unique.push(dir);
  }
  return unique;
}
