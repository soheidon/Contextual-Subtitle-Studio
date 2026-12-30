import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { AlertTriangle, CheckCircle2, Clock, Play, RefreshCw, XCircle } from "lucide-react";

export type ProjectStageStatus =
  | "pending"
  | "running"
  | "completed"
  | "failed"
  | "interrupted"
  | "cancelled"
  | "stale"
  | "awaiting_review";

export interface StageRecordDto {
  stageId: string;
  runId: string;
  status: ProjectStageStatus;
  startedAtMs: number;
  finishedAtMs: number | null;
  modelId: string | null;
  outputPath: string | null;
  completedChunks: number | null;
  totalChunks: number | null;
  error: string | null;
}

export interface ProjectStateDto {
  projectId: string;
  sourceAudioPath: string;
  activeRuns: Record<string, string>;
  stages: Record<string, StageRecordDto>;
  runs: StageRecordDto[];
  updatedAtMs: number;
}

const STAGE_ORDER: Array<{ id: string; label: string }> = [
  { id: "audio_extract", label: "音声抽出" },
  { id: "diarization", label: "VAD・話者分離" },
  { id: "chunks", label: "共通チャンク生成" },
  { id: "asr_1", label: "ASR 1" },
  { id: "asr_2", label: "ASR 2" },
  { id: "alignment", label: "Forced Aligner" },
  { id: "asr_merge", label: "ASR統合" },
  { id: "canonical", label: "正本編集" },
  { id: "correction", label: "原語LLM補正" },
  { id: "translation", label: "日本語翻訳" },
  { id: "subtitles", label: "字幕ファイル生成" },
];

const STATUS_META: Record<ProjectStageStatus, { label: string; color: string }> = {
  pending: { label: "未実行", color: "var(--on-surface-variant)" },
  running: { label: "実行中", color: "var(--primary)" },
  completed: { label: "完了", color: "#15803d" },
  failed: { label: "エラー", color: "#ba1a1a" },
  interrupted: { label: "中断", color: "#b45309" },
  cancelled: { label: "キャンセル", color: "#b45309" },
  stale: { label: "更新が必要", color: "#b45309" },
  awaiting_review: { label: "確認待ち", color: "var(--primary)" },
};

export interface ProjectPipelinePanelProps {
  workDir: string | null | undefined;
  audioPath: string;
  running: boolean;
  onResumeStage: (stageId: string, cascade: boolean, state: ProjectStateDto) => void;
}

export function ProjectPipelinePanel({
  workDir,
  audioPath,
  running,
  onResumeStage,
}: ProjectPipelinePanelProps) {
  const [state, setState] = useState<ProjectStateDto | null>(null);
  const [selectedStage, setSelectedStage] = useState<string>("asr_2");
  const [cascade, setCascade] = useState<boolean>(true);
  const [notice, setNotice] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    const wd = (workDir ?? "").trim();
    const ap = audioPath.trim();
    if (!wd || !ap) {
      setState(null);
      return;
    }
    try {
      const loaded = await invoke<ProjectStateDto | null>("project_get_state", {
        workDir: wd,
        audioPath: ap,
      });
      setState(loaded);
      if (loaded) {
        const failedOrInterrupted = STAGE_ORDER.find(({ id }) => {
          const st = loaded.stages[id]?.status;
          return st === "failed" || st === "interrupted" || st === "stale";
        });
        if (failedOrInterrupted) {
          setSelectedStage(failedOrInterrupted.id);
        }
      }
    } catch {
      setState(null);
    }
  }, [audioPath, workDir]);

  useEffect(() => {
    void refresh();
  }, [refresh, running]);

  if (!state) return null;

  const hasSavedOrProblem = STAGE_ORDER.some(({ id }) => {
    const st = state.stages[id]?.status;
    return st && st !== "pending";
  });
  if (!hasSavedOrProblem) return null;

  const activeErrorStage = STAGE_ORDER.map((s) => state.stages[s.id]).find(
    (rec) => rec && (rec.status === "failed" || rec.status === "interrupted") && rec.error,
  );

  const handleSelectRun = async (stageId: string, runId: string) => {
    const wd = (workDir ?? "").trim();
    if (!wd || !audioPath.trim()) return;
    try {
      const next = await invoke<ProjectStateDto>("project_select_active_run", {
        workDir: wd,
        audioPath: audioPath.trim(),
        stageId,
        runId,
      });
      setState(next);
      setNotice(`実行結果 (${runId}) を採用しました。後続工程は更新が必要になります。`);
    } catch (e) {
      setNotice(`世代切替に失敗しました: ${String(e)}`);
    }
  };

  return (
    <section className="section-card" aria-label="プロジェクト工程状況・再開">
      <div
        className="section-header"
        style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}
      >
        <span className="section-title">保存済み工程・中断再開</span>
        <button
          type="button"
          className="btn btn-secondary btn-sm"
          disabled={running}
          onClick={() => void refresh()}
          style={{ fontSize: 12 }}
        >
          <RefreshCw size={13} aria-hidden="true" />
          状態更新
        </button>
      </div>

      <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
        {STAGE_ORDER.map(({ id, label }) => {
          const rec = state.stages[id];
          const status: ProjectStageStatus = rec?.status ?? "pending";
          const meta = STATUS_META[status];
          const stageRuns = state.runs.filter((r) => r.stageId === id && r.status === "completed");
          return (
            <div
              key={id}
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 10,
                padding: "6px 10px",
                borderRadius: 6,
                backgroundColor:
                  status === "failed" || status === "interrupted"
                    ? "rgba(180, 83, 9, 0.08)"
                    : "var(--surface-container-low)",
                fontSize: 12,
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                {status === "completed" ? (
                  <CheckCircle2 size={14} color={meta.color} aria-hidden="true" />
                ) : status === "failed" ? (
                  <XCircle size={14} color={meta.color} aria-hidden="true" />
                ) : status === "interrupted" || status === "stale" ? (
                  <AlertTriangle size={14} color={meta.color} aria-hidden="true" />
                ) : (
                  <Clock size={14} color={meta.color} aria-hidden="true" />
                )}
                <span style={{ fontWeight: 600 }}>{label}</span>
                {rec?.modelId && (
                  <span style={{ color: "var(--on-surface-variant)" }}>({rec.modelId})</span>
                )}
                {rec?.completedChunks != null && rec?.totalChunks != null && (
                  <span style={{ color: "var(--on-surface-variant)" }}>
                    {rec.completedChunks} / {rec.totalChunks} チャンク
                  </span>
                )}
              </div>

              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                {stageRuns.length > 1 && (
                  <select
                    className="form-input"
                    aria-label={`${label} の保存世代`}
                    style={{ fontSize: 11, padding: "2px 6px", minHeight: 24, width: "auto" }}
                    value={state.activeRuns[id] ?? ""}
                    disabled={running}
                    onChange={(e) => void handleSelectRun(id, e.target.value)}
                  >
                    {stageRuns.map((r) => (
                      <option key={r.runId} value={r.runId}>
                        {r.modelId ?? r.runId} ({r.runId})
                      </option>
                    ))}
                  </select>
                )}
                <span style={{ fontWeight: 600, color: meta.color, minWidth: 68, textAlign: "right" }}>
                  {meta.label}
                </span>
              </div>
            </div>
          );
        })}
      </div>

      {activeErrorStage && (
        <div
          style={{
            marginTop: 10,
            padding: "8px 10px",
            borderRadius: 6,
            border: "1px solid rgba(186, 26, 26, 0.25)",
            backgroundColor: "rgba(186, 26, 26, 0.06)",
            fontSize: 12,
            color: "#ba1a1a",
          }}
        >
          {activeErrorStage.error}
        </div>
      )}

      {notice && (
        <p style={{ marginTop: 8, fontSize: 12, color: "var(--on-surface-variant)" }}>{notice}</p>
      )}

      <div
        style={{
          marginTop: 12,
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: 10,
          flexWrap: "wrap",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <select
            className="form-input"
            aria-label="再実行する工程"
            value={selectedStage}
            onChange={(e) => setSelectedStage(e.target.value)}
            style={{ width: "auto", fontSize: 12, minHeight: 30 }}
          >
            {STAGE_ORDER.filter((s) => s.id === "asr_1" || s.id === "asr_2" || s.id === "alignment").map((s) => (
              <option key={s.id} value={s.id}>
                {s.label}
              </option>
            ))}
          </select>
          <label style={{ display: "flex", alignItems: "center", gap: 4, fontSize: 12 }}>
            <input
              type="checkbox"
              checked={cascade}
              onChange={(e) => setCascade(e.target.checked)}
            />
            後続工程も再実行
          </label>
        </div>

        <button
          type="button"
          className="btn btn-primary btn-sm"
          disabled={running}
          onClick={() => onResumeStage(selectedStage, cascade, state)}
        >
          <Play size={14} aria-hidden="true" />
          選択工程から再開 / 再実行
        </button>
      </div>
    </section>
  );
}
