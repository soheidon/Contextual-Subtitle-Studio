import type { Character, EntityType, SaveTarget, UnresolvedTerm } from "../types";
import { normalizeChineseSurfaceToJapaneseKanji } from "./srt/surfaceMapping";
import { classifyTitledPerson, detectCharacterAlias } from "./characterMatching";

// ── Title prefix lists ──────────────────────────────────────────────────

export const TITLE_PREFIXES = [
  "Grand Chamberlain",
  "Official",
  "Chief Steward",
  "Envoy",
  "General",
  "Minister",
  "Commander",
  "Deputy General",
  "Imperial Physician",
  "Physician",
  "Eunuch",
  "Madam",
  "Lady",
  "Lord",
  "Prince",
  "Princess",
  "Crown Prince",
  "Princess Consort",
  "Commandery Princess",
];

const TITLE_PREFIXES_SORTED = [...TITLE_PREFIXES].sort((a, b) => b.length - a.length);

const SPLIT_TITLE_PREFIXES = [
  "Prince",
  "Princess",
  "Consort",
  "Commandery Princess",
  "Crown Prince",
  "Official",
  "Envoy",
  "Chief Steward",
  "General",
  "Madam",
  "Lady",
  "Lord",
  "Palace",
  "Clan",
  "Tribe",
  "Family",
  "Army",
];

const SPLIT_TITLE_PREFIXES_SORTED = [...SPLIT_TITLE_PREFIXES].sort((a, b) => b.length - a.length);

// ── search_text generation ─────────────────────────────────────────────

const SEARCH_TEXT_STRIP_PREFIXES = [
  "Princess Consort",
  "Commandery Princess",
  "Grand Chamberlain",
  "Chief Steward",
  "Crown Prince",
  "Imperial Physician",
  "Prince",
  "Princess",
  "Official",
  "Envoy",
  "Madam",
  "Lady",
  "Lord",
  "General",
];
const SEARCH_TEXT_STRIP_PREFIXES_SORTED = [...SEARCH_TEXT_STRIP_PREFIXES].sort((a, b) => b.length - a.length);

// title-of patterns for search_text decomposition (broader than source_text normalization)
const TITLE_OF_SEARCH_RE =
  /^(Princess Consort|Crown Prince|Prince|King|Lord|Commander|General)\s+of\s+/i;

const SEARCH_PLACE_SUFFIX_RE = /\s+(House|City|Palace)$/i;

// Shared leading noise words (used by cleanSourceTextNoise and looksBadSearchText)
const LEADING_NOISE_WORDS = [
  "Unlike", "Is", "And", "But", "So", "Then", "If", "When", "While",
];

const BAD_SEARCH_TEXT_PREFIXES = [
  "of", "in", "at", "on", "to", "from", "for",
  ...LEADING_NOISE_WORDS,
];

/** True when search_text starts with a noise prefix — likely a bad extraction. */
export function looksBadSearchText(searchText: string): boolean {
  const re = new RegExp(`^(${BAD_SEARCH_TEXT_PREFIXES.join("|")})\\b`, "i");
  return re.test(searchText.trim());
}

/** Generate a search_text (dictionary lookup key) from source_text.
 *  Strips known title prefixes, decomposes title-of phrases,
 *  and strips common place suffixes. Always returns a value. */
export function generateSearchTextForCandidate(
  term: UnresolvedTerm,
): string {
  const lower = term.source_text.toLowerCase();

  // Decompose title-of: "King of X" → "X"
  const titleOfMatch = lower.match(TITLE_OF_SEARCH_RE);
  if (titleOfMatch) {
    return term.source_text.slice(titleOfMatch[0].length).trim();
  }

  // Strip known title prefix: "Grand Chamberlain Zhan Zi Yu" → "Zhan Zi Yu"
  for (const prefix of SEARCH_TEXT_STRIP_PREFIXES_SORTED) {
    const pLower = prefix.toLowerCase();
    if (lower.startsWith(pLower)) {
      const after = term.source_text[prefix.length];
      if (after !== " " && after !== "\t") continue;
      const rest = term.source_text.slice(prefix.length + 1).trim();
      if (rest.length > 0 && rest !== term.source_text) return rest;
    }
  }

  // Fallback: source_text with common place suffix stripped
  return term.source_text.replace(SEARCH_PLACE_SUFFIX_RE, "");
}

// ── Standalone generics ─────────────────────────────────────────────────

const STANDALONE_GENERICS = new Set([
  "physician",
  "doctor",
  "guard",
  "soldier",
  "servant",
  "maid",
  "messenger",
  "envoy",
  "official",
  "steward",
  "general",
  "prince",
  "princess",
  "consort",
  "lord",
  "crown prince",
  "his highness",
  "her highness",
  "your highness",
  "his majesty",
  "your majesty",
  "greetings",
  "greeting",
  "farewell",
  "thanks",
  "thank you",
  "apologies",
  "sorry",
]);

const WHATEVER_TITLE_RE =
  /^whatever\s+(his|her|your|their)\s+(highness|majesty|lordship|ladyship|grace)$/i;

// ── Source text noise cleaning ─────────────────────────────────────────
// LEADING_NOISE_WORDS defined above (shared with looksBadSearchText)

const LEADING_NOISE_RE = new RegExp(
  `^(${LEADING_NOISE_WORDS.join("|")})\\s+`,
  "i",
);

const TRAILING_NOISE_RE = /\s+(in|at|on)$/i;

// title-of patterns for source_text (narrow: 3 patterns only in Phase 1)
const TITLE_OF_SOURCE_RE = /^(Princess Consort|Crown Prince|Prince)\s+of\s+/i;

function maybeTitleCaseSimplePlace(text: string): string {
  if (/^[a-z]+ (city|house|palace|river|lake|mountain|pass|wall)$/i.test(text)) {
    return text.replace(/\b[a-z]/g, (m) => m.toUpperCase());
  }
  return text;
}

/** Append a note to an existing semicolon-delimited normalization_note,
 *  skipping duplicates to survive re-processing. */
export function appendNote(existing: string | undefined, addition: string): string {
  if (!existing) return addition;
  const parts = existing.split(";").map((s) => s.trim());
  return parts.includes(addition) ? existing : `${existing}; ${addition}`;
}

/** Clean leading/trailing noise from source_text.
 *  Preserves original_source_text (first value wins).
 *  Adds normalization_note entries when cleaning occurs. */
export function cleanSourceTextNoise(term: UnresolvedTerm): UnresolvedTerm {
  let cleaned = term.source_text.trim();
  const notes: string[] = [];

  // Strip leading noise: "Unlike Hongshan House" → "Hongshan House"
  const leadingMatch = cleaned.match(LEADING_NOISE_RE);
  if (leadingMatch) {
    notes.push(`先頭ノイズ "${leadingMatch[1]}" を除去`);
    cleaned = cleaned.slice(leadingMatch[0].length);
  }

  // Strip trailing isolated prepositions: "in", "at", "on"
  const trailingMatch = cleaned.match(TRAILING_NOISE_RE);
  if (trailingMatch) {
    notes.push(`末尾ノイズ "${trailingMatch[1]}" を除去`);
    cleaned = cleaned.slice(0, -trailingMatch[0].length);
  }

  // title-of normalization (source_text only): "Princess Consort of Pingnan" → "Princess Consort Pingnan"
  const titleOfMatch = cleaned.match(TITLE_OF_SOURCE_RE);
  if (titleOfMatch) {
    const prefix = titleOfMatch[1];
    const rest = cleaned.slice(titleOfMatch[0].length);
    cleaned = `${prefix} ${rest}`;
    notes.push(`"${prefix} of" → "${prefix}" に正規化`);
  }

  // Simple place-name title casing: "jin city" → "Jin City"
  const titleCased = maybeTitleCaseSimplePlace(cleaned);
  if (titleCased !== cleaned) {
    notes.push("place suffix をタイトルケース化");
    cleaned = titleCased;
  }

  if (cleaned === term.source_text.trim()) return term;

  return {
    ...term,
    original_source_text: term.original_source_text ?? term.source_text,
    source_text: cleaned,
    normalization_note: notes.reduce(
      (acc, n) => appendNote(acc, n),
      term.normalization_note,
    ),
  };
}

// ── Public helpers ──────────────────────────────────────────────────────

/** True when the entire term is a known generic title with no name attached. */
export function isStandaloneGenericTitle(text: string): boolean {
  return STANDALONE_GENERICS.has(text.trim().toLowerCase());
}

/** True when the term should be excluded from unresolved candidates entirely. */
export function isNoiseUnresolvedCandidate(text: string): boolean {
  const lower = text.trim().toLowerCase();
  return WHATEVER_TITLE_RE.test(lower) || STANDALONE_GENERICS.has(lower);
}

/** True when `text` starts with a known title prefix followed by at least one more word. */
export function hasTitlePrefix(text: string): boolean {
  const lower = text.toLowerCase();
  for (const prefix of TITLE_PREFIXES_SORTED) {
    const pLower = prefix.toLowerCase();
    if (lower.startsWith(pLower)) {
      // Must end at a word boundary — "Princess" should not match prefix "Prince"
      const after = text[prefix.length];
      if (after !== " " && after !== "\t") continue;
      const rest = text.slice(prefix.length + 1).trim();
      if (rest.length > 0) return true;
    }
  }
  return false;
}

// ── Entity type classification ──────────────────────────────────────────

const PLACE_SUFFIXES = [
  "City", "Palace", "House", "Gate", "Pass", "Lake", "River",
  "Mountain", "Mountains", "Region", "Valley", "Peak", "Island",
  "Sea", "Desert", "Forest", "Range", "Village", "Town", "Pavilion",
  "Terrace", "Tower", "Platform", "Temple", "Courtyard",
];

const NON_PERSON_SUFFIXES = [
  "Deity", "Altar", "Courtyard",
];

const ORG_SUFFIXES = [
  "Army", "Tribe", "Clan", "Family", "Sect", "Gang",
  "Hall", "Kingdom", "Empire",
];

const OBJECT_SUFFIXES = [
  "Dart", "Sword", "Blade", "Pill", "Token", "Manual",
  "Scripture", "Seal", "Bell", "Flute", "Map",
];

const MEDICINE_SUFFIXES = [
  "Medicine", "Poison", "Elixir", "Antidote", "Powder", "Tonic",
];

// Priority list for merging entity_type — higher index = stronger
const ENTITY_TYPE_PRIORITY: EntityType[] = [
  "title_full",
  "honorific",
  "character_alias",
  "titled_person",
  "medicine",
  "object",
  "organization",
  "place",
  "person_name",
  "role_title",
  "unknown",
];

const ENTITY_TYPE_PRIORITY_MAP: Record<string, number> = Object.fromEntries(
  ENTITY_TYPE_PRIORITY.map((et, i) => [et, i]),
);

/**
 * Classify a term's entity_type based purely on heuristic analysis
 * of source_text. No LLM dependency.
 *
 * Priority: medicine > object > organization > place > title prefix > standalone generic > preposition filter > person_name > unknown
 */
export function classifyEntityType(term: UnresolvedTerm, characters?: Character[]): UnresolvedTerm {
  const text = term.source_text.trim();
  const words = text.split(/\s+/);
  const lastWord = words[words.length - 1];
  const lastWordLower = lastWord.toLowerCase();

  // 1. Medicine suffix
  if (MEDICINE_SUFFIXES.some((s) => s.toLowerCase() === lastWordLower)) {
    return { ...term, entity_type: "medicine" };
  }

  // 2. Object suffix
  if (OBJECT_SUFFIXES.some((s) => s.toLowerCase() === lastWordLower)) {
    return { ...term, entity_type: "object" };
  }

  // 3. Organization suffix
  if (ORG_SUFFIXES.some((s) => s.toLowerCase() === lastWordLower)) {
    return { ...term, entity_type: "organization" };
  }

  // 4. Place suffix
  if (PLACE_SUFFIXES.some((s) => s.toLowerCase() === lastWordLower)) {
    return { ...term, entity_type: "place" };
  }

  // 5-9. Determine base entity_type (deferred so character refinement can run)
  let entityType: EntityType;

  // 5. Title prefix → titled_person (may be refined to honorific/title_full)
  if (hasTitlePrefix(text)) {
    entityType = "titled_person";
  }
  // 6. Standalone generic title (exact match only) → role_title
  else if (isStandaloneGenericTitle(text)) {
    entityType = "role_title";
  }
  // 7. Preposition filter: 3+ words containing of/on/in/at/with/from → unknown
  else if (words.length >= 3 && /\b(of|on|in|at|with|from)\b/i.test(text)) {
    entityType = "unknown";
  }
  // 7.5. Non-person suffix: prevent person_name for deity/altar concepts
  else if (words.length >= 2 && NON_PERSON_SUFFIXES.some((s) => s.toLowerCase() === lastWordLower)) {
    entityType = "unknown";
  }
  // 8. All words start with uppercase → person_name
  else if (words.every((w) => /^[A-Z]/.test(w))) {
    entityType = "person_name";
  }
  // 9. Default
  else {
    entityType = "unknown";
  }

  let result: UnresolvedTerm = { ...term, entity_type: entityType };

  // 10. Character-aware refinement (only when character dict is provided)
  if (characters && characters.length > 0) {
    result = detectCharacterAlias(result, characters);
    if (result.entity_type === "titled_person") {
      result = classifyTitledPerson(result, characters);
    }
  }

  return result;
}

/**
 * Compute save_target from entity_type + zh_surface presence + skip_reason.
 * Display-only — does not affect actual save routing (Phase 2).
 */
export function determineSaveTarget(term: UnresolvedTerm): SaveTarget {
  const entityType = term.entity_type ?? "unknown";

  // Skip: role_title only
  if (entityType === "role_title") return "skip";

  // Pending: disambig issues or missing zh_surface
  if (term.skip_reason === "disambig_no_selected" || term.skip_reason === "disambig_no_extracted") {
    return "pending";
  }
  if (!term.zh_surface) return "pending";

  // honorific / title_full: linked to known character → characters, otherwise glossary
  if (entityType === "honorific" || entityType === "title_full") {
    if (term.reversed_character_id) return "characters";
    return "glossary";
  }

  // character_alias: linked to known character → characters, otherwise pending
  if (entityType === "character_alias") {
    if (term.reversed_character_id) return "characters";
    return "pending";
  }

  // person_name + zh confirmed → characters candidate
  if (entityType === "person_name") {
    // Safety: single-word "person_name" whose zh_surface looks like a place → glossary
    const zh = term.zh_surface?.trim() ?? "";
    const isSingleWord = /^\S+$/.test(term.source_text ?? "");
    if (isSingleWord && /[京城台院]$/.test(zh)) {
      return "glossary";
    }
    return "characters";
  }

  // Everything else + zh confirmed → glossary
  return "glossary";
}

/** Recompute save_target using post-search surfaces.
 *  Identical to determineSaveTarget but intended to be called with
 *  the term's current (post-zh-search) state rather than pre-search state. */
export function determineResolvedSaveTarget(term: UnresolvedTerm): SaveTarget {
  return determineSaveTarget(term);
}

// ── Pipeline stages ─────────────────────────────────────────────────────

/**
 * Split "A and B" compound candidates when both sides appear to be
 * title-bearing proper nouns and neither side is a bare standalone generic.
 */
export function splitCompoundCandidate(
  candidate: UnresolvedTerm,
): UnresolvedTerm[] {
  const text = candidate.source_text;
  const match = text.match(/\s+and\s+/i);
  if (!match || match.index == null) return [candidate];

  const left = text.slice(0, match.index).trim();
  const right = text.slice(match.index + match[0].length).trim();

  // Don't split if either side would be a bare standalone generic after split.
  if (isStandaloneGenericTitle(left) || isStandaloneGenericTitle(right)) {
    return [candidate];
  }

  const startsWithPrefix = (part: string): boolean =>
    SPLIT_TITLE_PREFIXES_SORTED.some((p) => {
      const pLower = p.toLowerCase();
      return part.toLowerCase().startsWith(pLower);
    });

  if (!startsWithPrefix(left) && !startsWithPrefix(right)) {
    return [candidate];
  }

  const makeChild = (sourceText: string): UnresolvedTerm => ({
    ...candidate,
    source_text: sourceText,
    surface_ja: "",
    split_from: text,
    normalization_note: `${text} からand分割`,
    aliases: undefined,
    search_text: undefined,
    generic_suffix: undefined,
  });

  return [makeChild(left), makeChild(right)];
}

/** Enrich a candidate with title/person classification metadata. */
export function classifyTitlePersonCandidate(
  candidate: UnresolvedTerm,
): UnresolvedTerm {
  const isTitlePerson = hasTitlePrefix(candidate.source_text);
  return {
    ...candidate,
    candidate_kind: isTitlePerson ? "title_person" : "person_or_title",
    needs_zh_confirmation: isTitlePerson || undefined,
  };
}

/** For split-derived candidates (split_from set) without search_text,
 *  strip a known title prefix from source_text to produce a search key
 *  for dictionary lookup.  Returns undefined when not applicable. */
export function generateSearchTextForSplitChild(
  term: UnresolvedTerm,
): string | undefined {
  if (!term.split_from) return undefined;
  if (term.search_text) return undefined;

  const lower = term.source_text.toLowerCase();
  for (const prefix of SEARCH_TEXT_STRIP_PREFIXES_SORTED) {
    const pLower = prefix.toLowerCase();
    if (lower.startsWith(pLower)) {
      const after = term.source_text[prefix.length];
      if (after !== " " && after !== "\t") continue;
      const rest = term.source_text.slice(prefix.length + 1).trim();
      if (rest.length > 0 && rest !== term.source_text) return rest;
    }
  }
  return undefined;
}

// ── Post-process merge helpers ────────────────────────────────────────────

/** Normalize source_text into a dedup key, matching mergeUnresolvedTerms semantics. */
function normalizePostprocessKey(text: string): string {
  let t = text.replace(/[''ʼ]/g, "'");
  t = t.replace(/'s$/i, "");
  return t.toLowerCase().replace(/[^a-z0-9]/g, "");
}

function parseTimeToSeconds(t: string | undefined): number | null {
  if (!t) return null;
  const cleaned = t.replace(/,/g, ".");
  const parts = cleaned.split(":").map(Number);
  if (parts.length === 2) return parts[0] * 60 + parts[1];
  if (parts.length === 3) return parts[0] * 3600 + parts[1] * 60 + parts[2];
  return null;
}

function earliestValidFirstTime(group: UnresolvedTerm[]): string | undefined {
  let best: string | undefined;
  let bestSecs: number | null = null;
  for (const c of group) {
    const secs = parseTimeToSeconds(c.first_time);
    if (secs != null && (bestSecs == null || secs < bestSecs)) {
      bestSecs = secs;
      best = c.first_time;
    }
  }
  return best;
}

const SOURCE_ORDER = ["srt_body", "synopsis", "api", "chatgpt", "unknown"];

function mergeSource(a: string | undefined, b: string | undefined): string {
  const parts = new Set<string>();
  for (const s of [a, b]) {
    if (!s) continue;
    for (const p of s.split("+")) {
      const trimmed = p.trim();
      if (trimmed) parts.add(trimmed);
    }
  }
  const ordered = SOURCE_ORDER.filter((s) => parts.has(s));
  for (const p of parts) {
    if (!SOURCE_ORDER.includes(p)) ordered.push(p);
  }
  return ordered.join("+");
}

/** Merge candidates that share the same normalized source_text. */
export function mergePostprocessedCandidates(
  candidates: UnresolvedTerm[],
): UnresolvedTerm[] {
  const groups = new Map<string, UnresolvedTerm[]>();
  for (const c of candidates) {
    const key = normalizePostprocessKey(c.source_text);
    const list = groups.get(key);
    if (list) list.push(c);
    else groups.set(key, [c]);
  }

  const merged: UnresolvedTerm[] = [];
  for (const group of groups.values()) {
    if (group.length === 1) {
      merged.push(group[0]);
      continue;
    }

    // base: prefer candidate without split_from
    const base = group.find((c) => !c.split_from) ?? group[0];
    const others = group.filter((c) => c !== base);

    let result = { ...base };
    for (const inc of others) {
      // source
      result.source = mergeSource(result.source, inc.source);

      // occurrence_count: max
      result.occurrence_count = Math.max(
        result.occurrence_count ?? 0,
        inc.occurrence_count ?? 0,
      );

      // aliases: merge & dedupe
      const aliasSet = new Set(result.aliases ?? []);
      for (const al of inc.aliases ?? []) aliasSet.add(al);
      result.aliases = aliasSet.size > 0 ? Array.from(aliasSet) : undefined;

      // reason: combine, dedupe
      if (inc.reason && inc.reason !== result.reason) {
        const existingParts = new Set(result.reason.split("; "));
        for (const p of inc.reason.split("; ")) {
          if (!existingParts.has(p)) {
            result.reason = `${result.reason}; ${p}`;
          }
        }
      }

      // split_from: propagate to base if base doesn't have it
      if (!result.split_from && inc.split_from) {
        result.split_from = inc.split_from;
      } else if (result.split_from && inc.split_from && result.split_from !== inc.split_from) {
        result.split_from = `${result.split_from}; ${inc.split_from}`;
      }

      // normalization_note: combine, dedupe
      const notes = new Set<string>();
      if (result.normalization_note) {
        for (const p of result.normalization_note.split("; ")) notes.add(p);
      }
      if (inc.normalization_note) {
        for (const p of inc.normalization_note.split("; ")) notes.add(p);
      }
      notes.add("重複候補を統合");
      result.normalization_note = Array.from(notes).join("; ");

      // candidate_kind: title_person > person_or_title > undefined
      if (!result.candidate_kind || (result.candidate_kind === "person_or_title" && inc.candidate_kind === "title_person")) {
        result.candidate_kind = inc.candidate_kind;
      }

      // entity_type: pick strongest by priority
      const aPri = ENTITY_TYPE_PRIORITY_MAP[result.entity_type ?? "unknown"] ?? -1;
      const bPri = ENTITY_TYPE_PRIORITY_MAP[inc.entity_type ?? "unknown"] ?? -1;
      if (bPri > aPri) {
        result.entity_type = inc.entity_type;
      }

      // needs_zh_confirmation: either true → true
      if (!result.needs_zh_confirmation && inc.needs_zh_confirmation) {
        result.needs_zh_confirmation = true;
      }

      // surface_ja: base优先
      if (!result.surface_ja && inc.surface_ja) result.surface_ja = inc.surface_ja;
      if (!result.zh_surface && inc.zh_surface) result.zh_surface = inc.zh_surface;
      if (!result.search_text && inc.search_text) result.search_text = inc.search_text;
      if (!result.generic_suffix && inc.generic_suffix) result.generic_suffix = inc.generic_suffix;
      if (!result.confirmed_surface && inc.confirmed_surface) result.confirmed_surface = inc.confirmed_surface;
      if (!result.zh_context && inc.zh_context) result.zh_context = inc.zh_context;
      if (!result.original_source_text && inc.original_source_text) result.original_source_text = inc.original_source_text;
    }

    // first_time: group全体の有効な時刻のうち最も早いものを採用
    result.first_time = earliestValidFirstTime(group) ?? base.first_time;

    merged.push(result);
  }

  return merged;
}

// ── Main pipeline ───────────────────────────────────────────────────────

/**
 * Post-process unresolved candidates after dict filtering and before
 * Chinese-subtitle matching / API resolution / CSV export.
 *
 * Pipeline order:
 *   1. Split "A and B" compounds
 *   2. Clean source_text noise (leading/trailing words, title-of normalization)
 *   3. Exclude noise (Whatever+title phrases, standalone generic titles)
 *   4. Classify remaining terms as title_person or person_or_title
 *   5. Merge duplicate candidates after split
 *   6. Generate/regenerate search_text for all candidates
 *   7. Normalize Chinese chars in surface_ja to Japanese kanji
 */
export function postprocessUnresolvedCandidates(
  candidates: UnresolvedTerm[],
  characters?: Character[],
): UnresolvedTerm[] {
  const processed = candidates
    .flatMap(splitCompoundCandidate)
    .map(cleanSourceTextNoise)
    .filter((c) => !isNoiseUnresolvedCandidate(c.source_text))
    .map((c) => classifyEntityType(c, characters));

  const merged = mergePostprocessedCandidates(processed);

  const withSaveTarget = merged.map((t) => ({
    ...t,
    save_target: determineSaveTarget(t),
  }));

  // Generate search_text for all candidates, or regenerate if existing is bad
  const withSearchText = withSaveTarget.map((c) => {
    if (!c.search_text || looksBadSearchText(c.search_text)) {
      return { ...c, search_text: generateSearchTextForCandidate(c) };
    }
    return c;
  });

  // Normalize Chinese chars in surface_ja to Japanese kanji.
  // Skip terms that have a confirmed_surface (manual save or LLM-adopted)
  // to avoid overwriting user-verified data on re-analysis reload.
  return withSearchText.map((c) => {
    if (!c.surface_ja) return c;
    if (c.confirmed_surface) return c;
    return {
      ...c,
      surface_ja: normalizeChineseSurfaceToJapaneseKanji(c.surface_ja),
    };
  });
}
