import type { UnresolvedTerm } from "../types";

export interface HonorificDiagnosticRow {
  source_text: string;
  first_time: string | null;
  search_text: string | null;
  phase1_zh_context: string | null;
  phase1_zh_surface: string | null;
  phase1_surface_ja: string | null;
  selected?: string | null;
  extracted?: string | null;
  zhSurface?: string | null;
  jaGenerated?: string | null;
  shouldUpdateSurface?: boolean | null;
  shouldUpdateConfirmed?: boolean | null;
  updated_zh_surface?: string | null;
  updated_surface_ja?: string | null;
  updated_confirmed_surface?: string | null;
  skip_reason?: string | null;
  fallback_used?: boolean | null;
  fallback_type?: string | null;
  fallback_search_keys?: string[] | null;
  fallback_key_sources?: string[] | null;
  fallback_zh_context?: string | null;
  fallback_selected?: string | null;
  fallback_extracted?: string | null;
  fallback_can_auto_apply?: boolean | null;
  fallback_reason?: string | null;
  entity_type?: string | null;
  initial_save_target?: string | null;
  resolved_save_target?: string | null;
}

/** Build honorific diagnostic rows for ALL unresolved terms in phase1.
 *  Includes count-aware dedup: first occurrence of a source_text wins. */
export function buildHonorificDiagnostics(phase1: UnresolvedTerm[]): HonorificDiagnosticRow[] {
  const diagnostics: HonorificDiagnosticRow[] = [];
  const seen = new Set<string>();

  for (const t of phase1) {
    const key = t.source_text?.trim();
    if (!key || seen.has(key)) continue;
    seen.add(key);

    diagnostics.push({
      source_text: t.source_text,
      first_time: t.first_time ?? null,
      search_text: t.search_text ?? null,
      phase1_zh_context: t.zh_context ?? null,
      phase1_zh_surface: t.zh_surface ?? null,
      phase1_surface_ja: t.surface_ja ?? null,
      entity_type: t.entity_type ?? null,
      initial_save_target: t.save_target ?? null,
      resolved_save_target: null,
    });
  }

  return diagnostics;
}
