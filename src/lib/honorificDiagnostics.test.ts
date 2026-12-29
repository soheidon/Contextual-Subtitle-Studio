import { describe, it, expect } from "vitest";
import { buildHonorificDiagnostics } from "./honorificDiagnostics";
import type { UnresolvedTerm } from "../types";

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

describe("buildHonorificDiagnostics", () => {
  it("includes all unresolved terms, not only hardcoded episode 4 terms", () => {
    const result = buildHonorificDiagnostics([
      makeTerm("Prince Pingnan"),
      makeTerm("Princess Consort Pingnan"),
      makeTerm("Grand Chamberlain Zhan Zi Yu"),
    ]);
    expect(result.map((d) => d.source_text)).toEqual([
      "Prince Pingnan",
      "Princess Consort Pingnan",
      "Grand Chamberlain Zhan Zi Yu",
    ]);
  });

  it("does not return empty array for non-episode-4 terms", () => {
    const result = buildHonorificDiagnostics([
      makeTerm("Prince Pingnan"),
    ]);
    expect(result).toHaveLength(1);
  });

  it("dedupes duplicate source_text", () => {
    const result = buildHonorificDiagnostics([
      makeTerm("Prince Pingnan", { first_time: "00:01" }),
      makeTerm("Prince Pingnan", { first_time: "00:05" }),
    ]);
    expect(result).toHaveLength(1);
    expect(result[0].first_time).toBe("00:01");
  });

  it("skips empty source_text", () => {
    const result = buildHonorificDiagnostics([
      makeTerm("", { source_text: "" }),
      makeTerm("  ", { source_text: "  " }),
      makeTerm("Prince Pingnan"),
    ]);
    expect(result).toHaveLength(1);
  });

  it("returns empty array for empty input", () => {
    const result = buildHonorificDiagnostics([]);
    expect(result).toEqual([]);
  });

  it("populates all base fields", () => {
    const result = buildHonorificDiagnostics([
      makeTerm("Lord Tu Mu", {
        first_time: "00:01:00,000",
        search_text: "Lord Tu Mu",
        zh_context: "图穆大人",
        zh_surface: "图穆大人",
        surface_ja: "図穆卿",
      }),
    ]);
    expect(result[0]).toEqual({
      source_text: "Lord Tu Mu",
      first_time: "00:01:00,000",
      search_text: "Lord Tu Mu",
      phase1_zh_context: "图穆大人",
      phase1_zh_surface: "图穆大人",
      phase1_surface_ja: "図穆卿",
      entity_type: null,
      initial_save_target: null,
      resolved_save_target: null,
    });
  });
});
