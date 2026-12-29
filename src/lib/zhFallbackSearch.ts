import type { UnresolvedTerm, Character, GlossaryEntry } from "../types";

// ── Types ─────────────────────────────────────────────────────────────────

export interface ZhFallbackKey {
  key: string;
  source: "term_zh_surface" | "term_confirmed_surface" | "term_surface_ja" | "characters" | "glossary";
  can_auto_apply: boolean;
}

export interface ZhFallbackSearchResult {
  context: string;
  matched_line: string;
  matched_key: string;
  key_source: ZhFallbackKey["source"];
  can_auto_apply_surface: boolean;
}

// ── Normalization helpers ─────────────────────────────────────────────────

function normalizeEn(text: string): string {
  let t = text.toLowerCase().trim();
  t = t.replace(/[''ʼ]/g, "'");
  t = t.replace(/'s$/i, "");
  return t.replace(/[^a-z0-9]/g, "");
}

/** Deduplicate keys by key string, preferring can_auto_apply=true. */
function dedupKeys(keys: ZhFallbackKey[]): ZhFallbackKey[] {
  const map = new Map<string, ZhFallbackKey>();
  for (const k of keys) {
    const existing = map.get(k.key);
    if (!existing || (k.can_auto_apply && !existing.can_auto_apply)) {
      map.set(k.key, k);
    }
  }
  return Array.from(map.values());
}

// ── buildZhFallbackSearchKeys ────────────────────────────────────────────

export function buildZhFallbackSearchKeys(
  term: UnresolvedTerm,
  characters: Character[],
  glossary: GlossaryEntry[],
): ZhFallbackKey[] {
  const keys: ZhFallbackKey[] = [];

  // 1. term.zh_surface — LLM-selected Chinese surface → reliable
  if (term.zh_surface?.trim()) {
    keys.push({ key: term.zh_surface.trim(), source: "term_zh_surface", can_auto_apply: true });
  }

  // 2. term.confirmed_surface — manually confirmed → reliable
  if (term.confirmed_surface?.trim()) {
    keys.push({ key: term.confirmed_surface.trim(), source: "term_confirmed_surface", can_auto_apply: true });
  }

  // 3. term.surface_ja — Japanese, may not match Chinese → not auto-apply
  if (term.surface_ja?.trim()) {
    keys.push({ key: term.surface_ja.trim(), source: "term_surface_ja", can_auto_apply: false });
  }

  // Gather match texts: source_text + optional search_text
  const matchTexts: string[] = [term.source_text];
  if (term.search_text?.trim()) {
    matchTexts.push(term.search_text.trim());
  }

  const addedCharChinese = new Set<string>();

  for (const mt of matchTexts) {
    const normMt = normalizeEn(mt);
    if (!normMt) continue;

    // 4. characters: exact english_name match → can_auto_apply=true
    // 5. characters: alias match → can_auto_apply=false
    for (const ch of characters) {
      if (!ch.chinese_name?.trim()) continue;
      const cn = ch.chinese_name.trim();
      if (addedCharChinese.has(cn)) continue;

      if (normalizeEn(ch.english_name) === normMt) {
        addedCharChinese.add(cn);
        keys.push({ key: cn, source: "characters", can_auto_apply: true });
      } else if (ch.aliases?.some((a) => normalizeEn(a) === normMt)) {
        addedCharChinese.add(cn);
        keys.push({ key: cn, source: "characters", can_auto_apply: false });
      }
    }

    // 6. glossary: exact source match → target → can_auto_apply=true
    // 7. glossary: alias match → target → can_auto_apply=false
    const glossaryAdded = new Set<string>();
    for (const ge of glossary) {
      if (!ge.target?.trim()) continue;
      const target = ge.target.trim();
      if (glossaryAdded.has(target)) continue;

      let matched = false;
      if (normalizeEn(ge.source) === normMt) {
        matched = true;
      } else if (ge.aliases?.some((a) => normalizeEn(a) === normMt)) {
        matched = true;
      }

      if (matched) {
        glossaryAdded.add(target);
        if (normalizeEn(ge.source) === normMt) {
          keys.push({ key: target, source: "glossary", can_auto_apply: true });
        } else {
          keys.push({ key: target, source: "glossary", can_auto_apply: false });
        }
      }
    }
  }

  return dedupKeys(keys);
}

// ── findZhContextWide ─────────────────────────────────────────────────────

export interface SubtitleEntry {
  text: string;
  index?: number;
  start?: string;
  end?: string;
}

export function findZhContextWide(
  keys: ZhFallbackKey[],
  zhEntries: SubtitleEntry[],
  maxLines = 3,
): ZhFallbackSearchResult | null {
  if (keys.length === 0 || zhEntries.length === 0) return null;

  for (const entry of zhEntries) {
    for (const k of keys) {
      if (entry.text.includes(k.key)) {
        const startIdx = Math.max(0, (entry.index ?? 0) - 1);
        const endIdx = Math.min(zhEntries.length, startIdx + maxLines);
        const lines = zhEntries.slice(startIdx, endIdx).map((e) => e.text);
        return {
          context: lines.join("\n"),
          matched_line: entry.text,
          matched_key: k.key,
          key_source: k.source,
          can_auto_apply_surface: k.can_auto_apply,
        };
      }
    }
  }

  return null;
}
