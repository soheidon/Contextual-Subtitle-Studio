export type RerunFromStage =
  | "resume"
  | "all"
  | "alignment"
  | "correction"
  | "translation"
  | "compaction";

export type RerunnableStageId =
  | "asr_1"
  | "asr_2"
  | "alignment"
  | "correction"
  | "translation"
  | "compaction";

export interface RerunnableStageOption {
  id: RerunnableStageId;
  label: string;
}

export const RERUNNABLE_STAGE_OPTIONS: RerunnableStageOption[] = [
  { id: "asr_1", label: "ASR 1" },
  { id: "asr_2", label: "ASR 2" },
  { id: "alignment", label: "時刻合わせ" },
  { id: "correction", label: "原語補正" },
  { id: "translation", label: "日本語翻訳" },
  { id: "compaction", label: "コンパクト化" },
];

const STAGE_ORDER: Record<string, number> = {
  asr_1: 1,
  asr_2: 1,
  alignment: 2,
  correction: 3,
  translation: 4,
  compaction: 5,
  export: 6,
};

/**
 * Shared mirror of Rust `RerunFromStage::should_resume_stage`.
 * Returns true if the given stage may reuse its existing cached artifacts.
 */
export function shouldResumeStage(
  rerunFrom: RerunFromStage | undefined,
  stage: string,
  forceRerunStages?: readonly string[],
): boolean {
  if (Array.isArray(forceRerunStages)) {
    return !forceRerunStages.includes(stage);
  }
  const mode = rerunFrom ?? "resume";
  if (mode === "resume") return true;
  if (mode === "all") return false;
  const threshold = STAGE_ORDER[mode];
  const current = STAGE_ORDER[stage];
  if (threshold === undefined || current === undefined) return true;
  return current < threshold;
}

export function deriveForceStagesFromMode(
  rerunFrom: RerunFromStage | undefined,
): RerunnableStageId[] {
  const mode = rerunFrom ?? "resume";
  if (mode === "resume") return [];
  if (mode === "all") return RERUNNABLE_STAGE_OPTIONS.map((o) => o.id);
  return RERUNNABLE_STAGE_OPTIONS.filter((o) => !shouldResumeStage(mode, o.id)).map((o) => o.id);
}

export interface RerunStageSelectorProps {
  /** Legacy start-from mode (used as fallback when `forceStages` is undefined). */
  value: RerunFromStage;
  /** Explicit per-stage force-rerun selections (empty = reuse all existing caches). */
  forceStages?: RerunnableStageId[];
  onChange: (nextMode: RerunFromStage, nextForceStages: RerunnableStageId[]) => void;
  disabled?: boolean;
  label?: string;
}

export function RerunStageSelector({
  value,
  forceStages,
  onChange,
  disabled = false,
  label = "やり直す工程を選択（未選択の工程は既存データを再利用）",
}: RerunStageSelectorProps) {
  const selected = Array.isArray(forceStages) ? forceStages : deriveForceStagesFromMode(value);
  const selectedSet = new Set<RerunnableStageId>(selected);
  const allSelected = selected.length === RERUNNABLE_STAGE_OPTIONS.length;

  const toggleStage = (id: RerunnableStageId) => {
    const next = new Set(selectedSet);
    if (next.has(id)) {
      next.delete(id);
    } else {
      next.add(id);
    }
    const ordered = RERUNNABLE_STAGE_OPTIONS.map((o) => o.id).filter((k) => next.has(k));
    const nextMode: RerunFromStage =
      ordered.length === 0
        ? "resume"
        : ordered.length === RERUNNABLE_STAGE_OPTIONS.length
          ? "all"
          : "resume";
    onChange(nextMode, ordered);
  };

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8, flexWrap: "wrap" }}>
        <span style={{ fontSize: 12, fontWeight: 500, color: "var(--on-surface-variant)" }}>
          {label}
        </span>
        <div style={{ display: "flex", gap: 6 }}>
          <button
            type="button"
            disabled={disabled || selected.length === 0}
            onClick={() => onChange("resume", [])}
            style={{
              fontSize: 11,
              padding: "3px 8px",
              borderRadius: 6,
              border: "1px solid var(--outline-variant)",
              background: "var(--surface)",
              color: "var(--on-surface-variant)",
              cursor: disabled || selected.length === 0 ? "default" : "pointer",
              opacity: disabled || selected.length === 0 ? 0.5 : 1,
            }}
          >
            クリア（続きから）
          </button>
          <button
            type="button"
            disabled={disabled || allSelected}
            onClick={() =>
              onChange(
                "all",
                RERUNNABLE_STAGE_OPTIONS.map((o) => o.id),
              )
            }
            style={{
              fontSize: 11,
              padding: "3px 8px",
              borderRadius: 6,
              border: "1px solid var(--outline-variant)",
              background: "var(--surface)",
              color: "var(--on-surface-variant)",
              cursor: disabled || allSelected ? "default" : "pointer",
              opacity: disabled || allSelected ? 0.5 : 1,
            }}
          >
            全工程やり直す
          </button>
        </div>
      </div>

      <div
        role="group"
        aria-label={label}
        style={{ display: "flex", flexWrap: "wrap", gap: 6 }}
      >
        {RERUNNABLE_STAGE_OPTIONS.map((opt) => {
          const active = selectedSet.has(opt.id);
          return (
            <button
              key={opt.id}
              type="button"
              aria-pressed={active}
              disabled={disabled}
              onClick={() => toggleStage(opt.id)}
              style={{
                fontSize: 12,
                fontWeight: active ? 600 : 500,
                padding: "6px 12px",
                borderRadius: 999,
                border: active
                  ? "1px solid var(--primary)"
                  : "1px solid var(--outline-variant)",
                background: active ? "var(--primary)" : "var(--surface-container-low)",
                color: active ? "var(--on-primary)" : "var(--on-surface-variant)",
                boxShadow: active ? "0 1px 4px rgba(var(--accent-shadow-rgb), 0.28)" : "none",
                cursor: disabled ? "default" : "pointer",
                opacity: disabled ? 0.6 : 1,
                transition: "background 0.12s ease, border-color 0.12s ease, color 0.12s ease",
              }}
            >
              {active ? "↻ " : ""}
              {opt.label}
            </button>
          );
        })}
      </div>

      <span style={{ fontSize: 11, color: "var(--on-surface-variant)" }}>
        {selected.length === 0
          ? "すべて未選択: 既存の正常データを再利用して続きから実行します。"
          : `やり直し対象 (${selected.length} 工程): ${RERUNNABLE_STAGE_OPTIONS.filter((o) => selectedSet.has(o.id))
              .map((o) => o.label)
              .join("・")}`}
      </span>
    </div>
  );
}
