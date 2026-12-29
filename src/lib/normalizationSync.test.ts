import { describe, it, expect } from "vitest";
import { generateNormalizationRulesFromEntries, mergeNormalizationRules } from "./normalizationSync";
import type { DictionarySuggestionEntry, NormalizationRule } from "../types";

describe("generateNormalizationRulesFromEntries", () => {
  it("generates rules from wrong_forms", () => {
    const entries: DictionarySuggestionEntry[] = [
      {
        category: "person",
        source_text: "Yan Xun",
        zh: "燕洵",
        ja: "燕洵",
        aliases: [],
        wrong_forms: ["燕尋", "燕旬"],
        apply_as: "exact",
        priority: 90,
        confidence: "high",
        reason: "主人公",
      },
    ];
    const rules = generateNormalizationRulesFromEntries(entries);
    expect(rules).toHaveLength(2);
    expect(rules[0].from).toBe("燕尋");
    expect(rules[0].to).toBe("燕洵");
    expect(rules[0].apply_as).toBe("exact");
    expect(rules[0].priority).toBe(90);
    expect(rules[0].confidence).toBe("high");
  });

  it("skips entries without wrong_forms", () => {
    const entries: DictionarySuggestionEntry[] = [
      {
        category: "person",
        source_text: "Chu Qiao",
        zh: "楚乔",
        ja: "楚喬",
        aliases: [],
        wrong_forms: [],
        apply_as: "exact",
        priority: 90,
        confidence: "high",
        reason: "主人公",
      },
    ];
    const rules = generateNormalizationRulesFromEntries(entries);
    expect(rules).toHaveLength(0);
  });

  it("skips empty wrong_form strings", () => {
    const entries: DictionarySuggestionEntry[] = [
      {
        category: "person",
        source_text: "Test",
        zh: "测试",
        ja: "テスト",
        aliases: [],
        wrong_forms: ["", "  ", "valid"],
        apply_as: "exact",
        priority: 50,
        confidence: "medium",
        reason: "test",
      },
    ];
    const rules = generateNormalizationRulesFromEntries(entries);
    expect(rules).toHaveLength(1);
    expect(rules[0].from).toBe("valid");
  });
});

describe("mergeNormalizationRules", () => {
  const makeRule = (from: string, to: string, apply_as: "exact" | "substring" | "word_boundary" | "regex" = "exact", priority = 50): NormalizationRule => ({
    category: "script_normalization",
    from,
    to,
    apply_as,
    priority,
    confidence: "high",
    reason: "test",
  });

  it("adds new rules", () => {
    const existing: NormalizationRule[] = [];
    const incoming = [makeRule("a", "b")];
    const result = mergeNormalizationRules(existing, incoming);
    expect(result.added).toBe(1);
    expect(result.updated).toBe(0);
    expect(result.unchanged).toBe(0);
    expect(result.merged).toHaveLength(1);
  });

  it("does not duplicate by key (from+to+apply_as)", () => {
    const existing = [makeRule("a", "b", "exact")];
    const incoming = [makeRule("a", "b", "exact")];
    const result = mergeNormalizationRules(existing, incoming);
    expect(result.unchanged).toBe(1);
    expect(result.added).toBe(0);
    expect(result.merged).toHaveLength(1);
  });

  it("updates when incoming has higher priority", () => {
    const existing = [makeRule("a", "b", "exact", 30)];
    const incoming = [makeRule("a", "b", "exact", 80)];
    const result = mergeNormalizationRules(existing, incoming);
    expect(result.updated).toBe(1);
    expect(result.merged[0].priority).toBe(80);
  });

  it("keeps existing when same or higher priority", () => {
    const existing = [makeRule("a", "b", "exact", 90)];
    const incoming = [makeRule("a", "b", "exact", 50)];
    const result = mergeNormalizationRules(existing, incoming);
    expect(result.unchanged).toBe(1);
    expect(result.merged[0].priority).toBe(90);
  });

  it("treats different apply_as as different keys", () => {
    const existing = [makeRule("a", "b", "exact")];
    const incoming = [makeRule("a", "b", "substring")];
    const result = mergeNormalizationRules(existing, incoming);
    expect(result.added).toBe(1);
    expect(result.merged).toHaveLength(2);
  });

  it("handles mixed additions, updates, and unchanged", () => {
    const existing = [
      makeRule("a", "b", "exact", 90),  // unchanged (higher priority)
      makeRule("c", "d", "exact", 30),  // updated (lower priority)
    ];
    const incoming = [
      makeRule("a", "b", "exact", 50),  // lower → unchanged
      makeRule("c", "d", "exact", 80),  // higher → updated
      makeRule("e", "f", "exact", 50),  // new → added
    ];
    const result = mergeNormalizationRules(existing, incoming);
    expect(result.added).toBe(1);
    expect(result.updated).toBe(1);
    expect(result.unchanged).toBe(1);
    expect(result.merged).toHaveLength(3);
  });
});
