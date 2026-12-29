import { describe, it, expect } from "vitest";
import {
  stripTitlePrefix,
  matchNameToCharacter,
  classifyTitledPerson,
  detectCharacterAlias,
} from "./characterMatching";
import type { Character, UnresolvedTerm } from "../types";

function makeChar(overrides?: Partial<Character>): Character {
  return {
    id: "zhan_zi_yu",
    english_name: "Zhan Zi Yu",
    chinese_name: "詹子瑜",
    japanese_name: "詹子瑜",
    aliases: [],
    default_register: "neutral",
    ...overrides,
  };
}

function makeTerm(
  source: string,
  overrides?: Partial<UnresolvedTerm>,
): UnresolvedTerm {
  return {
    source_text: source,
    surface_ja: "",
    term_type: "proper_noun",
    status: "unresolved",
    reason: "test",
    entity_type: "titled_person",
    ...overrides,
  };
}

// ---------------------------------------------------------------------------
// stripTitlePrefix
// ---------------------------------------------------------------------------

describe("stripTitlePrefix", () => {
  it('strips "Lord" from "Lord Zhan"', () => {
    expect(stripTitlePrefix("Lord Zhan")).toEqual({
      title: "Lord",
      namePart: "Zhan",
    });
  });

  it('strips "Prince" from "Prince Pingnan"', () => {
    expect(stripTitlePrefix("Prince Pingnan")).toEqual({
      title: "Prince",
      namePart: "Pingnan",
    });
  });

  it('strips "Grand Chamberlain" from "Grand Chamberlain Zhan Zi Yu"', () => {
    expect(stripTitlePrefix("Grand Chamberlain Zhan Zi Yu")).toEqual({
      title: "Grand Chamberlain",
      namePart: "Zhan Zi Yu",
    });
  });

  it("returns null for plain name without title", () => {
    expect(stripTitlePrefix("Zhan Zi Yu")).toBeNull();
  });

  it("returns null for empty string", () => {
    expect(stripTitlePrefix("")).toBeNull();
  });

  it("is case-insensitive", () => {
    expect(stripTitlePrefix("lord zhan")).toEqual({
      title: "Lord",
      namePart: "zhan",
    });
  });
});

// ---------------------------------------------------------------------------
// matchNameToCharacter
// ---------------------------------------------------------------------------

describe("matchNameToCharacter", () => {
  const zhanZiYu = makeChar();
  const zhanCheng = makeChar({
    id: "zhan_cheng",
    english_name: "Zhan Cheng",
    chinese_name: "詹成",
    japanese_name: "詹成",
  });
  const chuQiao = makeChar({
    id: "chu_qiao",
    english_name: "Chu Qiao",
    chinese_name: "楚乔",
    japanese_name: "楚喬",
    aliases: ["Qiao", "Xing'er"],
  });

  it("matches english_name full", () => {
    expect(matchNameToCharacter("Zhan Zi Yu", [zhanZiYu])?.id).toBe(
      "zhan_zi_yu",
    );
  });

  it("matches aliases", () => {
    expect(matchNameToCharacter("Xing'er", [chuQiao])?.id).toBe("chu_qiao");
  });

  it("matches chinese_name", () => {
    expect(matchNameToCharacter("詹子瑜", [zhanZiYu])?.id).toBe("zhan_zi_yu");
  });

  it("matches japanese_name", () => {
    expect(matchNameToCharacter("楚喬", [chuQiao])?.id).toBe("chu_qiao");
  });

  it("matches surname when exactly one character has it", () => {
    expect(matchNameToCharacter("Zhan", [zhanZiYu, chuQiao])?.id).toBe(
      "zhan_zi_yu",
    );
  });

  it("returns null when surname matches multiple characters", () => {
    expect(matchNameToCharacter("Zhan", [zhanZiYu, zhanCheng])).toBeNull();
  });

  it("returns null for no match", () => {
    expect(matchNameToCharacter("Unknown", [zhanZiYu])).toBeNull();
  });

  it("returns null for empty namePart", () => {
    expect(matchNameToCharacter("", [zhanZiYu])).toBeNull();
  });

  it("returns null for empty characters array", () => {
    expect(matchNameToCharacter("Zhan Zi Yu", [])).toBeNull();
  });

  it("full match takes priority over surname match", () => {
    // "Zhan Cheng" fully matches zhanCheng.english_name, not just surname
    const result = matchNameToCharacter("Zhan Cheng", [zhanZiYu, zhanCheng]);
    expect(result?.id).toBe("zhan_cheng");
  });
});

// ---------------------------------------------------------------------------
// classifyTitledPerson
// ---------------------------------------------------------------------------

describe("classifyTitledPerson", () => {
  const zhanZiYu = makeChar();
  const zhanCheng = makeChar({
    id: "zhan_cheng",
    english_name: "Zhan Cheng",
    chinese_name: "詹成",
    japanese_name: "詹成",
  });

  it('classifies "Lord Zhan" as honorific when surname matches uniquely', () => {
    const result = classifyTitledPerson(
      makeTerm("Lord Zhan"),
      [zhanZiYu],
    );
    expect(result.entity_type).toBe("honorific");
    expect(result.reversed_character_id).toBe("zhan_zi_yu");
  });

  it('classifies "Grand Chamberlain Zhan Zi Yu" as title_full (full name + honorific-pattern title)', () => {
    const result = classifyTitledPerson(
      makeTerm("Grand Chamberlain Zhan Zi Yu"),
      [zhanZiYu],
    );
    expect(result.entity_type).toBe("title_full");
    expect(result.reversed_character_id).toBe("zhan_zi_yu");
  });

  it('keeps "Prince Pingnan" as titled_person when namePart does not match', () => {
    const result = classifyTitledPerson(
      makeTerm("Prince Pingnan"),
      [zhanZiYu],
    );
    expect(result.entity_type).toBe("titled_person");
    expect(result.reversed_character_id).toBeUndefined();
  });

  it("returns term unchanged when no title prefix detected", () => {
    const term = makeTerm("Zhan Zi Yu", { entity_type: "titled_person" });
    const result = classifyTitledPerson(term, [zhanZiYu]);
    expect(result).toBe(term); // same reference, unchanged
  });

  it("returns term unchanged when no character matches", () => {
    const result = classifyTitledPerson(makeTerm("Lord Unknown"), [zhanZiYu]);
    expect(result.entity_type).toBe("titled_person");
    expect(result.reversed_character_id).toBeUndefined();
  });

  it("returns term unchanged when surname is ambiguous", () => {
    const result = classifyTitledPerson(
      makeTerm("Lord Zhan"),
      [zhanZiYu, zhanCheng],
    );
    expect(result.entity_type).toBe("titled_person");
    expect(result.reversed_character_id).toBeUndefined();
  });
});

// ---------------------------------------------------------------------------
// detectCharacterAlias
// ---------------------------------------------------------------------------

describe("detectCharacterAlias", () => {
  const chuQiao = makeChar({
    id: "chu_qiao",
    english_name: "Chu Qiao",
    chinese_name: "楚乔",
    japanese_name: "楚喬",
    aliases: ["Qiao", "Xing'er"],
  });

  it("classifies alias_candidate matching a character", () => {
    const result = detectCharacterAlias(
      makeTerm("Xing'er", { term_type: "alias_candidate", entity_type: undefined }),
      [chuQiao],
    );
    expect(result.entity_type).toBe("character_alias");
    expect(result.reversed_character_id).toBe("chu_qiao");
  });

  it("returns unchanged when alias_candidate does not match", () => {
    const term = makeTerm("UnknownAlias", {
      term_type: "alias_candidate",
      entity_type: undefined,
    });
    const result = detectCharacterAlias(term, [chuQiao]);
    expect(result.entity_type).toBeUndefined();
    expect(result.reversed_character_id).toBeUndefined();
  });

  it("returns unchanged for non-alias_candidate terms", () => {
    const term = makeTerm("Chu Qiao", { term_type: "proper_noun" });
    const result = detectCharacterAlias(term, [chuQiao]);
    expect(result).toBe(term);
  });
});
