export interface PipelineAutoSettings {
  autoAlignAfterTranscribe: boolean;
  autoCorrectAfterAlign: boolean;
  autoTranslateAfterCorrect: boolean;
}

const STORAGE_KEY = "css-pipeline-auto-settings";

export const DEFAULT_PIPELINE_AUTO_SETTINGS: PipelineAutoSettings = {
  autoAlignAfterTranscribe: true,
  autoCorrectAfterAlign: true,
  autoTranslateAfterCorrect: true,
};

export function getPipelineAutoSettings(): PipelineAutoSettings {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return { ...DEFAULT_PIPELINE_AUTO_SETTINGS };
    const parsed = JSON.parse(raw) as Partial<PipelineAutoSettings>;
    return {
      autoAlignAfterTranscribe:
        typeof parsed.autoAlignAfterTranscribe === "boolean"
          ? parsed.autoAlignAfterTranscribe
          : DEFAULT_PIPELINE_AUTO_SETTINGS.autoAlignAfterTranscribe,
      autoCorrectAfterAlign:
        typeof parsed.autoCorrectAfterAlign === "boolean"
          ? parsed.autoCorrectAfterAlign
          : DEFAULT_PIPELINE_AUTO_SETTINGS.autoCorrectAfterAlign,
      autoTranslateAfterCorrect:
        typeof parsed.autoTranslateAfterCorrect === "boolean"
          ? parsed.autoTranslateAfterCorrect
          : DEFAULT_PIPELINE_AUTO_SETTINGS.autoTranslateAfterCorrect,
    };
  } catch {
    return { ...DEFAULT_PIPELINE_AUTO_SETTINGS };
  }
}

export function savePipelineAutoSettings(next: PipelineAutoSettings): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // Ignore storage quota / privacy mode errors.
  }
}
