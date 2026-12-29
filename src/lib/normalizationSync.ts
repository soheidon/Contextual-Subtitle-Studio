import type { NormalizationRule, DictionarySuggestionEntry } from "../types";

// ---------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------

export function buildNormalizationPath(baseDir: string): string {
  const sep = baseDir.includes("\\") ? "\\" : "/";
  return `${baseDir}${sep}dictionaries${sep}normalization_rules.json`;
}

// ---------------------------------------------------------------------------
// Load / Save
// ---------------------------------------------------------------------------

/** Load existing normalization rules from disk. Returns empty array if file doesn't exist. */
export async function loadExistingNormalizationRules(
  baseDir: string,
): Promise<NormalizationRule[]> {
  const path = buildNormalizationPath(baseDir);
  try {
    const { loadNormalizationRules } = await import("./tauri");
    return await loadNormalizationRules(path);
  } catch {
    return [];
  }
}

/** Persist normalization rules to disk, creating directories as needed. */
export async function persistNormalizationRules(
  baseDir: string,
  rules: NormalizationRule[],
): Promise<void> {
  const path = buildNormalizationPath(baseDir);
  const { saveNormalizationRules } = await import("./tauri");
  await saveNormalizationRules(path, rules);
}

// ---------------------------------------------------------------------------
// Merge
// ---------------------------------------------------------------------------

export interface MergeResult {
  merged: NormalizationRule[];
  added: number;
  updated: number;
  unchanged: number;
}

/** Deduplicate key for normalization rules. */
function ruleKey(rule: NormalizationRule): string {
  return `${rule.from}::${rule.to}::${rule.apply_as}`;
}

/**
 * Merge incoming rules into existing rules, deduplicating by key.
 * Higher priority wins. Existing reason is preferred when both have the same key.
 */
export function mergeNormalizationRules(
  existing: NormalizationRule[],
  incoming: NormalizationRule[],
): MergeResult {
  const map = new Map<string, NormalizationRule>();

  // Load existing rules
  for (const rule of existing) {
    map.set(ruleKey(rule), { ...rule });
  }

  let added = 0;
  let updated = 0;
  let unchanged = 0;

  for (const rule of incoming) {
    const key = ruleKey(rule);
    const prev = map.get(key);
    if (!prev) {
      map.set(key, {
        ...rule,
        created_at: rule.created_at || new Date().toISOString(),
      });
      added++;
    } else if ((rule.priority || 0) > (prev.priority || 0)) {
      map.set(key, {
        ...rule,
        reason: prev.reason || rule.reason, // prefer existing reason
        created_at: prev.created_at || rule.created_at || new Date().toISOString(),
      });
      updated++;
    } else {
      // Keep existing — same or higher priority
      unchanged++;
    }
  }

  return {
    merged: [...map.values()],
    added,
    updated,
    unchanged,
  };
}

// ---------------------------------------------------------------------------
// Auto-generate from wrong_forms
// ---------------------------------------------------------------------------

/**
 * Generate NormalizationRules from DictionarySuggestionEntry.wrong_forms.
 * Each wrong_form becomes a rule: from=wrong_form, to=entry.ja, apply_as="exact".
 */
export function generateNormalizationRulesFromEntries(
  entries: DictionarySuggestionEntry[],
): NormalizationRule[] {
  const rules: NormalizationRule[] = [];
  const now = new Date().toISOString();

  for (const entry of entries) {
    if (!entry.wrong_forms || entry.wrong_forms.length === 0) continue;
    for (const wf of entry.wrong_forms) {
      if (!wf.trim()) continue;
      rules.push({
        category: "proper_noun_normalization",
        from: wf.trim(),
        to: entry.ja,
        apply_as: "exact",
        priority: entry.priority,
        confidence: entry.confidence,
        reason: `${entry.source_text}: ${entry.reason}`,
        created_at: now,
      });
    }
  }

  return rules;
}
