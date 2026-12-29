import { useState, useEffect, useRef, useCallback } from "react";
import { Play } from "lucide-react";
import { listen } from "@tauri-apps/api/event";
import { useSrtStore } from "../../stores/useSrtStore";
import { useDictionaryStore } from "../../stores/useDictionaryStore";
import { useLlmStore } from "../../stores/useLlmStore";
import { useTranslationStore } from "../../stores/useTranslationStore";
import { startTranslation, saveSrtFile, getTranslationReadinessForSrt, applyNormalizationRules, loadNormalizationRules } from "../../lib/tauri";
import { buildNormalizationPath } from "../../lib/normalizationSync";
import type { TranslationConfig, TranslationModelTier, TranslationProgress } from "../../types";
import type { ValidationIssue, NormalizationRule, ChangeRecord } from "../../types";
import { useNavigate } from "react-router-dom";

interface FileReadiness {
  srtPath: string;
  fileName: string;
  entryCount: number;
  canTranslate: boolean;
  hasAnalysis: boolean;
  hasTranslationPrompt: boolean;
  hasJpSrt: boolean;
}

interface EpTranslationState {
  running: boolean;
  progress: number;
  currentChunk: number;
  totalChunks: number;
  detail: string;
  issues: ValidationIssue[];
  savedPath: string | null;
  error: string | null;
}

export default function TranslatePanel() {
  const { files, projectBaseDir } = useSrtStore();
  const { characters, glossary } = useDictionaryStore();
  const { active } = useLlmStore();
  const { setRunning, setProgress, setDetail } = useTranslationStore();
  const navigate = useNavigate();

  const [modelTier, setModelTier] = useState<TranslationModelTier>("provider_default");
  const [fileReadinessMap, setFileReadinessMap] = useState<Map<string, FileReadiness>>(new Map());
  const [epStates, setEpStates] = useState<Map<string, EpTranslationState>>(new Map());
  const [batchCurrent, setBatchCurrent] = useState(0);
  const [batchTotal, setBatchTotal] = useState(0);
  const [batchRunning, setBatchRunning] = useState(false);
  const [batchError, setBatchError] = useState<string | null>(null);
  const [normPreviewMap, setNormPreviewMap] = useState<Map<string, { file: ReturnType<typeof useSrtStore.getState>["files"][0]; rules: NormalizationRule[]; changes: ChangeRecord[] } | null>>(new Map());
  const [normApplying, setNormApplying] = useState<Set<string>>(new Set());
  const [normApplied, setNormApplied] = useState<Set<string>>(new Set());

  const [selectedTranslatePaths, setSelectedTranslatePaths] = useState<Set<string>>(new Set());
  const selectionManuallyEditedRef = useRef(false);

  const loadedPathKey = files
    .filter((f) => f.status === "loaded")
    .map((f) => f.path)
    .sort()
    .join("\n");

  const prevLoadedPathKeyRef = useRef(loadedPathKey);
  const prevProjectBaseDirRef = useRef(projectBaseDir);

  const unlistenRef = useRef<(() => void) | null>(null);
  const currentEpRef = useRef<string | null>(null);

  const srtLoaded = files.some(f => f.status === "loaded");

  // Listen for translation-progress events from Rust
  useEffect(() => {
    if (!batchRunning && !Array.from(epStates.values()).some(s => s.running)) {
      if (unlistenRef.current) {
        unlistenRef.current();
        unlistenRef.current = null;
      }
      return;
    }
    (async () => {
      unlistenRef.current = await listen<TranslationProgress>("translation-progress", (event) => {
        const { current_entry_count, total_entry_count, detail } = event.payload;
        const pct = total_entry_count > 0 ? (current_entry_count / total_entry_count) * 100 : 0;
        setProgress(pct, current_entry_count, total_entry_count);
        setDetail(detail);
        const ep = currentEpRef.current;
        if (ep) {
          setEpStates(prev => {
            const next = new Map(prev);
            const s = next.get(ep);
            if (s) {
              next.set(ep, {
                ...s,
                progress: pct,
                currentChunk: current_entry_count,
                totalChunks: total_entry_count,
                detail,
              });
            }
            return next;
          });
        }
      });
    })();
    return () => {
      if (unlistenRef.current) {
        unlistenRef.current();
        unlistenRef.current = null;
      }
    };
  }, [batchRunning, epStates]);

  // Reset manual-edit gate when loaded path set or projectBaseDir changes
  // Uses stable path key (not files array reference) to avoid resetting on store updates
  useEffect(() => {
    if (
      loadedPathKey !== prevLoadedPathKeyRef.current ||
      projectBaseDir !== prevProjectBaseDirRef.current
    ) {
      selectionManuallyEditedRef.current = false;
      prevLoadedPathKeyRef.current = loadedPathKey;
      prevProjectBaseDirRef.current = projectBaseDir;
    }
  }, [loadedPathKey, projectBaseDir]);

  // Scan translation readiness for all loaded files
  useEffect(() => {
    const scan = async () => {
      const loadedFiles = files.filter(f => f.status === "loaded");
      if (loadedFiles.length === 0) {
        setFileReadinessMap(new Map());
        return;
      }
      try {
        const results = await Promise.all(
          loadedFiles.map(f => getTranslationReadinessForSrt(f.path, projectBaseDir ?? undefined))
        );
        const map = new Map<string, FileReadiness>();
        for (let i = 0; i < loadedFiles.length; i++) {
          const r = results[i];
          map.set(r.srt_path, {
            srtPath: r.srt_path,
            fileName: loadedFiles[i].name,
            entryCount: loadedFiles[i].entries.length,
            canTranslate: r.can_translate,
            hasAnalysis: r.has_analysis,
            hasTranslationPrompt: r.has_translation_prompt,
            hasJpSrt: r.has_jp_srt,
          });
        }
        setFileReadinessMap(map);
      } catch {
        // readiness scan is best-effort
      }
    };
    scan();
  }, [files, projectBaseDir]);

  // Auto-select all canTranslate paths when readiness map updates
  useEffect(() => {
    if (selectionManuallyEditedRef.current) return;
    const paths: string[] = [];
    fileReadinessMap.forEach((r) => { if (r.canTranslate) paths.push(r.srtPath); });
    setSelectedTranslatePaths(new Set(paths));
  }, [fileReadinessMap]);

  const refreshReadiness = useCallback(async (srtPath: string, fileName: string) => {
    const updated = await getTranslationReadinessForSrt(srtPath, projectBaseDir ?? undefined);
    setFileReadinessMap(prev => {
      const next = new Map(prev);
      next.set(srtPath, {
        srtPath,
        fileName,
        entryCount: next.get(srtPath)?.entryCount ?? 0,
        canTranslate: updated.can_translate,
        hasAnalysis: updated.has_analysis,
        hasTranslationPrompt: updated.has_translation_prompt,
        hasJpSrt: updated.has_jp_srt,
      });
      return next;
    });
  }, [projectBaseDir]);

  const translateOne = async (srtPath: string) => {
    const file = useSrtStore.getState().files.find(f => f.path === srtPath);
    if (!file) throw new Error("File not found");

    const translationConfig: TranslationConfig = {
      max_chars_per_line: 24,
      max_lines_per_subtitle: 2,
      style: "neutral_subtitle",
      avoid_gendered_speech: true,
      model_tier: modelTier,
    };

    const result = await startTranslation(file.entries, translationConfig, srtPath);

    const highIssues = result.issues.filter(i => i.severity === "high");
    if (highIssues.length > 0) {
      const issueTypes = [...new Set(highIssues.map(i => i.issue_type))].join(", ");
      const details = highIssues.slice(0, 5).map((i, n) => {
        const pos = i.start_time
          ? `[${i.start_time}${i.end_time ? ` --> ${i.end_time}` : ""}]`
          : `[#${n + 1}]`;
        const frag = i.detected_fragment ? ` fragment="${i.detected_fragment}"` : "";
        const text = i.translation || "";
        const preview = text.length > 0 ? ` 訳文="${text.length > 80 ? text.slice(0, 80) + "..." : text}"` : "";
        return `${pos} ${i.message}${frag}${preview}`;
      }).join("\n");
      throw new Error(
        `重大な課題が${highIssues.length}件見つかりました（内訳: ${issueTypes}）。\n${details}`
      );
    }

    useSrtStore.getState().setFileEntries(srtPath, result.entries);

    const jpPath = srtPath.replace(/_en\.srt$/i, "_jp.srt");
    await saveSrtFile(jpPath, result.entries);

    await refreshReadiness(srtPath, file.name);
    return { jpPath, issues: result.issues };
  };

  const handleBatchTranslate = async (paths: string[]) => {
    setBatchRunning(true);
    setBatchTotal(paths.length);
    setBatchError(null);
    setRunning(true);
    setProgress(0, 0, 0);

    for (let i = 0; i < paths.length; i++) {
      setBatchCurrent(i + 1);
      currentEpRef.current = paths[i];
      setEpStates(prev => {
        const next = new Map(prev);
        next.set(paths[i], { running: true, progress: 0, currentChunk: 0, totalChunks: 0, detail: "", issues: [], savedPath: null, error: null });
        return next;
      });

      try {
        const { jpPath, issues } = await translateOne(paths[i]);
        setEpStates(prev => {
          const next = new Map(prev);
          next.set(paths[i], { running: false, progress: 100, currentChunk: 0, totalChunks: 0, detail: "", issues, savedPath: jpPath, error: null });
          return next;
        });
      } catch (e) {
        const errMsg = `Ep ${i + 1}/${paths.length} でエラー: ${String(e)}`;
        setBatchError(errMsg);
        setEpStates(prev => {
          const next = new Map(prev);
          next.set(paths[i], { running: false, progress: 0, currentChunk: 0, totalChunks: 0, detail: "", issues: [], savedPath: null, error: String(e) });
          return next;
        });
        break;
      }
    }
    setBatchRunning(false);
    setBatchCurrent(0);
    setBatchTotal(0);
    setRunning(false);
    currentEpRef.current = null;
  };

  const handlePreviewNormalization = async (srtPath: string) => {
    if (!projectBaseDir) return;
    const normPath = buildNormalizationPath(projectBaseDir);
    setNormApplying(prev => { const n = new Set(prev); n.add(srtPath); return n; });
    try {
      const rules = await loadNormalizationRules(normPath);
      if (rules.length === 0) {
        setNormPreviewMap(prev => { const n = new Map(prev); n.set(srtPath, null); return n; });
        return;
      }
      const file = useSrtStore.getState().files.find(f => f.path === srtPath);
      if (!file) return;
      const { changes } = await applyNormalizationRules(file.entries, rules);
      setNormPreviewMap(prev => { const n = new Map(prev); n.set(srtPath, { file, rules, changes }); return n; });
    } catch (e) {
      console.error("Normalization preview error:", e);
      setNormPreviewMap(prev => { const n = new Map(prev); n.set(srtPath, null); return n; });
    } finally {
      setNormApplying(prev => { const n = new Set(prev); n.delete(srtPath); return n; });
    }
  };

  const handleApplyNormalization = async (srtPath: string) => {
    const preview = normPreviewMap.get(srtPath);
    if (!preview || !projectBaseDir) return;
    try {
      const jpPath = srtPath.replace(/_en\.srt$/i, "_jp.srt");
      const store = useSrtStore.getState();
      const { entries } = await applyNormalizationRules(preview.file.entries, preview.rules);
      await saveSrtFile(jpPath, entries);
      store.setFileEntries(srtPath, entries);
      setNormApplied(prev => { const n = new Set(prev); n.add(srtPath); return n; });
      setNormPreviewMap(prev => { const n = new Map(prev); n.delete(srtPath); return n; });
    } catch (e) {
      console.error("Normalization apply error:", e);
    }
  };

  const sortedReadiness = Array.from(fileReadinessMap.values());

  const currentEpName = currentEpRef.current
    ? fileReadinessMap.get(currentEpRef.current)?.fileName ?? currentEpRef.current
    : "";

  // Compute batch progress with actual per-episode progress
  let batchProgressPct = 0;
  if (batchTotal > 0 && currentEpRef.current) {
    const ep = epStates.get(currentEpRef.current);
    const epPct = ep?.progress ?? 0;
    batchProgressPct = ((batchCurrent - 1) + epPct / 100) / batchTotal * 100;
  }

  return (
    <div>
      <div className="card" style={{ maxWidth: 700 }}>
        <h2 className="card-title">翻訳</h2>

        {!srtLoaded ? (
          <p style={{ color: "var(--text-secondary)" }}>
            先にSRTタブでSRTファイルを読み込んでください。
          </p>
        ) : !active.has_key ? (
          <div>
            <p style={{ color: "var(--text-secondary)", marginBottom: 12 }}>
              LLMが未設定です。設定画面で環境変数名とAPIキーを保存してください。
            </p>
            {active.name && (
              <p style={{ color: "var(--warning)", fontSize: 12 }}>
                環境変数 <code>{active.name}</code> は選択されていますが値が未設定です。
              </p>
            )}
            <button className="btn btn-primary mt-8" onClick={() => navigate("/settings")}>
              設定を開く
            </button>
          </div>
        ) : (
          <>
            {/* Header */}
            <div style={{ marginBottom: 16 }}>
              <div className="flex items-center justify-between mb-8">
                <span style={{ fontSize: 13, color: "var(--text-secondary)" }}>
                  {files.filter(f => f.status === "loaded").length}ファイル読み込み済み
                </span>
                <span style={{ fontSize: 13, color: "var(--text-secondary)" }}>
                  キャラクター: {characters.length} | 用語: {glossary.length}
                </span>
              </div>

              {/* Model selector */}
              {!batchRunning && (
                <label
                  style={{
                    display: "grid",
                    gridTemplateColumns: "120px minmax(0, 1fr)",
                    gap: 12,
                    alignItems: "center",
                    marginBottom: 14,
                  }}
                >
                  <span style={{ fontSize: 13, color: "var(--text-secondary)" }}>
                    翻訳モデル
                  </span>
                  <select
                    className="form-input"
                    value={modelTier}
                    onChange={(e) => setModelTier(e.target.value as TranslationModelTier)}
                  >
                    <option value="provider_default">設定画面の既定</option>
                    <option value="pro">Pro相当</option>
                    <option value="flash">Flash相当</option>
                  </select>
                </label>
              )}

              {/* Selection controls */}
              {sortedReadiness.length > 0 && (
                <div style={{ display: "flex", gap: 8, marginBottom: 14, alignItems: "center", flexWrap: "wrap" }}>
                  <button
                    className="btn btn-sm"
                    style={{ fontSize: 12 }}
                    disabled={batchRunning || Array.from(epStates.values()).some(s => s.running)}
                    onClick={() => {
                      selectionManuallyEditedRef.current = true;
                      const paths: string[] = [];
                      sortedReadiness.forEach(r => { if (r.canTranslate) paths.push(r.srtPath); });
                      setSelectedTranslatePaths(new Set(paths));
                    }}
                  >
                    すべて選択
                  </button>
                  <button
                    className="btn btn-sm"
                    style={{ fontSize: 12 }}
                    disabled={batchRunning || Array.from(epStates.values()).some(s => s.running)}
                    onClick={() => {
                      selectionManuallyEditedRef.current = true;
                      setSelectedTranslatePaths(new Set());
                    }}
                  >
                    選択解除
                  </button>
                  <button
                    className="btn btn-primary"
                    disabled={selectedTranslatePaths.size === 0 || batchRunning || Array.from(epStates.values()).some(s => s.running)}
                    onClick={() => {
                      const selectedReadyPaths = Array.from(selectedTranslatePaths).filter((path) => {
                        const r = fileReadinessMap.get(path);
                        return r?.canTranslate;
                      });
                      handleBatchTranslate(selectedReadyPaths);
                    }}
                  >
                    <Play size={16} />
                    選択した字幕を翻訳（{selectedTranslatePaths.size}件）
                  </button>
                </div>
              )}

              {/* Batch progress */}
              {batchTotal > 0 && (
                <div style={{ marginBottom: 16 }}>
                  <div className="progress-bar mb-8">
                    <div
                      className="progress-bar-fill"
                      style={{ width: `${batchProgressPct}%` }}
                    />
                  </div>
                  <p style={{ fontSize: 13, color: "var(--text-secondary)" }}>
                    翻訳中: {batchCurrent} / {batchTotal}{currentEpName ? ` (${currentEpName})` : ""}
                  </p>
                </div>
              )}

              {batchError && (
                <div
                  style={{
                    marginBottom: 14,
                    padding: 10,
                    background: "rgba(196,43,28,0.08)",
                    border: "1px solid var(--error)",
                    borderRadius: 4,
                    fontSize: 13,
                    color: "var(--error)",
                    whiteSpace: "pre-wrap",
                  }}
                >
                  {batchError}
                </div>
              )}
            </div>

            {/* Episode list */}
            <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
              {sortedReadiness.length === 0 && (
                <p style={{ fontSize: 13, color: "var(--text-secondary)" }}>確認中...</p>
              )}
              {sortedReadiness.map(r => {
                const epState = epStates.get(r.srtPath);
                const isTranslating = epState?.running ?? false;
                const epError = epState?.error ?? null;
                const epIssues = epState?.issues ?? [];
                const epSaved = epState?.savedPath ?? null;

                return (
                  <div
                    key={r.srtPath}
                    style={{
                      border: `1px solid ${isTranslating ? "var(--accent)" : "var(--border)"}`,
                      borderRadius: 6,
                      padding: "10px 14px",
                      background: isTranslating ? "rgba(59,130,246,0.04)" : "var(--bg-primary)",
                      opacity: r.canTranslate ? 1 : 0.65,
                    }}
                  >
                    <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 12 }}>
                      <div style={{ flexShrink: 0, display: "flex", alignItems: "center" }}>
                        <input
                          type="checkbox"
                          checked={selectedTranslatePaths.has(r.srtPath)}
                          disabled={!r.canTranslate || isTranslating || batchRunning}
                          style={{ cursor: r.canTranslate ? "pointer" : "not-allowed" }}
                          onChange={() => {
                            selectionManuallyEditedRef.current = true;
                            setSelectedTranslatePaths(prev => {
                              const next = new Set(prev);
                              if (prev.has(r.srtPath)) next.delete(r.srtPath);
                              else next.add(r.srtPath);
                              return next;
                            });
                          }}
                        />
                      </div>
                      <div style={{ minWidth: 0, flex: 1 }}>
                        <div style={{ fontSize: 13, fontWeight: 500, color: "var(--text-primary)", marginBottom: 2, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                          {r.fileName}
                        </div>
                        <div style={{ fontSize: 11, color: "var(--text-secondary)" }}>
                          {r.entryCount}件の字幕
                          {" · "}
                          {r.hasJpSrt
                            ? <span style={{ color: "var(--success)" }}>翻訳済み・再翻訳可能</span>
                            : r.canTranslate
                              ? <span style={{ color: "var(--accent)" }}>翻訳可能</span>
                              : !r.hasAnalysis
                                ? <span style={{ color: "var(--warning)" }}>analysis.json なし</span>
                                : <span style={{ color: "var(--warning)" }}>翻訳プロンプト未生成</span>
                          }
                        </div>
                      </div>
                    </div>

                    {/* Inline progress for this episode */}
                    {isTranslating && (
                      <div style={{ marginTop: 8 }}>
                        <div className="progress-bar" style={{ marginBottom: 4 }}>
                          <div
                            className="progress-bar-fill"
                            style={{ width: `${epState?.progress ?? 0}%` }}
                          />
                        </div>
                        <p style={{ fontSize: 11, color: "var(--text-secondary)" }}>
                          翻訳中...{epState?.detail ? ` (${epState.detail})` : ""}
                        </p>
                      </div>
                    )}

                    {/* Completed: saved path + issues */}
                    {epSaved && !isTranslating && (
                      <>
                        <div style={{ marginTop: 6, fontSize: 11, color: "var(--text-secondary)" }}>
                          <span style={{ color: "var(--success)" }}>保存: {epSaved}</span>
                          {epIssues.length > 0 && (
                            <span style={{ marginLeft: 8, color: "var(--warning)" }}>
                              {epIssues.length}件の課題
                            </span>
                          )}
                          {epIssues.length === 0 && (
                            <span style={{ marginLeft: 8, color: "var(--success)" }}>
                              課題なし
                            </span>
                          )}
                        </div>
                        {/* Normalization rule apply */}
                        {normApplied.has(r.srtPath) ? (
                          <div style={{ marginTop: 4, fontSize: 11, color: "var(--success)" }}>
                            正規化ルール適用済み
                          </div>
                        ) : normPreviewMap.has(r.srtPath) && normPreviewMap.get(r.srtPath) === null ? (
                          <div style={{ marginTop: 4, fontSize: 11, color: "var(--text-secondary)" }}>
                            正規化ルールがありません
                          </div>
                        ) : normPreviewMap.get(r.srtPath) ? (
                          (() => {
                            const p = normPreviewMap.get(r.srtPath)!;
                            return (
                              <div style={{ marginTop: 6, padding: 8, background: "rgba(34,197,94,0.06)", border: "1px solid var(--success)", borderRadius: 4 }}>
                                <div style={{ fontSize: 11, color: "var(--text-primary)", marginBottom: 4 }}>
                                  正規化ルール適用プレビュー: <strong>{p.changes.length}件</strong>の変更
                                </div>
                                <div style={{ maxHeight: 120, overflowY: "auto", marginBottom: 4 }}>
                                  {p.changes.slice(0, 10).map((c, i) => (
                                    <div key={i} style={{ fontSize: 10, fontFamily: "monospace", color: "var(--text-secondary)", marginBottom: 2 }}>
                                      #{c.index}: <span style={{ color: "var(--error)" }}>{c.from}</span> → <span style={{ color: "var(--success)" }}>{c.to}</span>
                                      <span style={{ color: "var(--muted)", marginLeft: 4 }}>({c.rule_category})</span>
                                    </div>
                                  ))}
                                  {p.changes.length > 10 && (
                                    <div style={{ fontSize: 10, color: "var(--text-secondary)" }}>
                                      ...他 {p.changes.length - 10}件
                                    </div>
                                  )}
                                </div>
                                <button
                                  className="btn btn-sm"
                                  style={{ fontSize: 11, background: "var(--success)", color: "#fff" }}
                                  onClick={() => handleApplyNormalization(r.srtPath)}
                                >
                                  適用して保存
                                </button>
                              </div>
                            );
                          })()
                        ) : (
                          <div style={{ marginTop: 4 }}>
                            <button
                              className="btn btn-sm"
                              style={{ fontSize: 11 }}
                              disabled={normApplying.has(r.srtPath)}
                              onClick={() => handlePreviewNormalization(r.srtPath)}
                            >
                              {normApplying.has(r.srtPath) ? "確認中..." : "正規化ルールを確認"}
                            </button>
                          </div>
                        )}
                      </>
                    )}

                    {/* Error */}
                    {epError && !isTranslating && (
                      <div style={{ marginTop: 6, fontSize: 11, color: "var(--error)", whiteSpace: "pre-wrap" }}>
                        {epError}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          </>
        )}
      </div>
    </div>
  );
}
