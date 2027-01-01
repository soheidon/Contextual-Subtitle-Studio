import { describe, expect, it } from "vitest";
import { applyRealignedSegments } from "./sharedScenePipeline";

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
});
