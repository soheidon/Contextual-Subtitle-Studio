/**
 * Side-by-side character diff helper matching ASR-Composer `correction.ts::renderSideBySideDiff`
 * contract: strict HTML escaping with `<del class="diff-del">` / `<ins class="diff-ins">`.
 */
export interface DiffOp {
  type: "equal" | "delete" | "insert";
  text: string;
}

export interface SideBySideDiffResult {
  originalHtml: string;
  correctedHtml: string;
  diffOps: DiffOp[];
  hasChanges: boolean;
}

function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function pushOp(ops: DiffOp[], type: DiffOp["type"], ch: string): void {
  const last = ops[ops.length - 1];
  if (last && last.type === type) {
    last.text += ch;
  } else {
    ops.push({ type, text: ch });
  }
}

export function computeCharacterDiff(left: string, right: string): DiffOp[] {
  if (left === right) {
    return left ? [{ type: "equal", text: left }] : [];
  }
  const a = Array.from(left);
  const b = Array.from(right);
  const m = a.length;
  const n = b.length;

  // Guard very large inputs from excessive DP allocation.
  const MAX_CELLS = 160_000;
  if (m * n > MAX_CELLS) {
    const ops: DiffOp[] = [];
    if (left) ops.push({ type: "delete", text: left });
    if (right) ops.push({ type: "insert", text: right });
    return ops;
  }

  const dp: Uint16Array[] = Array.from({ length: m + 1 }, () => new Uint16Array(n + 1));
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      if (a[i] === b[j]) {
        dp[i][j] = dp[i + 1][j + 1] + 1;
      } else {
        dp[i][j] = Math.max(dp[i + 1][j], dp[i][j + 1]);
      }
    }
  }

  const ops: DiffOp[] = [];
  let i = 0;
  let j = 0;
  while (i < m && j < n) {
    if (a[i] === b[j]) {
      pushOp(ops, "equal", a[i]);
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) {
      pushOp(ops, "delete", a[i]);
      i++;
    } else {
      pushOp(ops, "insert", b[j]);
      j++;
    }
  }
  while (i < m) {
    pushOp(ops, "delete", a[i]);
    i++;
  }
  while (j < n) {
    pushOp(ops, "insert", b[j]);
    j++;
  }
  return ops;
}

export function renderSideBySideDiff(
  originalText: string,
  correctedText: string,
): SideBySideDiffResult {
  const diffOps = computeCharacterDiff(originalText, correctedText);
  let originalHtml = "";
  let correctedHtml = "";
  let hasChanges = false;

  for (const op of diffOps) {
    const escaped = escapeHtml(op.text);
    if (op.type === "equal") {
      originalHtml += escaped;
      correctedHtml += escaped;
    } else if (op.type === "delete") {
      hasChanges = true;
      originalHtml += `<del class="diff-del">${escaped}</del>`;
    } else {
      hasChanges = true;
      correctedHtml += `<ins class="diff-ins">${escaped}</ins>`;
    }
  }

  return { originalHtml, correctedHtml, diffOps, hasChanges };
}
