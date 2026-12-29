import { describe, it, expect } from "vitest";
import {
  isStandaloneGenericTitle,
  isNoiseUnresolvedCandidate,
  hasTitlePrefix,
  splitCompoundCandidate,
  classifyTitlePersonCandidate,
  classifyEntityType,
  determineSaveTarget,
  determineResolvedSaveTarget,
  generateSearchTextForCandidate,
  looksBadSearchText,
  cleanSourceTextNoise,
  mergePostprocessedCandidates,
  postprocessUnresolvedCandidates,
} from "./unresolvedPostprocess";
import type { Character, UnresolvedTerm } from "../types";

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

// ── isStandaloneGenericTitle ────────────────────────────────────────────

describe("isStandaloneGenericTitle", () => {
  const singles = [
    "Physician", "Doctor", "Guard", "Soldier",
    "Servant", "Maid", "Messenger", "Envoy",
    "Official", "Steward", "General",
    "Prince", "Princess", "Consort",
  ];

  const multis = [
    "Crown Prince",
    "His Highness", "Her Highness", "Your Highness",
    "His Majesty", "Your Majesty",
  ];

  it("returns true for standalone single-word generics", () => {
    for (const w of singles) {
      expect(isStandaloneGenericTitle(w), w).toBe(true);
    }
  });

  it("returns true for standalone multi-word generics", () => {
    for (const w of multis) {
      expect(isStandaloneGenericTitle(w), w).toBe(true);
    }
  });

  it("is case-insensitive", () => {
    expect(isStandaloneGenericTitle("PHYSICIAN")).toBe(true);
    expect(isStandaloneGenericTitle("his highness")).toBe(true);
    expect(isStandaloneGenericTitle("His Highness")).toBe(true);
  });

  it("returns false for compounds with a name", () => {
    expect(isStandaloneGenericTitle("Chief Steward Fang")).toBe(false);
    expect(isStandaloneGenericTitle("Envoy Zhao")).toBe(false);
    expect(isStandaloneGenericTitle("Prince Pingnan")).toBe(false);
    expect(isStandaloneGenericTitle("Princess Consort Pingnan")).toBe(false);
    expect(isStandaloneGenericTitle("Commandery Princess Fu")).toBe(false);
    expect(isStandaloneGenericTitle("Grand Chamberlain Zhan Zi Yu")).toBe(false);
  });

  it("returns false for non-title terms", () => {
    expect(isStandaloneGenericTitle("Fu'er")).toBe(false);
    expect(isStandaloneGenericTitle("Zhan Zi Yu")).toBe(false);
    expect(isStandaloneGenericTitle("Hansha dart")).toBe(false);
    expect(isStandaloneGenericTitle("Fengyi Palace")).toBe(false);
    expect(isStandaloneGenericTitle("Wei family")).toBe(false);
    expect(isStandaloneGenericTitle("Muhe clan")).toBe(false);
  });
});

// ── isNoiseUnresolvedCandidate ─────────────────────────────────────────

describe("isNoiseUnresolvedCandidate", () => {
  it("returns true for Whatever + title patterns", () => {
    expect(isNoiseUnresolvedCandidate("Whatever His Highness")).toBe(true);
    expect(isNoiseUnresolvedCandidate("Whatever Her Highness")).toBe(true);
    expect(isNoiseUnresolvedCandidate("Whatever Your Majesty")).toBe(true);
    expect(isNoiseUnresolvedCandidate("Whatever His Lordship")).toBe(true);
    expect(isNoiseUnresolvedCandidate("Whatever Her Ladyship")).toBe(true);
    expect(isNoiseUnresolvedCandidate("Whatever Their Grace")).toBe(true);
  });

  it("returns true for standalone generic titles", () => {
    expect(isNoiseUnresolvedCandidate("Physician")).toBe(true);
    expect(isNoiseUnresolvedCandidate("Doctor")).toBe(true);
    expect(isNoiseUnresolvedCandidate("Guard")).toBe(true);
  });

  it("returns false for title + name compounds", () => {
    expect(isNoiseUnresolvedCandidate("Prince Pingnan")).toBe(false);
    expect(isNoiseUnresolvedCandidate("Princess Consort Pingnan")).toBe(false);
    expect(isNoiseUnresolvedCandidate("Chief Steward Fang")).toBe(false);
  });

  it("returns false for keep-list terms", () => {
    expect(isNoiseUnresolvedCandidate("Black Mountain Range")).toBe(false);
    expect(isNoiseUnresolvedCandidate("Sacred Pyre")).toBe(false);
    expect(isNoiseUnresolvedCandidate("Fengyi Palace")).toBe(false);
    expect(isNoiseUnresolvedCandidate("Wei family")).toBe(false);
  });
});

// ── hasTitlePrefix ─────────────────────────────────────────────────────

describe("hasTitlePrefix", () => {
  it("returns true for terms starting with a known title prefix", () => {
    expect(hasTitlePrefix("Grand Chamberlain Zhan Zi Yu")).toBe(true);
    expect(hasTitlePrefix("Official Zhan")).toBe(true);
    expect(hasTitlePrefix("Chief Steward Fang")).toBe(true);
    expect(hasTitlePrefix("Envoy Zhao")).toBe(true);
    expect(hasTitlePrefix("Commandery Princess Fu")).toBe(true);
    expect(hasTitlePrefix("Princess Consort Pingnan")).toBe(true);
    expect(hasTitlePrefix("Crown Prince Mao Cheng")).toBe(true);
    expect(hasTitlePrefix("Madam Zi Ming")).toBe(true);
  });

  it("returns false for bare names / non-title terms", () => {
    expect(hasTitlePrefix("Zhan Zi Yu")).toBe(false);
    expect(hasTitlePrefix("Fu'er")).toBe(false);
    expect(hasTitlePrefix("Fengyi Palace")).toBe(false);
    expect(hasTitlePrefix("Wei family")).toBe(false);
    expect(hasTitlePrefix("Muhe clan")).toBe(false);
    expect(hasTitlePrefix("Hansha dart")).toBe(false);
    expect(hasTitlePrefix("Sacred Pyre")).toBe(false);
    expect(hasTitlePrefix("Black Mountain Range")).toBe(false);
  });

  it("returns false for standalone prefix with no following words", () => {
    expect(hasTitlePrefix("Prince")).toBe(false);
    expect(hasTitlePrefix("Princess")).toBe(false);
    expect(hasTitlePrefix("General")).toBe(false);
  });
});

// ── splitCompoundCandidate ─────────────────────────────────────────────

describe("splitCompoundCandidate", () => {
  it("splits Commandery Princess Fu and Princess Consort Pingnan", () => {
    const term = makeTerm("Commandery Princess Fu and Princess Consort Pingnan");
    const result = splitCompoundCandidate(term);
    expect(result).toHaveLength(2);
    expect(result[0].source_text).toBe("Commandery Princess Fu");
    expect(result[0].split_from).toBe("Commandery Princess Fu and Princess Consort Pingnan");
    expect(result[1].source_text).toBe("Princess Consort Pingnan");
    expect(result[1].split_from).toBe("Commandery Princess Fu and Princess Consort Pingnan");
  });

  it("splits Lord Smith and Lady Smith", () => {
    const term = makeTerm("Lord Smith and Lady Smith");
    const result = splitCompoundCandidate(term);
    expect(result).toHaveLength(2);
    expect(result[0].source_text).toBe("Lord Smith");
    expect(result[1].source_text).toBe("Lady Smith");
  });

  it("does not split Lord and Lady Smith (orphan title risk)", () => {
    const term = makeTerm("Lord and Lady Smith");
    const result = splitCompoundCandidate(term);
    expect(result).toHaveLength(1);
    expect(result[0].source_text).toBe("Lord and Lady Smith");
  });

  it("does not split when neither side has a title prefix", () => {
    const term = makeTerm("Zhan Zi Yu and Zhao Kuo");
    const result = splitCompoundCandidate(term);
    expect(result).toHaveLength(1);
    expect(result[0].source_text).toBe("Zhan Zi Yu and Zhao Kuo");
  });

  it("passes through keep-list terms unchanged", () => {
    for (const text of ["Black Mountain Range", "Sacred Pyre", "Fengyi Palace"]) {
      const term = makeTerm(text);
      const result = splitCompoundCandidate(term);
      expect(result).toHaveLength(1);
      expect(result[0].source_text).toBe(text);
    }
  });

  it("clears derived fields on split children, preserves occurrence and time", () => {
    const term = makeTerm("Prince Pingnan and Princess Fu", {
      occurrence_count: 5,
      first_time: "00:01:00,000",
      surface_ja: "some_ja",
      aliases: ["test"],
      search_text: "test",
      generic_suffix: "x",
      source: "srt_body",
    });
    const result = splitCompoundCandidate(term);
    for (const child of result) {
      expect(child.occurrence_count).toBe(5);
      expect(child.first_time).toBe("00:01:00,000");
      expect(child.source).toBe("srt_body");
      expect(child.surface_ja).toBe("");
      expect(child.aliases).toBeUndefined();
      expect(child.search_text).toBeUndefined();
      expect(child.generic_suffix).toBeUndefined();
    }
  });
});

// ── classifyTitlePersonCandidate ───────────────────────────────────────

describe("classifyTitlePersonCandidate", () => {
  it("classifies title + person terms", () => {
    const result = classifyTitlePersonCandidate(makeTerm("Grand Chamberlain Zhan Zi Yu"));
    expect(result.candidate_kind).toBe("title_person");
    expect(result.needs_zh_confirmation).toBe(true);
  });

  it("classifies Prince + name", () => {
    const result = classifyTitlePersonCandidate(makeTerm("Prince Pingnan"));
    expect(result.candidate_kind).toBe("title_person");
    expect(result.needs_zh_confirmation).toBe(true);
  });

  it("classifies bare names as person_or_title", () => {
    const result = classifyTitlePersonCandidate(makeTerm("Zhan Zi Yu"));
    expect(result.candidate_kind).toBe("person_or_title");
  });

  it("classifies place-like terms as person_or_title", () => {
    const result = classifyTitlePersonCandidate(makeTerm("Fengyi Palace"));
    expect(result.candidate_kind).toBe("person_or_title");
  });

  it("does not set needs_zh_confirmation for person_or_title", () => {
    const result = classifyTitlePersonCandidate(makeTerm("Black Mountain Range"));
    expect(result.needs_zh_confirmation).toBeUndefined();
  });
});

// ── mergePostprocessedCandidates ────────────────────────────────────────

describe("mergePostprocessedCandidates", () => {
  it("dedupes split children with standalone candidates", () => {
    const terms = [
      makeTerm("Commandery Princess Fu and Princess Consort Pingnan", {
        source: "srt_body",
        occurrence_count: 12,
        first_time: "14:31",
      }),
      makeTerm("Commandery Princess Fu", {
        source: "synopsis",
        occurrence_count: 0,
        first_time: "14:31",
      }),
      makeTerm("Princess Consort Pingnan", {
        source: "synopsis",
        occurrence_count: 0,
        first_time: "24:17",
      }),
    ];
    // First run split so we have the child + standalone mix
    const split = terms.flatMap(splitCompoundCandidate);
    const result = mergePostprocessedCandidates(split);

    const texts = result.map((r) => r.source_text);
    expect(texts).toHaveLength(2);
    expect(texts).toContain("Commandery Princess Fu");
    expect(texts).toContain("Princess Consort Pingnan");
    expect(texts).not.toContain("Commandery Princess Fu and Princess Consort Pingnan");

    const fu = result.find((r) => r.source_text === "Commandery Princess Fu")!;
    const pingnan = result.find((r) => r.source_text === "Princess Consort Pingnan")!;

    // source merged
    expect(fu.source).toBe("srt_body+synopsis");
    expect(pingnan.source).toBe("srt_body+synopsis");

    // occurrence_count from body wins (12 > 0, max is 12)
    expect(fu.occurrence_count).toBe(12);
    expect(pingnan.occurrence_count).toBe(12);

    // split_from preserved from child
    expect(fu.split_from).toBe("Commandery Princess Fu and Princess Consort Pingnan");
    expect(pingnan.split_from).toBe("Commandery Princess Fu and Princess Consort Pingnan");

    // normalization_note includes merge note
    expect(fu.normalization_note).toContain("重複候補を統合");
    expect(pingnan.normalization_note).toContain("重複候補を統合");
  });

  it("merges by normalized source_text key", () => {
    const terms = [
      makeTerm("Princess Fu", { source: "srt_body", occurrence_count: 3 }),
      makeTerm("princess fu", { source: "synopsis", occurrence_count: 1 }),
      makeTerm("Princess Fu's", { source: "srt_body", occurrence_count: 2 }),
      makeTerm("Princess  Fu", { source: "srt_body", occurrence_count: 1 }),
    ];
    const result = mergePostprocessedCandidates(terms);
    expect(result).toHaveLength(1);
    expect(result[0].source_text).toBe("Princess Fu"); // base wins (split_from なし優先)
    expect(result[0].occurrence_count).toBe(3); // max
    expect(result[0].source).toBe("srt_body+synopsis");
  });

  it("prioritizes title_person over person_or_title", () => {
    const terms = [
      makeTerm("Prince Pingnan", { candidate_kind: "person_or_title" }),
      makeTerm("Prince Pingnan", { candidate_kind: "title_person", needs_zh_confirmation: true }),
    ];
    const result = mergePostprocessedCandidates(terms);
    expect(result).toHaveLength(1);
    expect(result[0].candidate_kind).toBe("title_person");
    expect(result[0].needs_zh_confirmation).toBe(true);
  });

  it("needs_zh_confirmation is true if either is true", () => {
    const terms = [
      makeTerm("Prince Pingnan", { candidate_kind: "title_person", needs_zh_confirmation: true }),
      makeTerm("prince Pingnan", { candidate_kind: "person_or_title", needs_zh_confirmation: undefined }),
    ];
    const result = mergePostprocessedCandidates(terms);
    expect(result).toHaveLength(1);
    expect(result[0].needs_zh_confirmation).toBe(true);
  });

  it("combines reason and normalization_note with dedup", () => {
    const terms = [
      makeTerm("Prince Pingnan", {
        reason: "あらすじで検出",
        normalization_note: "Commandery Princess Fu and Princess Consort Pingnan からand分割",
      }),
      makeTerm("PRince Pingnan", {
        reason: "本文で検出",
        normalization_note: "Commandery Princess Fu and Princess Consort Pingnan からand分割",
      }),
    ];
    const result = mergePostprocessedCandidates(terms);
    expect(result).toHaveLength(1);
    expect(result[0].reason).toContain("あらすじで検出");
    expect(result[0].reason).toContain("本文で検出");
    expect(result[0].normalization_note).toContain("重複候補を統合");
    // dedup: "からand分割" should appear only once
    const andSplitCount =
      result[0].normalization_note?.match(/からand分割/g)?.length ?? 0;
    expect(andSplitCount).toBe(1);
  });

  it("passes through single candidate unchanged", () => {
    const terms = [makeTerm("Prince Pingnan", { occurrence_count: 5, source: "srt_body" })];
    const result = mergePostprocessedCandidates(terms);
    expect(result).toHaveLength(1);
    expect(result[0].source_text).toBe("Prince Pingnan");
    expect(result[0].occurrence_count).toBe(5);
    expect(result[0].source).toBe("srt_body");
    expect(result[0].normalization_note).toBeUndefined();
  });

  it("picks earliest first_time", () => {
    const terms = [
      makeTerm("Prince Pingnan", { first_time: "00:03:00,000", source: "srt_body" }),
      makeTerm("prince Pingnan", { first_time: "00:01:00,000", source: "synopsis" }),
    ];
    const result = mergePostprocessedCandidates(terms);
    expect(result).toHaveLength(1);
    expect(result[0].first_time).toBe("00:01:00,000");
  });

  it("preserves earliest first_time when merged base has no first_time", () => {
    const terms = [
      makeTerm("Prince Chang", { source: "synopsis" }),
      makeTerm("Prince Chang", { first_time: "00:36:24,460", source: "srt_body" }),
    ];

    const result = postprocessUnresolvedCandidates(terms);

    expect(result[0].source_text).toBe("Prince Chang");
    expect(result[0].first_time).toBe("00:36:24,460");
  });

  it("preserves earliest first_time across multiple candidates", () => {
    const terms = [
      makeTerm("Lord Tu Mu", { first_time: "00:10:00,000", source: "srt_body" }),
      makeTerm("Lord Tu Mu", { first_time: "00:05:00,000", source: "synopsis" }),
      makeTerm("Lord Tu Mu", { first_time: "00:15:00,000", source: "srt_body" }),
    ];

    const result = postprocessUnresolvedCandidates(terms);

    expect(result[0].first_time).toBe("00:05:00,000");
  });

  it("uses valid first_time even when base first_time is invalid", () => {
    const terms = [
      makeTerm("Prince Chang", { first_time: "unknown", source: "synopsis" }),
      makeTerm("Prince Chang", { first_time: "00:36:24,460", source: "srt_body" }),
    ];

    const result = postprocessUnresolvedCandidates(terms);

    expect(result[0].first_time).toBe("00:36:24,460");
  });
});

// ── generateSearchTextForCandidate ────────────────────────────────────

describe("generateSearchTextForCandidate", () => {
  it("strips Princess Consort prefix", () => {
    const term = makeTerm("Princess Consort Pingnan");
    expect(generateSearchTextForCandidate(term)).toBe("Pingnan");
  });

  it("strips Commandery Princess prefix", () => {
    const term = makeTerm("Commandery Princess Fu");
    expect(generateSearchTextForCandidate(term)).toBe("Fu");
  });

  it("strips Grand Chamberlain prefix", () => {
    const term = makeTerm("Grand Chamberlain Zhan Zi Yu");
    expect(generateSearchTextForCandidate(term)).toBe("Zhan Zi Yu");
  });

  it("favors longest matching prefix (Princess Consort over Princess)", () => {
    const term = makeTerm("Princess Consort Pingnan");
    expect(generateSearchTextForCandidate(term)).toBe("Pingnan");
  });

  it("is case-insensitive", () => {
    const term = makeTerm("princess consort pingnan");
    expect(generateSearchTextForCandidate(term)).toBe("pingnan");
  });

  it("decomposes Princess Consort of X → X", () => {
    const term = makeTerm("Princess Consort of Pingnan");
    expect(generateSearchTextForCandidate(term)).toBe("Pingnan");
  });

  it("decomposes King of X → X", () => {
    const term = makeTerm("King of Liang");
    expect(generateSearchTextForCandidate(term)).toBe("Liang");
  });

  it("decomposes Lord of X → X", () => {
    const term = makeTerm("Lord of the Rings");
    expect(generateSearchTextForCandidate(term)).toBe("the Rings");
  });

  it("returns source_text when no prefix matches", () => {
    const term = makeTerm("Pingnan");
    expect(generateSearchTextForCandidate(term)).toBe("Pingnan");
  });

  it("returns source_text when prefix is the entire text", () => {
    const term = makeTerm("Princess");
    expect(generateSearchTextForCandidate(term)).toBe("Princess");
  });

  it("works without split_from (no longer gated)", () => {
    const term = makeTerm("Grand Chamberlain Zhan Zi Yu");
    expect(generateSearchTextForCandidate(term)).toBe("Zhan Zi Yu");
  });
});

// ── looksBadSearchText ─────────────────────────────────────────────

describe("looksBadSearchText", () => {
  it("returns true for search_text starting with preposition", () => {
    expect(looksBadSearchText("of Pingnan")).toBe(true);
    expect(looksBadSearchText("in the city")).toBe(true);
    expect(looksBadSearchText("at home")).toBe(true);
    expect(looksBadSearchText("on fire")).toBe(true);
    expect(looksBadSearchText("to somewhere")).toBe(true);
    expect(looksBadSearchText("from here")).toBe(true);
    expect(looksBadSearchText("for nothing")).toBe(true);
  });

  it("returns true for search_text starting with leading noise word", () => {
    expect(looksBadSearchText("Unlike Hongshan")).toBe(true);
    expect(looksBadSearchText("Is Qingshan")).toBe(true);
    expect(looksBadSearchText("And something")).toBe(true);
    expect(looksBadSearchText("But nothing")).toBe(true);
  });

  it("returns false for good search texts", () => {
    expect(looksBadSearchText("Pingnan")).toBe(false);
    expect(looksBadSearchText("Zhan Zi Yu")).toBe(false);
    expect(looksBadSearchText("Fu")).toBe(false);
  });

  it("is case insensitive", () => {
    expect(looksBadSearchText("Of Pingnan")).toBe(true);
    expect(looksBadSearchText("OF")).toBe(true);
  });
});

// ── cleanSourceTextNoise ────────────────────────────────────────────

describe("cleanSourceTextNoise", () => {
  it("strips leading noise word Unlike", () => {
    const term = makeTerm("Unlike Hongshan House");
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("Hongshan House");
    expect(result.original_source_text).toBe("Unlike Hongshan House");
    expect(result.normalization_note).toContain('先頭ノイズ "Unlike" を除去');
  });

  it("strips leading noise word Is", () => {
    const term = makeTerm("Is Qingshan House");
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("Qingshan House");
    expect(result.original_source_text).toBe("Is Qingshan House");
  });

  it("strips trailing noise at/in/on", () => {
    const term = makeTerm("Commandery Princess Fu in");
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("Commandery Princess Fu");
    expect(result.normalization_note).toContain('末尾ノイズ "in" を除去');
  });

  it("normalizes Princess Consort of X → Princess Consort X", () => {
    const term = makeTerm("Princess Consort of Pingnan");
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("Princess Consort Pingnan");
    expect(result.original_source_text).toBe("Princess Consort of Pingnan");
    expect(result.normalization_note).toContain('"Princess Consort of" → "Princess Consort" に正規化');
  });

  it("normalizes Crown Prince of X → Crown Prince X", () => {
    const term = makeTerm("Crown Prince of Wei");
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("Crown Prince Wei");
  });

  it("normalizes Prince of X → Prince X", () => {
    const term = makeTerm("Prince of Pingnan");
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("Prince Pingnan");
  });

  it("title-cases simple place suffix pattern", () => {
    const term = makeTerm("jin city");
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("Jin City");
    expect(result.normalization_note).toContain("place suffix をタイトルケース化");
  });

  it("does not title-case terms with apostrophes", () => {
    const term = makeTerm("li'an city");
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("li'an city");
  });

  it("preserves original_source_text on first clean (does not overwrite)", () => {
    const term = makeTerm("Unlike Hongshan House", {
      original_source_text: "Initial source text",
    });
    const result = cleanSourceTextNoise(term);
    expect(result.source_text).toBe("Hongshan House");
    expect(result.original_source_text).toBe("Initial source text");
  });

  it("returns unchanged term when no cleaning needed", () => {
    const term = makeTerm("Hongshan House");
    const result = cleanSourceTextNoise(term);
    expect(result).toBe(term);
  });

  it("does not duplicate normalization_note on re-processing", () => {
    const term = makeTerm("Unlike Hongshan House");
    const first = cleanSourceTextNoise(term);
    const second = cleanSourceTextNoise(first);
    const note = second.normalization_note ?? "";
    const unlikeMatches = note.match(/先頭ノイズ/g);
    expect(unlikeMatches?.length ?? 0).toBe(1);
  });
});

describe("postprocessUnresolvedCandidates", () => {
  const keepList = [
    "Prince Pingnan",
    "Princess Consort Pingnan",
    "Commandery Princess Fu",
    "Princess Fu",
    "Fu'er",
    "Zhan Zi Yu",
    "Grand Chamberlain Zhan Zi Yu",
    "Official Zhan",
    "Fengyi Palace",
    "Crown Prince Mao Cheng",
    "Chief Steward Fang",
    "Madam Zi Ming",
    "Envoy Zhao",
    "Wei family",
    "Zhao Kuo",
    "Hansha dart",
    "Muhe clan",
    "Sacred Pyre",
    "Black Mountain Range",
  ];

  it("keep-list terms all survive", () => {
    const terms = keepList.map((t) => makeTerm(t));
    const result = postprocessUnresolvedCandidates(terms);
    const texts = result.map((r) => r.source_text);
    for (const t of keepList) {
      expect(texts, `missing: ${t}`).toContain(t);
    }
  });

  it("excludes Whatever His Highness", () => {
    const terms = [makeTerm("Whatever His Highness"), ...keepList.map((t) => makeTerm(t))];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result.map((r) => r.source_text)).not.toContain("Whatever His Highness");
  });

  it("excludes standalone Physician but keeps compound Physician Zhang", () => {
    const terms = [
      makeTerm("Physician"),
      makeTerm("Physician Zhang"),
    ];
    const result = postprocessUnresolvedCandidates(terms);
    const texts = result.map((r) => r.source_text);
    expect(texts).not.toContain("Physician");
    expect(texts).toContain("Physician Zhang");
  });

  it("splits compound before noise exclusion", () => {
    // The split happens first, so a noise phrase inside a compound
    // won't prevent the valid side from surviving.
    const terms = [makeTerm("Commandery Princess Fu and Princess Consort Pingnan")];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result).toHaveLength(2);
    expect(result[0].source_text).toBe("Commandery Princess Fu");
    expect(result[1].source_text).toBe("Princess Consort Pingnan");
    // Both children should be classified
    expect(result[0].entity_type).toBe("titled_person");
    expect(result[1].entity_type).toBe("titled_person");
  });

  it("dedupes after split when standalone candidates also exist", () => {
    const terms = [
      makeTerm("Commandery Princess Fu and Princess Consort Pingnan", {
        source: "srt_body",
        occurrence_count: 12,
        first_time: "14:31",
      }),
      makeTerm("Commandery Princess Fu", {
        source: "synopsis",
        occurrence_count: 0,
        first_time: "14:31",
      }),
      makeTerm("Princess Consort Pingnan", {
        source: "synopsis",
        occurrence_count: 0,
        first_time: "24:17",
      }),
    ];
    const result = postprocessUnresolvedCandidates(terms);
    const texts = result.map((r) => r.source_text);
    expect(texts).toHaveLength(2);
    expect(texts).toContain("Commandery Princess Fu");
    expect(texts).toContain("Princess Consort Pingnan");
    expect(texts).not.toContain("Commandery Princess Fu and Princess Consort Pingnan");
  });

  it("normalizes Chinese chars in surface_ja to Japanese kanji", () => {
    const terms = [makeTerm("Fengyi Palace", { surface_ja: "凤仪宫" })];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result[0].surface_ja).toBe("鳳儀宮");
  });

  it("normalizes traditional Chinese in surface_ja", () => {
    const terms = [makeTerm("Sacred Pyre", { surface_ja: "浴火臺" })];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result[0].surface_ja).toBe("浴火台");
  });

  it("does not touch empty surface_ja", () => {
    const terms = [makeTerm("Test Term", { surface_ja: "" })];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result[0].surface_ja).toBe("");
  });

  it("generates search_text for split-derived children in pipeline", () => {
    const terms = [makeTerm("Princess Consort Pingnan and Commandery Princess Fu", {
      split_from: undefined,
      source: "srt_body",
    })];
    const result = postprocessUnresolvedCandidates(terms);
    const pingnan = result.find((r) => r.source_text === "Princess Consort Pingnan");
    const fu = result.find((r) => r.source_text === "Commandery Princess Fu");
    expect(pingnan?.search_text).toBe("Pingnan");
    expect(fu?.search_text).toBe("Fu");
  });

  it("does not normalize surface_ja when confirmed_surface exists", () => {
    const terms = [makeTerm("Fengyi Palace", { surface_ja: "凤仪宫", confirmed_surface: "鳳儀宮" })];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result[0].surface_ja).toBe("凤仪宫");
  });

  it("normalizes Princess Consort of Pingnan and regenerates search_text", () => {
    const terms = [
      makeTerm("Princess Consort of Pingnan", {
        search_text: "of Pingnan",
      }),
    ];

    const result = postprocessUnresolvedCandidates(terms);

    expect(result[0].source_text).toBe("Princess Consort Pingnan");
    expect(result[0].original_source_text).toBe("Princess Consort of Pingnan");
    expect(result[0].search_text).toBe("Pingnan");
  });

  it("excludes greetings from unresolved candidates", () => {
    const terms = [makeTerm("Greetings")];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result).toHaveLength(0);
  });

  it("excludes farewell from unresolved candidates", () => {
    const terms = [makeTerm("Farewell")];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result).toHaveLength(0);
  });

  it("cleans Is Hongshan House noise end to end", () => {
    const terms = [makeTerm("Is Hongshan House")];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result).toHaveLength(1);
    expect(result[0].source_text).toBe("Hongshan House");
    expect(result[0].original_source_text).toBe("Is Hongshan House");
  });

  it("regenerates search_text when it starts with leading noise words", () => {
    const terms = [
      makeTerm("Unlike Hongshan House", { search_text: "Unlike Hongshan" }),
      makeTerm("Is Qingshan House", { search_text: "Is Qingshan" }),
    ];

    const result = postprocessUnresolvedCandidates(terms);

    expect(result.find(t => t.source_text === "Hongshan House")?.search_text).toBe("Hongshan");
    expect(result.find(t => t.source_text === "Qingshan House")?.search_text).toBe("Qingshan");
  });
});

// ── classifyEntityType ────────────────────────────────────────────────

describe("classifyEntityType", () => {
  it("classifies City/Palace/House/Terrace as place", () => {
    expect(classifyEntityType(makeTerm("Qingshan City")).entity_type).toBe("place");
    expect(classifyEntityType(makeTerm("Fengyi Palace")).entity_type).toBe("place");
    expect(classifyEntityType(makeTerm("Hongshan House")).entity_type).toBe("place");
    expect(classifyEntityType(makeTerm("Dragon Gate")).entity_type).toBe("place");
    expect(classifyEntityType(makeTerm("Jade Pass")).entity_type).toBe("place");
    expect(classifyEntityType(makeTerm("Jiuyou Terrace")).entity_type).toBe("place");
    expect(classifyEntityType(makeTerm("Yingge Courtyard")).entity_type).toBe("place");
  });

  it("classifies Army/Tribe/Clan as organization", () => {
    expect(classifyEntityType(makeTerm("Northwest Army")).entity_type).toBe("organization");
    expect(classifyEntityType(makeTerm("Heixiong Tribe")).entity_type).toBe("organization");
    expect(classifyEntityType(makeTerm("Yuwen Clan")).entity_type).toBe("organization");
    expect(classifyEntityType(makeTerm("Li Family")).entity_type).toBe("organization");
  });

  it("classifies Sword/Blade/Dart as object", () => {
    expect(classifyEntityType(makeTerm("Dragon Sword")).entity_type).toBe("object");
    expect(classifyEntityType(makeTerm("Jade Blade")).entity_type).toBe("object");
    expect(classifyEntityType(makeTerm("Shadowless Dart")).entity_type).toBe("object");
    expect(classifyEntityType(makeTerm("Jade Seal")).entity_type).toBe("object");
  });

  it("classifies Poison/Medicine/Elixir as medicine", () => {
    expect(classifyEntityType(makeTerm("Heartbreak Poison")).entity_type).toBe("medicine");
    expect(classifyEntityType(makeTerm("Immortal Medicine")).entity_type).toBe("medicine");
    expect(classifyEntityType(makeTerm("Golden Elixir")).entity_type).toBe("medicine");
    expect(classifyEntityType(makeTerm("Soul Antidote")).entity_type).toBe("medicine");
  });

  it("classifies title prefix as titled_person", () => {
    expect(classifyEntityType(makeTerm("Prince Pingnan")).entity_type).toBe("titled_person");
    expect(classifyEntityType(makeTerm("Princess Consort Pingnan")).entity_type).toBe("titled_person");
    expect(classifyEntityType(makeTerm("Lady Dingguo")).entity_type).toBe("titled_person");
    expect(classifyEntityType(makeTerm("Grand Chamberlain Zhan")).entity_type).toBe("titled_person");
  });

  it("classifies standalone generic as role_title (exact match only)", () => {
    expect(classifyEntityType(makeTerm("Greetings")).entity_type).toBe("role_title");
    expect(classifyEntityType(makeTerm("Physician")).entity_type).toBe("role_title");
    expect(classifyEntityType(makeTerm("Guard")).entity_type).toBe("role_title");
    expect(classifyEntityType(makeTerm("Envoy")).entity_type).toBe("role_title");
  });

  it("classifies 3+ word preposition phrases as unknown (unless suffix matched)", () => {
    expect(classifyEntityType(makeTerm("Blood on Snow")).entity_type).toBe("unknown");
    expect(classifyEntityType(makeTerm("King of Yan")).entity_type).toBe("unknown");
    expect(classifyEntityType(makeTerm("Woman in Red")).entity_type).toBe("unknown");
    // "Master with Sword" → "Sword" suffix beats preposition filter
    expect(classifyEntityType(makeTerm("Master with Sword")).entity_type).toBe("object");
  });

  it("classifies non-person suffixes as unknown", () => {
    expect(classifyEntityType(makeTerm("Black Mountain Deity")).entity_type).toBe("unknown");
    expect(classifyEntityType(makeTerm("Sacred Altar")).entity_type).toBe("unknown");
    // Single word Deity is Title Case → person_name (NON_PERSON_SUFFIXES needs ≥2 words)
    expect(classifyEntityType(makeTerm("Deity")).entity_type).toBe("person_name");
  });

  it("classifies bare Title Case names as person_name", () => {
    expect(classifyEntityType(makeTerm("Zhan Zi Yu")).entity_type).toBe("person_name");
    expect(classifyEntityType(makeTerm("Chu Qiao")).entity_type).toBe("person_name");
    expect(classifyEntityType(makeTerm("Yan Xun")).entity_type).toBe("person_name");
  });

  it("does not apply preposition filter to 2-word phrases (King Yan)", () => {
    const result = classifyEntityType(makeTerm("King Yan"));
    // "King Yan" — 2 words, Title Case, no preposition filter → person_name
    // "King" is not in TITLE_PREFIXES_SORTED (only lowercase "king" in STANDALONE_GENERICS)
    expect(result.entity_type).toBe("person_name");
  });

  it("prioritizes suffix over title prefix (Northwest Army → org)", () => {
    // "Army" suffix beats "Northwest" prefix analysis
    expect(classifyEntityType(makeTerm("Northwest Army")).entity_type).toBe("organization");
  });

  it("defaults to unknown for unclassifiable terms", () => {
    expect(classifyEntityType(makeTerm("something")).entity_type).toBe("unknown");
    expect(classifyEntityType(makeTerm("the end")).entity_type).toBe("unknown");
  });
});

// ── determineSaveTarget ───────────────────────────────────────────────

describe("determineSaveTarget", () => {
  it("returns characters for person_name + zh_surface", () => {
    const term = makeTerm("Chu Qiao", { entity_type: "person_name", zh_surface: "楚乔" });
    expect(determineSaveTarget(term)).toBe("characters");
  });

  it("returns glossary for titled_person + zh_surface", () => {
    const term = makeTerm("Prince Pingnan", { entity_type: "titled_person", zh_surface: "平南王" });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("returns glossary for place + zh_surface", () => {
    const term = makeTerm("Qingshan House", { entity_type: "place", zh_surface: "青山院" });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("returns glossary for organization + zh_surface", () => {
    const term = makeTerm("Northwest Army", { entity_type: "organization", zh_surface: "西北军" });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("returns pending when zh_surface is missing", () => {
    const term = makeTerm("Prince Pingnan", { entity_type: "titled_person" });
    expect(determineSaveTarget(term)).toBe("pending");
  });

  it("returns pending for disambig_no_selected", () => {
    const term = makeTerm("Princess Consort Pingnan", {
      entity_type: "titled_person",
      skip_reason: "disambig_no_selected",
    });
    expect(determineSaveTarget(term)).toBe("pending");
  });

  it("returns pending for disambig_no_extracted", () => {
    const term = makeTerm("Lady Dingguo", {
      entity_type: "titled_person",
      skip_reason: "disambig_no_extracted",
    });
    expect(determineSaveTarget(term)).toBe("pending");
  });

  it("returns skip for role_title", () => {
    const term = makeTerm("Greetings", { entity_type: "role_title" });
    expect(determineSaveTarget(term)).toBe("skip");
  });

  it("returns pending for unknown with no surface", () => {
    const term = makeTerm("Blood on Snow", { entity_type: "unknown" });
    expect(determineSaveTarget(term)).toBe("pending");
  });

  it("key case: Princess Consort Pingnan + disambig_no_selected → pending", () => {
    const term = makeTerm("Princess Consort Pingnan", {
      entity_type: "titled_person",
      skip_reason: "disambig_no_selected",
      zh_surface: undefined,
    });
    expect(determineSaveTarget(term)).toBe("pending");
  });
});

// ── Tangjing safety ───────────────────────────────────────────────────

describe("Tangjing safety (determineSaveTarget)", () => {
  it("routes single-word person_name with 京-ending zh_surface to glossary", () => {
    const term = makeTerm("Tangjing", {
      entity_type: "person_name",
      zh_surface: "唐京",
    });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("routes single-word person_name with 城-ending zh_surface to glossary", () => {
    const term = makeTerm("Xuecheng", {
      entity_type: "person_name",
      zh_surface: "雪城",
    });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("routes single-word person_name with 台-ending zh_surface to glossary", () => {
    const term = makeTerm("Xingtai", {
      entity_type: "person_name",
      zh_surface: "星台",
    });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("routes single-word person_name with 院-ending zh_surface to glossary", () => {
    const term = makeTerm("Luyuan", {
      entity_type: "person_name",
      zh_surface: "绿院",
    });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("does not apply safety to multi-word person_name (e.g. Zhan Zi Yu)", () => {
    const term = makeTerm("Zhan Zi Yu", {
      entity_type: "person_name",
      zh_surface: "詹子瑜",
    });
    expect(determineSaveTarget(term)).toBe("characters");
  });

  it("does not apply safety to single-word person_name without place-like zh_surface", () => {
    const term = makeTerm("Qiaoyi", {
      entity_type: "person_name",
      zh_surface: "乔伊",
    });
    expect(determineSaveTarget(term)).toBe("characters");
  });
});

// ── determineResolvedSaveTarget ───────────────────────────────────────

describe("determineResolvedSaveTarget", () => {
  it("delegates to determineSaveTarget using current term state", () => {
    const term = makeTerm("Chu Qiao", {
      entity_type: "person_name",
      zh_surface: "楚乔",
    });
    expect(determineResolvedSaveTarget(term)).toBe("characters");
  });

  it("reflects post-search state changes (entity_type + zh_surface)", () => {
    // Before search: unknown, no surface → pending
    const before = makeTerm("Qingshan House", {
      entity_type: "unknown",
      zh_surface: undefined,
    });
    expect(determineResolvedSaveTarget(before)).toBe("pending");

    // After search: place, zh_surface found → glossary
    const after = makeTerm("Qingshan House", {
      entity_type: "place",
      zh_surface: "青山院",
    });
    expect(determineResolvedSaveTarget(after)).toBe("glossary");
  });

  it("returns skip for role_title even after search", () => {
    const term = makeTerm("Greetings", {
      entity_type: "role_title",
      zh_surface: "问候",
    });
    expect(determineResolvedSaveTarget(term)).toBe("skip");
  });

  it("applies Tangjing safety through delegation", () => {
    const term = makeTerm("Tangjing", {
      entity_type: "person_name",
      zh_surface: "唐京",
    });
    expect(determineResolvedSaveTarget(term)).toBe("glossary");
  });
});

// ── Pipeline integration ──────────────────────────────────────────────

describe("postprocessUnresolvedCandidates with entity_type", () => {
  it("assigns entity_type and save_target to all candidates", () => {
    const terms = [
      makeTerm("Chu Qiao"),
      makeTerm("Qingshan House"),
      makeTerm("Northwest Army"),
    ];
    const result = postprocessUnresolvedCandidates(terms);

    expect(result).toHaveLength(3);
    for (const r of result) {
      expect(r.entity_type).toBeDefined();
      expect(r.save_target).toBeDefined();
    }
    expect(result.find((r) => r.source_text === "Chu Qiao")?.entity_type).toBe("person_name");
    expect(result.find((r) => r.source_text === "Qingshan House")?.entity_type).toBe("place");
    expect(result.find((r) => r.source_text === "Northwest Army")?.entity_type).toBe("organization");
  });

  it("merges entity_type with priority when candidates collide", () => {
    // Two candidates that merge: srt_body has titled_person, synopsis has person_name
    // titled_person should win
    const terms = [
      makeTerm("Prince Pingnan", { source: "synopsis", entity_type: "person_name" }),
      makeTerm("Prince Pingnan", { source: "srt_body", entity_type: "titled_person" }),
    ];
    const result = postprocessUnresolvedCandidates(terms);
    expect(result).toHaveLength(1);
    expect(result[0].entity_type).toBe("titled_person");
  });

  it("preserves entity_type through split-and-merge", () => {
    const terms = [
      makeTerm("Prince Pingnan and Lady Dingguo"),
    ];
    const result = postprocessUnresolvedCandidates(terms);
    const prince = result.find((r) => r.source_text === "Prince Pingnan");
    const lady = result.find((r) => r.source_text === "Lady Dingguo");
    expect(prince?.entity_type).toBe("titled_person");
    expect(lady?.entity_type).toBe("titled_person");
  });
});

// ── Character-aware classification helpers ─────────────────────────────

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

function makeAliasTerm(
  source: string,
  overrides?: Partial<UnresolvedTerm>,
): UnresolvedTerm {
  return {
    source_text: source,
    surface_ja: "",
    term_type: "alias_candidate",
    status: "unresolved",
    reason: "test",
    ...overrides,
  };
}

// ── classifyEntityType with characters ─────────────────────────────────

describe("classifyEntityType with characters (Phase 3A)", () => {
  const zhanZiYu = makeChar();

  it('classifies "Lord Zhan" as honorific when surname matches uniquely', () => {
    const result = classifyEntityType(makeTerm("Lord Zhan"), [zhanZiYu]);
    expect(result.entity_type).toBe("honorific");
    expect(result.reversed_character_id).toBe("zhan_zi_yu");
  });

  it('classifies "Grand Chamberlain Zhan Zi Yu" as title_full', () => {
    const result = classifyEntityType(
      makeTerm("Grand Chamberlain Zhan Zi Yu"),
      [zhanZiYu],
    );
    expect(result.entity_type).toBe("title_full");
    expect(result.reversed_character_id).toBe("zhan_zi_yu");
  });

  it('keeps "Prince Pingnan" as titled_person when namePart does not match', () => {
    const result = classifyEntityType(makeTerm("Prince Pingnan"), [zhanZiYu]);
    expect(result.entity_type).toBe("titled_person");
    expect(result.reversed_character_id).toBeUndefined();
  });

  it('classifies alias_candidate "Xing\'er" as character_alias when matched', () => {
    const chuQiao = makeChar({
      id: "chu_qiao",
      english_name: "Chu Qiao",
      chinese_name: "楚乔",
      japanese_name: "楚喬",
      aliases: ["Qiao", "Xing'er"],
    });
    const result = classifyEntityType(
      makeAliasTerm("Xing'er"),
      [chuQiao],
    );
    expect(result.entity_type).toBe("character_alias");
    expect(result.reversed_character_id).toBe("chu_qiao");
  });

  it("does not reclassify non-alias_candidate terms", () => {
    const result = classifyEntityType(
      makeTerm("Xing'er", { term_type: "proper_noun" }),
      [{ ...zhanZiYu, aliases: ["Xing'er"] }],
    );
    // not alias_candidate, so detectCharacterAlias does nothing
    expect(result.entity_type).toBe("person_name"); // Title Case → person_name
  });

  it("backward compat: no characters → titled_person stays titled_person", () => {
    const result = classifyEntityType(makeTerm("Lord Zhan"));
    expect(result.entity_type).toBe("titled_person");
    expect(result.reversed_character_id).toBeUndefined();
  });
});

// ── determineSaveTarget with honorific/title_full/character_alias ────────

describe("determineSaveTarget — honorific/title_full/character_alias", () => {
  it("honorific + reversed → characters", () => {
    const term = makeTerm("Lord Zhan", {
      entity_type: "honorific",
      reversed_character_id: "zhan_zi_yu",
      zh_surface: "詹大人",
    });
    expect(determineSaveTarget(term)).toBe("characters");
  });

  it("honorific + no reversed → glossary", () => {
    const term = makeTerm("Lord Unknown", {
      entity_type: "honorific",
      zh_surface: "不明大人",
    });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("title_full + reversed → characters", () => {
    const term = makeTerm("Grand Chamberlain Zhan Zi Yu", {
      entity_type: "title_full",
      reversed_character_id: "zhan_zi_yu",
      zh_surface: "司礼太卿·詹子瑜",
    });
    expect(determineSaveTarget(term)).toBe("characters");
  });

  it("title_full + no reversed → glossary", () => {
    const term = makeTerm("Grand Chamberlain Unknown", {
      entity_type: "title_full",
      zh_surface: "不明司礼太卿",
    });
    expect(determineSaveTarget(term)).toBe("glossary");
  });

  it("character_alias + reversed → characters", () => {
    const term = makeTerm("Chun Er", {
      entity_type: "character_alias",
      reversed_character_id: "zhao_chuner",
      zh_surface: "淳儿",
    });
    expect(determineSaveTarget(term)).toBe("characters");
  });

  it("character_alias + no reversed → pending", () => {
    const term = makeTerm("UnknownAlias", {
      entity_type: "character_alias",
      zh_surface: "不知别名",
    });
    expect(determineSaveTarget(term)).toBe("pending");
  });
});

// ── postprocessUnresolvedCandidates with characters ─────────────────────

describe("postprocessUnresolvedCandidates with characters", () => {
  it("passes characters through to classification", () => {
    const zhanZiYu = makeChar();
    const result = postprocessUnresolvedCandidates(
      [makeTerm("Lord Zhan")],
      [zhanZiYu],
    );
    expect(result[0].entity_type).toBe("honorific");
    expect(result[0].reversed_character_id).toBe("zhan_zi_yu");
  });

  it("backward compat: no characters parameter", () => {
    const result = postprocessUnresolvedCandidates([makeTerm("Lord Zhan")]);
    expect(result[0].entity_type).toBe("titled_person");
  });
});
