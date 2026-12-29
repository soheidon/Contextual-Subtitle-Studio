export interface SubtitleEntry {
  index: number;
  start: string;
  end: string;
  text: string;
}

export interface AddressForm {
  source: string;   // English (e.g. "Lord Zhan")
  zh: string;       // Chinese surface (e.g. "詹大人")
  ja: string;       // Japanese surface (e.g. "詹大人")
  type: "honorific" | "title_full" | "nickname" | "alternate_name";
}

export interface Character {
  id: string;
  english_name: string;
  chinese_name?: string;
  japanese_name: string;
  aliases: string[];
  address_forms?: AddressForm[];
  role?: string;
  status?: string;
  gender?: string;
  default_register: string;
  speech_style?: string;
  notes?: string;
}

export interface GlossaryEntry {
  source: string;
  target: string;
  type: string;
  notes?: string;
  aliases?: string[];
  status?: string;
  confidence?: string;
  evidence_urls?: string[];
}

export interface ProviderConfig {
  provider: string;
  base_url: string;
  api_key: string;
  model: string;
  thinking?: string;
}

export type ModelTier = "pro" | "flash";
export type TranslationModelTier = "provider_default" | "pro" | "flash";
export type ThinkingMode = "enabled" | "disabled" | "auto";

export interface EnvVarInfo {
  name: string;
  value: string;
  masked: string;
}

export interface ProviderPreset {
  provider: string;
  base_url: string;
  pro_model: string;
  flash_model: string;
  default_tier: ModelTier;
  supports_thinking: boolean;
  default_thinking: ThinkingMode;
}

export interface ActiveEnvVarInfo {
  name: string | null;
  has_key: boolean;
  provider: string | null;
  base_url: string | null;
  model: string | null;
  pro_model?: string | null;
  flash_model?: string | null;
  default_tier?: ModelTier | null;
}

export interface TranslationConfig {
  max_chars_per_line: number;
  max_lines_per_subtitle: number;
  style: string;
  avoid_gendered_speech: boolean;
  model_tier?: TranslationModelTier;
}

export interface LlmTaskModelSettings {
  synopsis_generation: ModelTier;
  scene_detection: ModelTier;
  scene_context_analysis: ModelTier;
  proper_noun_confirmation: ModelTier;
  subtitle_translation: ModelTier;
  lightweight_cleanup: ModelTier;
  kanji_correction: ModelTier;
  zh_context_disambiguation: ModelTier;
}

export interface ProjectConfig {
  project: ProjectInfo;
  translation: TranslationSettings;
}

export interface ProjectInfo {
  name: string;
  title?: string;
  episode?: number;
  source_language: string;
  target_language: string;
  base_dir: string;
}

export interface TranslationSettings {
  style: string;
  avoid_gendered_speech: boolean;
  preserve_srt_timing: boolean;
  max_chars_per_line: number;
  max_lines_per_subtitle: number;
}

export interface ProjectSummary {
  name: string;
  base_dir: string;
  is_open: boolean;
}

export interface ValidationIssue {
  index: number;
  issue_type: string;
  severity: string;
  message: string;
  source_text: string;
  translation: string;
  suggestion?: string;
  scene_index?: number;
  subtitle_index?: number;
  subtitle_number?: number;
  start_time?: string;
  end_time?: string;
  detected_fragment?: string;
}

export interface TranslationResult {
  entries: SubtitleEntry[];
  issues: ValidationIssue[];
}

export interface TranslationProgress {
  phase: string;
  current_scene: number;
  total_scenes: number;
  current_entry_count: number;
  total_entry_count: number;
  detail: string;
}

// ---------------------------------------------------------------------------
// Scraper types (mirrors Rust scraper/mod.rs)
// ---------------------------------------------------------------------------

export interface TmdbSearchResult {
  tmdb_id: number;
  title: string;
  original_title: string | null;
  media_type: string;
  year: string | null;
  overview: string | null;
}

export type ScrapeSource =
  | "MyDramaList"
  | "TvMao"
  | "Douban"
  | "Tmdb"
  | { Other: string };

export interface ScrapedCharacter {
  source_id: string;
  character_name: string;
  actor_name: string | null;
  role_type: string | null;
  aliases: string[];
}

export interface DramaInfo {
  title: string;
  synopsis: string;
  source: "douban" | "mdl" | "tmdb";
}

export interface DramaMetadata {
  drama_title: string | null;
  douban_url: string | null;
  tmdb_url: string | null;
  imdb_url?: string | null; // 旧互換
  search_title_zh?: string | null;
  search_title_en?: string | null;
  search_year?: string | null;
  updated_at: string | null;
}

export interface DramaInfoBundle {
  metadata: DramaMetadata | null;
  synopsis_douban: string | null;
  synopsis_tmdb: string | null;
  synopsis_imdb?: string | null; // 旧互換
  cast_douban: PastedEntry[] | null;
  cast_tmdb: PastedEntry[] | null;
  cast_imdb?: PastedEntry[] | null; // 旧互換
  cast_mdl: PastedEntry[] | null;
  character_dict: CharacterDict | null;
  synopsis_summary: SynopsisSummary | null;
  merged_cast: MergedCastEntry[] | null;
}

export interface ScrapeResult {
  source: ScrapeSource;
  url: string;
  page_title: string | null;
  drama_title: string | null;
  synopsis: string | null;
  characters: ScrapedCharacter[];
  saved_html_path: string | null;
}

// ---------------------------------------------------------------------------
// Merge types (mirrors Rust merge/mod.rs)
// ---------------------------------------------------------------------------

export type FieldSource =
  | "MyDramaList"
  | "TvMao"
  | "Douban"
  | { Other: string }
  | "User"
  | "Inferred"
  | "Unknown";

export interface FieldWithSource<T> {
  value: T;
  source: FieldSource;
  user_edited: boolean;
  locked: boolean;
}

export type MatchStatus =
  | "AutoMatched"
  | "Candidate"
  | "NeedsReview"
  | "UnmatchedMdl"
  | "UnmatchedCn";

export interface SourceIds {
  mydramalist: string | null;
  tvmao: string | null;
  douban: string | null;
  other: string | null;
}

export interface MergedCharacter {
  match_status: MatchStatus;
  english_name: FieldWithSource<string | null>;
  chinese_name: FieldWithSource<string | null>;
  japanese_name: FieldWithSource<string>;
  aliases: string[];
  actor_name: FieldWithSource<string | null>;
  role_type: FieldWithSource<string | null>;
  gender: string | null;
  confidence: number;
  match_reasons: string[];
  source_ids: SourceIds;
  needs_review: boolean;
  review_note: string | null;
  source_urls: string[];
}

// ---------------------------------------------------------------------------
// Character dict builder types
// ---------------------------------------------------------------------------

export interface PastedEntry {
  actor_name: string;
  character_name: string;
  role_type: string | null;
  source: "MyDramaList" | "Douban" | "Unknown" | "Tmdb" | "MdlHtml";
}

export interface ActorNames {
  chinese: string | null;
  english: string;
}

export interface RoleNames {
  chinese: string | null;
  english: string | null;
  japanese_kanji: string;
  japanese_reading: string;
}

export interface SourceFlags {
  douban: boolean;
  tvmao: boolean;
  d_addicts: boolean;
  mdl_paste: boolean;
  tmdb: boolean;
  imdb?: boolean; // 旧互換（古い保存データ用）
}

export type MatchDetail = "ExactPinyin" | "PartialPinyin" | "SingleSource" | "Inferred" | "NameVariantExact" | "NameVariantReversed";

export interface CharacterDictEntry {
  actor: ActorNames;
  role: RoleNames;
  source_flags: SourceFlags;
  confidence: number;
  match_detail: MatchDetail;
  ja_kanji_source?: string; // "llm" | "manual" | "pending_llm"
}

/** Keyed by actor English name (snake_case). */
export type CharacterDict = Record<string, CharacterDictEntry>;

export interface ConfidenceBreakdown {
  high: number;
  medium: number;
  low: number;
}

export interface DuplicateInfo {
  field: string;
  value: string;
  keys: string[];
}

export interface QualityReport {
  total_entries: number;
  missing_actor_cn: number;
  missing_actor_en: number;
  missing_role_cn: number;
  missing_role_en: number;
  missing_role_jp_kana: number;
  confidence_breakdown: ConfidenceBreakdown;
  duplicates: DuplicateInfo[];
}

// ---------------------------------------------------------------------------
// Synopsis summary
// ---------------------------------------------------------------------------

export interface ProperNoun {
  chinese: string;
  english: string;
  japanese_kanji: string;
  ja_kanji_source?: string;        // "llm" | "manual" | "pending_llm"
  ja_kanji_confidence?: number | null;
  ja_kanji_reason?: string | null;
}

export interface SynopsisFaction {
  name: string;
  description: string;
}

export interface SynopsisCharacter {
  name: string;
  name_zh: string;
  description: string;
}

export interface SynopsisRelationship {
  source: string;
  target: string;
  description: string;
}

export interface SynopsisSummary {
  human_summary_ja: string;
  /** Short translation context memo (150-300 chars, max 500) for subtitle translation API */
  translation_context_short_ja: string;
  /** Longer Markdown context (optional, for reference) */
  llm_context_markdown?: string | null;
  proper_nouns: ProperNoun[];
  work_type?: string | null;
  setting?: string | null;
  factions?: SynopsisFaction[];
  characters?: SynopsisCharacter[];
  relationships?: SynopsisRelationship[];
  central_conflict?: string | null;
  translation_guidelines?: string[];
}

export interface MergedCastEntry {
  actor_zh: string;
  actor_en_douban: string | null;
  actor_en_matched: string;
  character_zh: string;
  character_en: string | null;
  source_en: string;
  role_jp?: string; // deprecated — use character_ja_kanji
  character_ja_kanji: string;
  character_ja_kanji_source?: string; // "rule" | "llm" | "manual" | ""
  character_ja_kanji_confidence?: number | null;
  character_ja_kanji_note?: string | null;
  confidence: number;
  match_reason: string;
  alt_character_en: string;
}

// ---------------------------------------------------------------------------
// Character name aliases (for subtitle replacement dictionary)
// ---------------------------------------------------------------------------

export type AliasType =
  | "full_zh"
  | "full_en"
  | "surname_zh"
  | "surname_en"
  | "given_zh"
  | "given_en";

export interface CharacterAlias {
  source_text: string;
  target_text: string;
  type: AliasType;
  character_zh: string;
  character_en: string;
  character_ja_kanji: string;
  enabled: boolean;
  ambiguous: boolean;
  note: string | null;
}

// ---------------------------------------------------------------------------
// MDL WebView DOM extraction
// ---------------------------------------------------------------------------

export interface MdlExtractResult {
  title: string | null;
  synopsis: string | null;
  entries: PastedEntry[];
}

export interface ServiceSettings {
  tmdb_env_var_name: string;
  tmdb_base_url: string;
  srt_en_pattern: string;
  splash_enabled: boolean;
  splash_duration_ms: number;
}

export interface SrtFileEntry {
  path: string;
  name: string;
  zh_path?: string;
  zh_name?: string;
}

// ---------------------------------------------------------------------------
// SRT Analysis (LLM-powered: 2.1, 2.2, 2.3)
// ---------------------------------------------------------------------------

export type CandidateReviewAction = "keep" | "remove" | "replace" | "review";

export interface WebTermResolution {
  source_text: string;
  action?: CandidateReviewAction;
  suggested_source_text?: string | null;
  surface_ja: string;
  candidate_zh: string | null;
  candidate_ja: string | null;
  confidence: "high" | "medium" | "low" | "none";
  evidence_summary: string;
  evidence_urls: string[];
  status: "candidate_found" | "not_found" | "error" | "found" | "uncertain";
  source?: "web" | "gemini" | "openai" | "chatgpt";
  alternatives?: string[];
  evidence?: EvidenceItem[];
  reason?: string;
  normalized_source_text?: string | null;
  is_proper_noun?: boolean;
  term_type?: string;
  evidence_strength?: "direct" | "indirect" | "none";
  match_judgment?: "exact" | "probable" | "weak" | "not_found";
  needs_human_review?: boolean;
  confidence_reason?: string;
}

export interface EvidenceItem {
  title: string;
  url: string;
  quote: string;
}

export interface BatchTermRequest {
  source_text: string;
  surface_ja: string;
  aliases?: string[];
}

export type EntityType =
  | "person_name"      // bare name without title prefix (Zhan Zi Yu, Chu Qiao)
  | "titled_person"    // name with title prefix (Prince Pingnan, Lady Dingguo)
  | "honorific"        // short title + surname match (Lord Zhan → Zhan Zi Yu)
  | "title_full"       // full title + full name match (Grand Chamberlain Zhan Zi Yu)
  | "character_alias"  // alias/nickname matching a known character (Chun Er → Zhao Chun'er)
  | "place"            // location with place suffix (Qingshan House, Yanbei City)
  | "organization"     // group with org suffix (Northwest Army, Heixiong Tribe)
  | "role_title"       // standalone title word only (Physician, Guard, Greetings)
  | "object"           // physical object (Dragon Sword, Jade Seal)
  | "medicine"         // medicine/poison (Heartbreak Poison)
  | "unknown";         // cannot classify

export type SaveTarget = "characters" | "glossary" | "pending" | "skip";

export interface UnresolvedTerm {
  source_text: string;
  surface_ja: string;
  term_type: string;
  status: string;
  reason: string;
  webResult?: WebTermResolution;
  adopted?: boolean;
  source?: string;           // "synopsis" | "srt_body" | "srt_body+synopsis"
  occurrence_count?: number;
  alias_candidate?: boolean; // true when the term looks like a character alias (e.g. "Qiao Qiao")
  search_text?: string;      // source_text with generic suffix stripped for search (e.g. "Zhenhuang" from "Zhenhuang City")
  generic_suffix?: string;   // detected generic English suffix (e.g. "City", "River")
  aliases?: string[];        // search aliases: [full_source_text, search_text, ...] (deduplicated)
  confirmed_surface?: string; // confirmed kanji notation for glossary output
  first_time?: string;       // earliest SRT timestamp where this term appears (e.g. "00:03:45,123")
  zh_context?: string;       // Chinese subtitle text around first_time from paired zh SRT (raw search context)
  zh_surface?: string;       // simplified Chinese term selected from zh_context (before Japanese conversion)

  // Post-processing metadata (added by unresolvedPostprocess.ts)
  original_source_text?: string;    // original source_text before any normalization (preserves first value)
  candidate_kind?: string;          // "title_person" | "person_or_title"
  split_from?: string;              // original source_text when split from a compound
  needs_zh_confirmation?: boolean;  // true when has title prefix and should get Chinese context
  normalization_note?: string;      // human-readable note about what post-processing did
  skip_reason?: string;             // reason zh context lookup was skipped (e.g. "disambig_no_selected")

  // Entity classification (heuristic, pre-AI; added by unresolvedPostprocess.ts)
  entity_type?: EntityType;       // heuristic entity classification from source_text
  save_target?: SaveTarget;       // derived save destination (display only; save routing is future work)
  reversed_character_id?: string; // character id this term links to (set during honorific/title_full/character_alias classification)
}

export interface ZhDisambiguationRequest {
  source_text: string;
  zh_context: string;
}

export interface ZhDisambiguationResponse {
  source_text: string;
  selected: string | null;
  extracted?: string | null;
}

export interface SrtSynopsisResult {
  synopsis_ja: string;
  detected_characters: string[];
  term_variants: TermVariantEntry[];
  unresolved_terms: UnresolvedTerm[];
}

export interface TermVariantEntry {
  variants: string[];
  canonical: string | null;
  status: "needs_review" | "resolved" | "";
  reason: string;
}

export interface DetectedScene {
  scene_index: number;
  title: string;
  start_entry_index: number;
  end_entry_index: number;
  entry_count: number;
  reason: string;
}

export interface SceneDetectionResult {
  scenes: DetectedScene[];
}

export interface SceneContextResult {
  scene_index: number;
  context_ja: string;
  hierarchy: string | null;
  gender_notes: string[];
}

export interface KatakanaKanjiMap {
  katakana: string;
  kanji: string | null;
  status: "resolved" | "unresolved" | "";
  confidence?: "high" | "medium" | "low" | null;
  reason: string;
  original_text: string;
}

export interface SrtAnalysisFile {
  srt_path: string;
  srt_name: string;
  base_dir?: string;
  synopsis: SrtSynopsisResult | null;
  scene_detection: SceneDetectionResult | null;
  scene_contexts: SceneContextResult[];
  katakana_map: KatakanaKanjiMap[];
  term_variants: TermVariantEntry[];
  unresolved_terms: UnresolvedTerm[];
  adopted_terms?: GlossaryEntry[];
  translation_prompt?: string | null;
}

export interface TranslationReadiness {
  srt_path: string;
  has_analysis: boolean;
  has_translation_prompt: boolean;
  has_jp_srt: boolean;
  can_translate: boolean;
}

// ---------------------------------------------------------------------------
// Drama search types
// ---------------------------------------------------------------------------

export interface SearchCandidate {
  url: string;
  title: string;
  year: string | null;
  confidence: number;
  reason: string;
}

export interface DramaSearchQuery {
  title_zh: string;
  title_en: string;
  aliases: string[];
  year: string | null;
}

export interface ResolvedProviderSettings {
  base_url: string;
  model: string;
  pro_model: string;
  flash_model: string;
  default_tier: ModelTier;
  supports_thinking: boolean;
  thinking: string;
}

export interface MdlPageInfo {
  url: string;
  title: string;
  body_preview: string;
  has_tauri: boolean;
  body_length: number;
}

// ---------------------------------------------------------------------------
// Dictionary suggestion generation & import
// ---------------------------------------------------------------------------

export type DictionarySuggestionCategory =
  | "proper_noun" | "person" | "place" | "organization" | "tribe"
  | "title" | "honorific" | "relationship_call"
  | "forbidden_translation" | "style";

export type DictionarySuggestionApplyAs = "exact" | "substring" | "word_boundary" | "regex";
export type SuggestionConfidence = "high" | "medium" | "low";

export interface DictionarySuggestionEntry {
  category: DictionarySuggestionCategory;
  source_text: string;
  zh: string;
  ja: string;
  aliases: string[];
  wrong_forms: string[];
  apply_as: DictionarySuggestionApplyAs;
  priority: number;
  confidence: SuggestionConfidence;
  reason: string;
}

export interface NormalizationRuleSuggestion {
  category: "script_normalization";
  from: string;
  to: string;
  apply_as: DictionarySuggestionApplyAs;
  priority: number;
  confidence: SuggestionConfidence;
  reason: string;
}

export interface DictionaryConflict {
  source_text: string;
  existing: Record<string, unknown>;
  suggested: Record<string, unknown>;
  reason: string;
}

export interface IgnoredDictionaryItem {
  text: string;
  reason: string;
}

export interface DictionarySuggestionFile {
  version: number;
  source: { work_title_zh: string; episode: string; input_type: "translated_srt_review" };
  entries: DictionarySuggestionEntry[];
  normalization_rules: NormalizationRuleSuggestion[];
  conflicts: DictionaryConflict[];
  ignored_items: IgnoredDictionaryItem[];
}

/** 保存・適用用の正規化ルール型（ChatGPT提案 + wrong_forms自動生成の両方に対応） */
export interface NormalizationRule {
  category: string;
  from: string;
  to: string;
  apply_as: "exact" | "substring" | "word_boundary" | "regex";
  priority: number;
  confidence?: "high" | "medium" | "low";
  reason?: string;
  created_at?: string;
}

export interface ChangeRecord {
  index: number;
  from: string;
  to: string;
  rule_category: string;
}
