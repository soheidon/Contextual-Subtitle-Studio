import { describe, it, expect } from "vitest";
import { buildDictionarySuggestionPrompt, parseDictionarySuggestionResponse } from "./dictionarySuggestion";

describe("buildDictionarySuggestionPrompt", () => {
  const baseParams = {
    translatedSrtText: "1: こんにちは、燕尋です。\n2: 阿蘇様、お待ちしておりました。",
    dramaTitleZh: "楚乔伝",
    dramaTitleEn: "Legend of Chu Qiao",
    dramaTitleJa: "楚喬伝",
    episode: "第5話",
    srtFilename: "S01E05_en.srt",
    existingGlossary: "",
    existingCharacters: "",
  };

  it("returns a non-empty string", () => {
    const prompt = buildDictionarySuggestionPrompt(baseParams);
    expect(prompt.length).toBeGreaterThan(0);
  });

  it("includes drama title info", () => {
    const prompt = buildDictionarySuggestionPrompt(baseParams);
    expect(prompt).toContain("楚乔伝");
    expect(prompt).toContain("Legend of Chu Qiao");
    expect(prompt).toContain("楚喬伝");
  });

  it("includes episode label from filename", () => {
    const prompt = buildDictionarySuggestionPrompt(baseParams);
    expect(prompt).toContain("エピソード");
  });

  it("includes JSON schema example", () => {
    const prompt = buildDictionarySuggestionPrompt(baseParams);
    expect(prompt).toContain('"version"');
    expect(prompt).toContain('"entries"');
    expect(prompt).toContain('"normalization_rules"');
  });

  it("includes existing glossary when provided", () => {
    const params = { ...baseParams, existingGlossary: "Yan Xun : 燕洵 : 燕洵" };
    const prompt = buildDictionarySuggestionPrompt(params);
    expect(prompt).toContain("既存用語集");
    expect(prompt).toContain("Yan Xun : 燕洵 : 燕洵");
  });

  it("includes existing characters when provided", () => {
    const params = { ...baseParams, existingCharacters: "Chu Qiao : 楚喬" };
    const prompt = buildDictionarySuggestionPrompt(params);
    expect(prompt).toContain("既存登場人物辞書");
    expect(prompt).toContain("Chu Qiao : 楚喬");
  });

  it("includes the translated SRT text", () => {
    const prompt = buildDictionarySuggestionPrompt(baseParams);
    expect(prompt).toContain("こんにちは、燕尋です。");
    expect(prompt).toContain("阿蘇様、お待ちしておりました。");
  });
});

describe("parseDictionarySuggestionResponse", () => {
  const validJson = JSON.stringify({
    version: 1,
    source: { work_title_zh: "楚乔伝", episode: "第5話", input_type: "translated_srt_review" },
    entries: [
      {
        category: "person",
        source_text: "Yan Xun",
        zh: "燕洵",
        ja: "燕洵",
        aliases: ["燕洵世子"],
        wrong_forms: ["燕尋", "燕旬"],
        apply_as: "exact",
        priority: 90,
        confidence: "high",
        reason: "主人公",
      },
    ],
    normalization_rules: [
      {
        category: "script_normalization",
        from: "蓝川族",
        to: "藍川族",
        apply_as: "substring",
        priority: 60,
        confidence: "high",
        reason: "簡体字→日本語漢字",
      },
    ],
    conflicts: [],
    ignored_items: [],
  });

  it("parses valid JSON response", () => {
    const result = parseDictionarySuggestionResponse(validJson);
    expect(result.version).toBe(1);
    expect(result.entries).toHaveLength(1);
    expect(result.entries[0].source_text).toBe("Yan Xun");
    expect(result.entries[0].ja).toBe("燕洵");
    expect(result.entries[0].wrong_forms).toEqual(["燕尋", "燕旬"]);
    expect(result.normalization_rules).toHaveLength(1);
    expect(result.normalization_rules[0].from).toBe("蓝川族");
  });

  it("handles code fence wrapping", () => {
    const withFence = "```json\n" + validJson + "\n```";
    const result = parseDictionarySuggestionResponse(withFence);
    expect(result.entries).toHaveLength(1);
  });

  it("handles code fence without json tag", () => {
    const withFence = "```\n" + validJson + "\n```";
    const result = parseDictionarySuggestionResponse(withFence);
    expect(result.entries).toHaveLength(1);
  });

  it("handles text before and after JSON", () => {
    const withText = "Here is the result:\n" + validJson + "\nHope this helps!";
    const result = parseDictionarySuggestionResponse(withText);
    expect(result.entries).toHaveLength(1);
  });

  it("throws on empty input", () => {
    expect(() => parseDictionarySuggestionResponse("")).toThrow();
    expect(() => parseDictionarySuggestionResponse("   ")).toThrow();
  });

  it("throws when no JSON object found", () => {
    expect(() => parseDictionarySuggestionResponse("just some text")).toThrow("JSONオブジェクト");
  });

  it("throws when entries array is missing", () => {
    const bad = JSON.stringify({ version: 1, source: {}, normalization_rules: [], conflicts: [], ignored_items: [] });
    expect(() => parseDictionarySuggestionResponse(bad)).toThrow("entries");
  });

  it("throws when normalization_rules array is missing", () => {
    const bad = JSON.stringify({ version: 1, source: {}, entries: [], conflicts: [], ignored_items: [] });
    expect(() => parseDictionarySuggestionResponse(bad)).toThrow("normalization_rules");
  });

  it("throws on invalid category", () => {
    const bad = JSON.stringify({
      version: 1,
      source: { work_title_zh: "", episode: "", input_type: "translated_srt_review" },
      entries: [{ category: "invalid_cat", source_text: "a", zh: "a", ja: "a", apply_as: "exact", priority: 50, confidence: "high", reason: "test" }],
      normalization_rules: [],
      conflicts: [],
      ignored_items: [],
    });
    expect(() => parseDictionarySuggestionResponse(bad)).toThrow("category");
  });

  it("throws on invalid confidence", () => {
    const bad = JSON.stringify({
      version: 1,
      source: { work_title_zh: "", episode: "", input_type: "translated_srt_review" },
      entries: [{ category: "person", source_text: "a", zh: "a", ja: "a", apply_as: "exact", priority: 50, confidence: "unknown", reason: "test" }],
      normalization_rules: [],
      conflicts: [],
      ignored_items: [],
    });
    expect(() => parseDictionarySuggestionResponse(bad)).toThrow("confidence");
  });

  it("throws on invalid apply_as", () => {
    const bad = JSON.stringify({
      version: 1,
      source: { work_title_zh: "", episode: "", input_type: "translated_srt_review" },
      entries: [{ category: "person", source_text: "a", zh: "a", ja: "a", apply_as: "fuzzy", priority: 50, confidence: "high", reason: "test" }],
      normalization_rules: [],
      conflicts: [],
      ignored_items: [],
    });
    expect(() => parseDictionarySuggestionResponse(bad)).toThrow("apply_as");
  });

  it("handles empty aliases and wrong_forms", () => {
    const json = JSON.stringify({
      version: 1,
      source: { work_title_zh: "", episode: "", input_type: "translated_srt_review" },
      entries: [{ category: "person", source_text: "a", zh: "a", ja: "a", apply_as: "exact", priority: 50, confidence: "high", reason: "test" }],
      normalization_rules: [],
      conflicts: [],
      ignored_items: [],
    });
    const result = parseDictionarySuggestionResponse(json);
    expect(result.entries[0].aliases).toEqual([]);
    expect(result.entries[0].wrong_forms).toEqual([]);
  });

  it("parses conflicts and ignored_items", () => {
    const json = JSON.stringify({
      version: 1,
      source: { work_title_zh: "", episode: "", input_type: "translated_srt_review" },
      entries: [],
      normalization_rules: [],
      conflicts: [{ source_text: "X", existing: {}, suggested: {}, reason: "duplicate" }],
      ignored_items: [{ text: "Y", reason: "title" }],
    });
    const result = parseDictionarySuggestionResponse(json);
    expect(result.conflicts).toHaveLength(1);
    expect(result.ignored_items).toHaveLength(1);
  });
});
