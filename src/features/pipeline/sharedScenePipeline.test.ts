import { describe, expect, it } from "vitest";
import { applyRealignedSegments, computeTighterOnlyFlags } from "./sharedScenePipeline";

describe("applyRealignedSegments", () => {
  it("updates only targeted indices when lengths match", () => {
    const orig = [
      { id: "1", startMs: 1000, endMs: 2000, text: "甲" },
      { id: "2", startMs: 3000, endMs: 4000, text: "乙" },
    ];
    const realigned = [
      { id: "1", startMs: 1100, endMs: 2100, text: "甲" },
      { id: "2", startMs: 3200, endMs: 4200, text: "乙" },
    ];
    const res = applyRealignedSegments(orig, [false, true], realigned);
    expect(res.countMismatch).toBe(false);
    expect(res.appliedCount).toBe(1);
    expect(res.segments[0]).toBe(orig[0]);
    expect(res.segments[1]).toEqual(realigned[1]);
  });

  it("advances cursor past non-target repeated text on count mismatch", () => {
    const orig = [
      { id: "1", startMs: 1000, endMs: 1500, text: "嗯" },
      { id: "2", startMs: 2000, endMs: 2000, text: "嗯" },
      { id: "3", startMs: 3000, endMs: 3001, text: "。" },
    ];
    const realigned = [
      { id: "r1", startMs: 1020, endMs: 1520, text: "嗯" },
      { id: "r2", startMs: 5000, endMs: 5400, text: "嗯" },
    ];
    const res = applyRealignedSegments(orig, [false, true, false], realigned);
    expect(res.countMismatch).toBe(true);
    expect(res.appliedCount).toBe(1);
    // Non-target cue stays completely untouched.
    expect(res.segments[0]).toBe(orig[0]);
    // Target cue must match the SECOND "嗯" (5000..5400), never the first (1020..1520).
    expect(res.segments[1].startMs).toBe(5000);
    expect(res.segments[1].endMs).toBe(5400);
    expect(res.segments[2]).toBe(orig[2]);
  });

  it("merges EP03 seg-0008 even when punctuation-only seg-0014 disappears", () => {
    const orig = [
      { id: "seg-000008", startMs: 59980, endMs: 79980, text: "阿楚，天雄哥，你再这样，" },
      { id: "seg-000014", startMs: 120080, endMs: 120080, text: "。" },
    ];
    const realigned = [
      { id: "seg-000008", startMs: 77580, endMs: 79980, text: "阿楚，天雄哥，你再这样，" },
    ];
    const res = applyRealignedSegments(orig, [true, false], realigned);
    expect(res.countMismatch).toBe(true);
    expect(res.appliedCount).toBe(1);
    expect(res.segments[0].startMs).toBe(77580);
    expect(res.segments[0].endMs).toBe(79980);
  });

  it("preserves original IDs/texts without duplicates on shifted IDs (equal & mismatch)", () => {
    // Mismatch case mirroring EP03 seg-000008/seg-000009 duplicate-ID bug.
    const origMismatch = [
      { id: "seg-000008", startMs: 59980, endMs: 79980, text: "阿楚，天雄哥，你再这样，" },
      { id: "seg-000009", startMs: 80140, endMs: 82540, text: "他可就不是喝两口冷水这么简单了。" },
      { id: "seg-000010", startMs: 98170, endMs: 101090, text: "但求世间万事，" },
    ];
    const realignedMismatch = [
      { id: "seg-000007", startMs: 78300, endMs: 79980, text: "阿楚，天雄哥，你再这样，" },
      { id: "seg-000009", startMs: 98170, endMs: 101090, text: "但求世间万事，" },
    ];
    const mmRes = applyRealignedSegments(origMismatch, [true, true, false], realignedMismatch);
    expect(mmRes.countMismatch).toBe(true);
    expect(mmRes.segments.map((s) => s.id)).toEqual(["seg-000008", "seg-000009", "seg-000010"]);
    expect(new Set(mmRes.segments.map((s) => s.id)).size).toBe(3);
    expect(mmRes.segments[0].startMs).toBe(78300);
    expect(mmRes.segments[0].text).toBe("阿楚，天雄哥，你再这样，");
    expect(mmRes.segments[1]).toBe(origMismatch[1]);

    // Equal-count case: shifted IDs must keep orig.id and invalid interval must not overwrite valid orig.
    const origEqual = [
      { id: "seg-000001", startMs: 1000, endMs: 2000, text: "甲" },
      { id: "seg-000002", startMs: 3000, endMs: 4000, text: "乙" },
    ];
    const realignedEqual = [
      { id: "seg-000002", startMs: 1100, endMs: 2200, text: "別テキスト" },
      { id: "seg-000099", startMs: 5000, endMs: 5000, text: "乙" },
    ];
    const eqRes = applyRealignedSegments(origEqual, [true, true], realignedEqual);
    expect(eqRes.countMismatch).toBe(false);
    expect(eqRes.appliedCount).toBe(1);
    expect(eqRes.segments.map((s) => s.id)).toEqual(["seg-000001", "seg-000002"]);
    expect(eqRes.segments[0].text).toBe("甲");
    expect(eqRes.segments[0].startMs).toBe(1100);
    expect(eqRes.segments[0].endMs).toBe(2200);
    expect(eqRes.segments[1]).toBe(origEqual[1]);
  });

  it("enforces tighterOnly guard (accepts tighter resolved, rejects longer/unresolved/estimated)", () => {
    const before = [
      { id: "seg-0048", startMs: 297930, endMs: 308410, speakerId: "S1", text: "不许放他们走！", timestampSource: "forced_alignment" },
      { id: "seg-longer", startMs: 400000, endMs: 406000, speakerId: "S1", text: "你不要再说了", timestampSource: "forced_alignment" },
      { id: "seg-dummy", startMs: 500000, endMs: 509000, speakerId: "S1", text: "快点离开这里", timestampSource: "forced_alignment" },
      { id: "seg-changed", startMs: 600000, endMs: 601000, speakerId: "S1", text: "旧", timestampSource: "forced_alignment" },
    ];
    const after = [
      before[0],
      before[1],
      before[2],
      { ...before[3], text: "新句子更长" },
    ];
    const targetIds = ["seg-0048", "seg-longer", "seg-dummy", "seg-changed"];
    const targetSet = new Set(targetIds);
    const tighterFlags = computeTighterOnlyFlags(before, after, targetSet);
    expect(tighterFlags).toEqual([true, true, true, false]);

    const realigned = [
      { id: "seg-0048", startMs: 305250, endMs: 305930, text: "不许放他们走！", timestampSource: "forced_alignment" },
      { id: "seg-longer", startMs: 398000, endMs: 408000, text: "你不要再说了", timestampSource: "forced_alignment" },
      { id: "seg-dummy", startMs: 500000, endMs: 500500, text: "快点离开这里", timestampSource: "estimated" },
      { id: "seg-changed", startMs: 600000, endMs: 603500, text: "新句子更长", timestampSource: "forced_alignment" },
    ];

    const res = applyRealignedSegments(after, [true, true, true, true], realigned, tighterFlags);
    expect(res.segments[0].startMs).toBe(305250);
    expect(res.segments[0].endMs).toBe(305930);
    expect(res.segments[1]).toBe(after[1]);
    expect(res.segments[2]).toBe(after[2]);
    // Changed cue must still accept a longer valid interval.
    expect(res.segments[3].startMs).toBe(600000);
    expect(res.segments[3].endMs).toBe(603500);
  });
});
