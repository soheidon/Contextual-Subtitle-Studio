import { describe, it, expect } from "vitest";
import {
  buildZhFallbackSearchKeys,
  findZhContextWide,
  type SubtitleEntry,
} from "./zhFallbackSearch";
import type { UnresolvedTerm, Character, GlossaryEntry } from "../types";

function makeTerm(source: string, overrides?: Partial<UnresolvedTerm>): UnresolvedTerm {
  return {
    source_text: source,
    surface_ja: "",
    term_type: "proper_noun",
    status: "unresolved",
    reason: "test",
    ...overrides,
  };
}

// ── buildZhFallbackSearchKeys ──────────────────────────────────────────

describe("buildZhFallbackSearchKeys", () => {
  it("returns zh_surface with can_auto_apply=true", () => {
    const term = makeTerm("Princess Consort Pingnan", {
      zh_surface: "萍南王妃",
    });
    const keys = buildZhFallbackSearchKeys(term, [], []);
    expect(keys).toContainEqual({
      key: "萍南王妃",
      source: "term_zh_surface",
      can_auto_apply: true,
    });
  });

  it("returns confirmed_surface with can_auto_apply=true", () => {
    const term = makeTerm("Commandery Princess Fu", {
      confirmed_surface: "芙郡主",
    });
    const keys = buildZhFallbackSearchKeys(term, [], []);
    expect(keys).toContainEqual({
      key: "芙郡主",
      source: "term_confirmed_surface",
      can_auto_apply: true,
    });
  });

  it("returns surface_ja with can_auto_apply=false", () => {
    const term = makeTerm("Prince Pingnan", {
      surface_ja: "萍南王",
    });
    const keys = buildZhFallbackSearchKeys(term, [], []);
    expect(keys).toContainEqual({
      key: "萍南王",
      source: "term_surface_ja",
      can_auto_apply: false,
    });
  });

  it("matches characters by exact english_name → can_auto_apply=true", () => {
    const term = makeTerm("Commandery Princess Fu");
    const characters: Character[] = [{
      id: "1",
      english_name: "Commandery Princess Fu",
      chinese_name: "芙郡主",
      japanese_name: "芙郡主",
      aliases: [],
      default_register: "formal",
    }];
    const keys = buildZhFallbackSearchKeys(term, characters, []);
    expect(keys).toContainEqual({
      key: "芙郡主",
      source: "characters",
      can_auto_apply: true,
    });
  });

  it("matches characters by alias → can_auto_apply=false", () => {
    const term = makeTerm("Fu");
    const characters: Character[] = [{
      id: "1",
      english_name: "Commandery Princess Fu",
      chinese_name: "芙郡主",
      japanese_name: "芙郡主",
      aliases: ["Fu"],
      default_register: "formal",
    }];
    const keys = buildZhFallbackSearchKeys(term, characters, []);
    expect(keys).toContainEqual({
      key: "芙郡主",
      source: "characters",
      can_auto_apply: false,
    });
  });

  it("matches glossary by exact source → can_auto_apply=true", () => {
    const term = makeTerm("Pingnan");
    const glossary: GlossaryEntry[] = [{
      source: "Pingnan",
      target: "萍南",
      type: "proper_noun",
      aliases: [],
    }];
    const keys = buildZhFallbackSearchKeys(term, [], glossary);
    expect(keys).toContainEqual({
      key: "萍南",
      source: "glossary",
      can_auto_apply: true,
    });
  });

  it("matches glossary by alias → can_auto_apply=false", () => {
    const term = makeTerm("PN");
    const glossary: GlossaryEntry[] = [{
      source: "Pingnan",
      target: "萍南",
      type: "proper_noun",
      aliases: ["PN"],
    }];
    const keys = buildZhFallbackSearchKeys(term, [], glossary);
    expect(keys).toContainEqual({
      key: "萍南",
      source: "glossary",
      can_auto_apply: false,
    });
  });

  it("dedups duplicate key strings, preferring can_auto_apply=true", () => {
    const term = makeTerm("Princess Consort Pingnan", {
      zh_surface: "萍南王妃",
      surface_ja: "萍南王妃", // same key
    });
    const keys = buildZhFallbackSearchKeys(term, [], []);
    // Both sources produce the same key "萍南王妃"
    const relevant = keys.filter(k => k.key === "萍南王妃");
    expect(relevant).toHaveLength(1);
    expect(relevant[0].can_auto_apply).toBe(true);
    expect(relevant[0].source).toBe("term_zh_surface");
  });

  it("returns empty for term with no Chinese fields and no dict matches", () => {
    const term = makeTerm("Unknown Entity");
    const keys = buildZhFallbackSearchKeys(term, [], []);
    expect(keys).toHaveLength(0);
  });

  it("uses search_text for dictionary matching", () => {
    const term = makeTerm("Princess Consort Pingnan", {
      search_text: "Pingnan",
    });
    const glossary: GlossaryEntry[] = [{
      source: "Pingnan",
      target: "萍南",
      type: "proper_noun",
      aliases: [],
    }];
    const keys = buildZhFallbackSearchKeys(term, [], glossary);
    expect(keys).toContainEqual({
      key: "萍南",
      source: "glossary",
      can_auto_apply: true,
    });
  });

  it("normalizes apostrophes and possessives in matching", () => {
    const term = makeTerm("Pingnan's");
    const glossary: GlossaryEntry[] = [{
      source: "Pingnan",
      target: "萍南",
      type: "proper_noun",
      aliases: [],
    }];
    const keys = buildZhFallbackSearchKeys(term, [], glossary);
    expect(keys).toContainEqual({
      key: "萍南",
      source: "glossary",
      can_auto_apply: true,
    });
  });
});

// ── findZhContextWide ─────────────────────────────────────────────────

function makeEntry(text: string, index: number): SubtitleEntry {
  return { text, index };
}

describe("findZhContextWide", () => {
  it("returns null for empty keys", () => {
    const entries = [makeEntry("她是芙郡主", 0)];
    expect(findZhContextWide([], entries)).toBeNull();
  });

  it("returns null for empty entries", () => {
    const keys = [{ key: "芙郡主", source: "characters" as const, can_auto_apply: true }];
    expect(findZhContextWide(keys, [])).toBeNull();
  });

  it("finds exact key match with can_auto_apply_surface=true", () => {
    const entries = [
      makeEntry("这是萍南王的领地", 0),
      makeEntry("她是芙郡主", 1),
    ];
    const keys = [{ key: "芙郡主", source: "characters" as const, can_auto_apply: true }];
    const result = findZhContextWide(keys, entries);
    expect(result).not.toBeNull();
    expect(result!.matched_line).toBe("她是芙郡主");
    expect(result!.matched_key).toBe("芙郡主");
    expect(result!.can_auto_apply_surface).toBe(true);
  });

  it("finds broad key match with can_auto_apply_surface=false", () => {
    const entries = [
      makeEntry("她是芙郡主", 0),
      makeEntry("参见萍南王", 1),
    ];
    const keys = [{ key: "萍南王", source: "term_surface_ja" as const, can_auto_apply: false }];
    const result = findZhContextWide(keys, entries);
    expect(result).not.toBeNull();
    expect(result!.can_auto_apply_surface).toBe(false);
  });

  it("returns null when no match found", () => {
    const entries = [
      makeEntry("她是芙郡主", 0),
      makeEntry("参见萍南王", 1),
    ];
    const keys = [{ key: "不存在", source: "characters" as const, can_auto_apply: true }];
    expect(findZhContextWide(keys, entries)).toBeNull();
  });

  it("returns first matching key when multiple keys match", () => {
    const entries = [
      makeEntry("她是芙郡主", 0),
      makeEntry("芙郡主参见萍南王", 1),
    ];
    const keys = [
      { key: "芙郡主", source: "characters" as const, can_auto_apply: true },
      { key: "萍南王", source: "term_surface_ja" as const, can_auto_apply: false },
    ];
    const result = findZhContextWide(keys, entries);
    // First key "芙郡主" should match first
    expect(result!.matched_key).toBe("芙郡主");
    expect(result!.matched_line).toBe("她是芙郡主");
  });

  it("respects maxLines for context window", () => {
    const entries = [
      makeEntry("line 0", 0),
      makeEntry("line 1", 1),
      makeEntry("target here", 2),
      makeEntry("line 3", 3),
      makeEntry("line 4", 4),
      makeEntry("line 5", 5),
      makeEntry("line 6", 6),
    ];
    const keys = [{ key: "target", source: "characters" as const, can_auto_apply: true }];
    const result = findZhContextWide(keys, entries, 3);
    expect(result).not.toBeNull();
    // Should have 3 lines: line 1, target here, line 3
    const lines = result!.context.split("\n");
    expect(lines).toHaveLength(3);
    expect(lines[0]).toBe("line 1");
    expect(lines[1]).toBe("target here");
    expect(lines[2]).toBe("line 3");
  });

  it("handles match at first entry (no preceding line)", () => {
    const entries = [
      makeEntry("target here", 0),
      makeEntry("line 1", 1),
    ];
    const keys = [{ key: "target", source: "characters" as const, can_auto_apply: true }];
    const result = findZhContextWide(keys, entries, 3);
    expect(result).not.toBeNull();
    expect(result!.context).toBe("target here\nline 1");
  });

  it("handles match at last entry (no following line)", () => {
    const entries = [
      makeEntry("line 0", 0),
      makeEntry("target here", 1),
    ];
    const keys = [{ key: "target", source: "characters" as const, can_auto_apply: true }];
    const result = findZhContextWide(keys, entries, 3);
    expect(result).not.toBeNull();
    expect(result!.context).toBe("line 0\ntarget here");
  });
});
