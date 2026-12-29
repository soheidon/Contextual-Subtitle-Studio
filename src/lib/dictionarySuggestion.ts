import type {
  DictionarySuggestionFile,
  DictionarySuggestionEntry,
  NormalizationRuleSuggestion,
  DictionarySuggestionCategory,
  SuggestionConfidence,
  DictionarySuggestionApplyAs,
} from "../types";
import { extractEpisodeFromFilename } from "./chatGptPaste";

// ---------------------------------------------------------------------------
// Prompt builder
// ---------------------------------------------------------------------------

export interface BuildDictionaryPromptParams {
  translatedSrtText: string;
  dramaTitleZh: string;
  dramaTitleEn: string;
  dramaTitleJa: string;
  episode: string; // episode label like "第5話"
  srtFilename: string;
  existingGlossary: string; // formatted glossary context
  existingCharacters: string; // formatted character context
}

/** Build the ChatGPT prompt for dictionary suggestion generation. */
export function buildDictionarySuggestionPrompt(params: BuildDictionaryPromptParams): string {
  const {
    translatedSrtText,
    dramaTitleZh,
    dramaTitleEn,
    dramaTitleJa,
    episode,
    srtFilename,
    existingGlossary,
    existingCharacters,
  } = params;

  const epInfo = extractEpisodeFromFilename(srtFilename);
  const episodeLabel = epInfo.episodeLabel || episode;

  let prompt = "";

  // System prompt
  prompt += `あなたは中国ドラマの日本語字幕翻訳者です。翻訳済みの日本語SRTをレビューし、翻訳品質を向上させるための辞書登録候補を提案してください。

以下の問題を重点的にチェックしてください：
- 固有名詞の誤変換（例: 阿楚→阿蘇, 燕洵→燕尋）
- 簡体字中国語の残存（例: 蓝川族→藍川族, 马→馬）
- 中国語の敬称・呼称の未翻訳（例: 哥哥, 姐姐, 陛下, 殿下）
- 表記揺れ（例: 大同行会 / 大同行會）
- 人名・地名・組織名の表記不統一

出力は厳密なJSON形式で返してください。

## カテゴリ定義

- proper_noun: 一般的な固有名詞
- person: 人名
- place: 地名
- organization: 組織名
- tribe: 部族名
- title: 称号・役職
- honorific: 敬称・呼称
- relationship_call: 関係呼称（例: 父王, 母妃）
- forbidden_translation: 翻訳禁止用語（固有名詞として残すべき英単語）
- style: 文体・表記統一（表記揺れの統一）

## apply_as 定義

- exact: from と完全一致する文字列が字幕本文内にあれば置換（句読点付きでも置換）
- substring: from を含む部分文字列をすべて置換（exactより広い）
- word_boundary: 英数字語境界を考慮した置換（日本語・中国語には使わない）
- regex: from を正規表現として扱う置換

## priority 定義

- 100-90: 最重要（人名・地名などの固有名詞）
- 89-70: 重要（組織名・部族名など）
- 69-50: 普通（称号・敬称など）
- 49-30: 補助的（表記統一など）
- 29-10: 参考（スタイル調整など）

## wrong_forms 定義

誤って使われている表記を配列で指定。各 wrong_form は翻訳後SRTで自動修正されます。
例: entry.ja="阿楚", wrong_forms=["阿蘇"] → 翻訳後SRTの "阿蘇" は "阿楚" に修正される

## ignored_items 定義

辞書化しないが検証対象からも外す項目。例: 作品タイトルそのもの、一般的なキャスト名

## 出力JSON形式

\`\`\`json
{
  "version": 1,
  "source": {
    "work_title_zh": "作品中文名",
    "episode": "第5話",
    "input_type": "translated_srt_review"
  },
  "entries": [
    {
      "category": "person",
      "source_text": "Yan Xun",
      "zh": "燕洵",
      "ja": "燕洵",
      "aliases": ["燕洵世子"],
      "wrong_forms": ["燕尋", "燕旬"],
      "apply_as": "exact",
      "priority": 90,
      "confidence": "high",
      "reason": "主人公。燕北の世子。"
    }
  ],
  "normalization_rules": [
    {
      "category": "script_normalization",
      "from": "蓝川族",
      "to": "藍川族",
      "apply_as": "substring",
      "priority": 60,
      "confidence": "high",
      "reason": "簡体字→日本語漢字への正規化"
    }
  ],
  "conflicts": [],
  "ignored_items": []
}
\`\`\`
`;

  // Title block
  prompt += `\n【作品情報】\n`;
  if (dramaTitleZh) prompt += `中文名: ${dramaTitleZh}\n`;
  if (dramaTitleEn) prompt += `英語名: ${dramaTitleEn}\n`;
  if (dramaTitleJa) prompt += `日本語名: ${dramaTitleJa}\n`;
  if (episodeLabel) prompt += `エピソード: ${episodeLabel}\n`;

  // Existing dictionaries
  if (existingGlossary) {
    prompt += `\n【既存用語集】（以下の用語は既に登録済みです。重複提案しないでください）\n${existingGlossary}\n`;
  }
  if (existingCharacters) {
    prompt += `\n【既存登場人物辞書】（以下の人物は既に登録済みです。重複提案しないでください）\n${existingCharacters}\n`;
  }

  // Translated SRT text
  prompt += `\n【翻訳済み日本語SRT】\n以下は翻訳済みの日本語字幕です。固有名詞の誤変換、簡体字残存、表記揺れなどをチェックしてください。\n\n`;
  prompt += translatedSrtText;

  prompt += `\n\n上記の翻訳済みSRTをレビューし、辞書登録候補をJSON形式で返してください。`;

  return prompt;
}

// ---------------------------------------------------------------------------
// JSON parser
// ---------------------------------------------------------------------------

const VALID_CATEGORIES: Set<string> = new Set([
  "proper_noun",
  "person",
  "place",
  "organization",
  "tribe",
  "title",
  "honorific",
  "relationship_call",
  "forbidden_translation",
  "style",
]);

const VALID_CONFIDENCES: Set<string> = new Set(["high", "medium", "low"]);

const VALID_APPLY_AS: Set<string> = new Set([
  "exact",
  "substring",
  "word_boundary",
  "regex",
]);

const REQUIRED_ENTRY_FIELDS = [
  "category",
  "source_text",
  "zh",
  "ja",
  "apply_as",
  "priority",
  "confidence",
  "reason",
];

const REQUIRED_RULE_FIELDS = [
  "category",
  "from",
  "to",
  "apply_as",
  "priority",
  "confidence",
  "reason",
];

/**
 * Parse a ChatGPT response string into a DictionarySuggestionFile.
 * Handles code fences, finds JSON boundaries, and validates the schema.
 */
export function parseDictionarySuggestionResponse(
  text: string,
): DictionarySuggestionFile {
  if (!text.trim()) {
    throw new Error("貼り付けられたテキストが空です。ChatGPTの回答を貼り付けてください。");
  }

  let raw = text.trim();

  // Strip markdown code fences
  const fenceMatch = raw.match(/```(?:json)?\s*\n?([\s\S]*?)```/);
  if (fenceMatch) {
    raw = fenceMatch[1].trim();
  } else if (raw.startsWith("```")) {
    const bodyStart = raw.indexOf("\n");
    if (bodyStart !== -1) {
      raw = raw.substring(bodyStart + 1).trim();
      const endFence = raw.lastIndexOf("```");
      if (endFence !== -1) {
        raw = raw.substring(0, endFence).trim();
      }
    }
  }

  // Find JSON object boundaries
  const firstBrace = raw.indexOf("{");
  if (firstBrace === -1) {
    throw new Error(
      "JSONオブジェクトが見つかりません。貼り付けたテキストにJSONが含まれているか確認してください。",
    );
  }

  // Find matching closing brace (string-aware)
  let depth = 0;
  let lastBrace = -1;
  for (let i = firstBrace; i < raw.length; i++) {
    if (raw[i] === "{" && !isInsideString(raw, i)) {
      depth++;
    } else if (raw[i] === "}" && !isInsideString(raw, i)) {
      depth--;
      if (depth === 0) {
        lastBrace = i;
        break;
      }
    }
  }

  if (lastBrace === -1) {
    throw new Error(
      "JSONの閉じ括弧が見つかりません。回答が途切れていないか確認してください。",
    );
  }

  const jsonText = raw.substring(firstBrace, lastBrace + 1);

  let parsed: unknown;
  try {
    parsed = JSON.parse(jsonText);
  } catch (e: unknown) {
    const msg = e instanceof Error ? e.message : String(e);
    throw new Error(`JSONの解析に失敗しました: ${msg}`);
  }

  return validateDictionarySuggestionFile(parsed);
}

function validateDictionarySuggestionFile(raw: unknown): DictionarySuggestionFile {
  if (typeof raw !== "object" || raw === null) {
    throw new Error("パース結果がオブジェクトではありません");
  }

  const obj = raw as Record<string, unknown>;

  // Check required top-level fields
  if (obj.version === undefined)
    throw new Error("version フィールドがありません");
  if (!obj.source || typeof obj.source !== "object")
    throw new Error("source フィールドがありません");
  if (!Array.isArray(obj.entries))
    throw new Error("entries 配列がありません");
  if (!Array.isArray(obj.normalization_rules))
    throw new Error("normalization_rules 配列がありません");
  if (!Array.isArray(obj.conflicts))
    throw new Error("conflicts 配列がありません");
  if (!Array.isArray(obj.ignored_items))
    throw new Error("ignored_items 配列がありません");

  const file: DictionarySuggestionFile = {
    version: obj.version as number,
    source: obj.source as DictionarySuggestionFile["source"],
    entries: [],
    normalization_rules: [],
    conflicts: obj.conflicts as DictionarySuggestionFile["conflicts"],
    ignored_items: obj.ignored_items as DictionarySuggestionFile["ignored_items"],
  };

  // Validate entries
  for (let i = 0; i < (obj.entries as unknown[]).length; i++) {
    const e = (obj.entries as unknown[])[i];
    file.entries.push(validateEntry(e, i));
  }

  // Validate normalization_rules
  for (let i = 0; i < (obj.normalization_rules as unknown[]).length; i++) {
    const r = (obj.normalization_rules as unknown[])[i];
    file.normalization_rules.push(validateRule(r, i));
  }

  return file;
}

function validateEntry(
  raw: unknown,
  idx: number,
): DictionarySuggestionEntry {
  if (typeof raw !== "object" || raw === null) {
    throw new Error(`entries[${idx}] がオブジェクトではありません`);
  }

  const e = raw as Record<string, unknown>;

  // Check required fields
  for (const field of REQUIRED_ENTRY_FIELDS) {
    if (e[field] === undefined) {
      throw new Error(`entries[${idx}].${field} がありません`);
    }
  }

  const category = String(e.category);
  if (!VALID_CATEGORIES.has(category)) {
    throw new Error(
      `entries[${idx}].category が不正です: "${category}"。有効値: ${[...VALID_CATEGORIES].join(", ")}`,
    );
  }

  const confidence = String(e.confidence);
  if (!VALID_CONFIDENCES.has(confidence)) {
    throw new Error(
      `entries[${idx}].confidence が不正です: "${confidence}"。有効値: high, medium, low`,
    );
  }

  const applyAs = String(e.apply_as);
  if (!VALID_APPLY_AS.has(applyAs)) {
    throw new Error(
      `entries[${idx}].apply_as が不正です: "${applyAs}"。有効値: exact, substring, word_boundary, regex`,
    );
  }

  if (typeof e.priority !== "number") {
    throw new Error(
      `entries[${idx}].priority が数値ではありません: "${String(e.priority)}"`,
    );
  }

  return {
    category: category as DictionarySuggestionCategory,
    source_text: String(e.source_text),
    zh: String(e.zh),
    ja: String(e.ja),
    aliases: Array.isArray(e.aliases) ? e.aliases.map(String) : [],
    wrong_forms: Array.isArray(e.wrong_forms) ? e.wrong_forms.map(String) : [],
    apply_as: applyAs as DictionarySuggestionApplyAs,
    priority: e.priority as number,
    confidence: confidence as SuggestionConfidence,
    reason: String(e.reason),
  };
}

function validateRule(
  raw: unknown,
  idx: number,
): NormalizationRuleSuggestion {
  if (typeof raw !== "object" || raw === null) {
    throw new Error(`normalization_rules[${idx}] がオブジェクトではありません`);
  }

  const r = raw as Record<string, unknown>;

  for (const field of REQUIRED_RULE_FIELDS) {
    if (r[field] === undefined) {
      throw new Error(`normalization_rules[${idx}].${field} がありません`);
    }
  }

  const confidence = String(r.confidence);
  if (!VALID_CONFIDENCES.has(confidence)) {
    throw new Error(
      `normalization_rules[${idx}].confidence が不正です: "${confidence}"`,
    );
  }

  const applyAs = String(r.apply_as);
  if (!VALID_APPLY_AS.has(applyAs)) {
    throw new Error(
      `normalization_rules[${idx}].apply_as が不正です: "${applyAs}"`,
    );
  }

  return {
    category: "script_normalization",
    from: String(r.from),
    to: String(r.to),
    apply_as: applyAs as DictionarySuggestionApplyAs,
    priority: r.priority as number,
    confidence: confidence as SuggestionConfidence,
    reason: String(r.reason),
  };
}

function isInsideString(text: string, pos: number): boolean {
  let inString = false;
  let stringChar = "";
  for (let i = 0; i < pos; i++) {
    const ch = text[i];
    if (!inString) {
      if (ch === '"' || ch === "'") {
        inString = true;
        stringChar = ch;
      }
    } else {
      if (ch === "\\" && i + 1 < pos) {
        i++;
      } else if (ch === stringChar) {
        inString = false;
        stringChar = "";
      }
    }
  }
  return inString;
}
