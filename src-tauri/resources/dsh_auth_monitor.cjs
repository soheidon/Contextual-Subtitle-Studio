"use strict";

const fs = require("node:fs");
const http = require("node:http");
const https = require("node:https");
const path = require("node:path");
const { spawn, spawnSync } = require("node:child_process");
const readline = require("node:readline");
const crypto = require("node:crypto");

const MAX_RPC_BYTES = 256 * 1024;
const MAX_DIAGNOSTIC_LOG_BYTES = 128 * 1024;
const MAX_DIAGNOSTIC_LINE_BYTES = 8 * 1024;
const MAX_OPEN_WEB_REQUEST_BYTES = 4096;
const MAX_PROCESSED_REQUEST_IDS = 1024;
const REQUEST_TIMEOUT_MS = 3000;
const POLL_INTERVAL_MS = 5000;
const POLL_PORTS = new Set([3080]);
const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/iu;
const ALLOWED_OPEN_WEB_STATUSES = new Set(["os_accepted", "failed"]);
const ALLOWED_OPEN_WEB_ERROR_CODES = new Set([
  "ffi_unavailable",
  "com_initialization_failed",
  "no_url_association",
  "access_denied",
  "shell_execution_failed",
  "unknown",
]);

const WAIT_OBJECT_0 = 0x00000000;
const WAIT_ABANDONED = 0x00000080;
const WAIT_TIMEOUT = 0x00000102;
const WAIT_FAILED = 0xffffffff;
const COINIT_APARTMENTTHREADED = 0x2;
const COINIT_DISABLE_OLE1DDE = 0x4;
const S_OK = 0;
const S_FALSE = 1;
const SEE_MASK_FLAG_NO_UI = 0x00000400;
const SW_SHOW = 5;
const EXPECTED_SHELLEXECUTEINFOW_X64_SIZE = 112;
const EXPECTED_FILE_ATTRIBUTE_TAG_INFO_SIZE = 8;
const GENERIC_READ = 0x80000000;
const FILE_SHARE_READ = 0x00000001;
const FILE_SHARE_DELETE = 0x00000004;
const OPEN_EXISTING = 3;
const FILE_FLAG_OPEN_REPARSE_POINT = 0x00200000;
const FILE_FLAG_BACKUP_SEMANTICS = 0x02000000;
const FILE_TYPE_DISK = 1;
const FILE_ATTRIBUTE_DIRECTORY = 0x00000010;
const FILE_ATTRIBUTE_DEVICE = 0x00000040;
const FILE_ATTRIBUTE_REPARSE_POINT = 0x00000400;
const FILE_ATTRIBUTE_TAG_INFO_CLASS = 9;

function buildDshWebArgs(dshEntry) {
  return [dshEntry || "", "web", "--host", "127.0.0.1", "--no-open"];
}

function isValidUuid(value) {
  return typeof value === "string" && UUID_RE.test(value);
}

function lifecycleMutexName(statusPath) {
  const normalized = path.resolve(String(statusPath || "")).toLowerCase();
  const digest = crypto.createHash("sha256").update(normalized, "utf8").digest("hex").slice(0, 32);
  return `Local\\Poverello.Dsh.AuthMonitor.${digest}`;
}

function requestMutexName(monitorSessionId) {
  if (!isValidUuid(monitorSessionId)) throw new Error("invalid-monitor-session-id");
  return `Local\\Poverello.Dsh.OpenWeb.${monitorSessionId}`;
}

function mapWin32ShellError(errorCode) {
  if (!Number.isInteger(errorCode) || errorCode === 0) return "unknown";
  if (errorCode === 1155 || errorCode === 2 || errorCode === 31) return "no_url_association";
  if (errorCode === 5) return "access_denied";
  return "shell_execution_failed";
}

const cachedWin32Ffi = new Map();

function createWin32Ffi(koffiModulePath) {
  if (process.platform !== "win32") return null;
  if (typeof koffiModulePath !== "string" || !path.isAbsolute(koffiModulePath)) return null;
  const cacheKey = path.resolve(koffiModulePath).toLowerCase();
  if (cachedWin32Ffi.has(cacheKey)) {
    return cachedWin32Ffi.get(cacheKey);
  }
  try {
    const koffi = require(koffiModulePath);
    const kernel32 = koffi.load("kernel32.dll");
    const ole32 = koffi.load("ole32.dll");
    const shell32 = koffi.load("shell32.dll");

    const SHELLEXECUTEINFOW = koffi.struct({
      cbSize: "uint32",
      fMask: "uint32",
      hwnd: "void*",
      lpVerb: "str16",
      lpFile: "str16",
      lpParameters: "str16",
      lpDirectory: "str16",
      nShow: "int32",
      hInstApp: "void*",
      lpIDList: "void*",
      lpClass: "str16",
      hkeyClass: "void*",
      dwHotKey: "uint32",
      hIconOrMonitor: "void*",
      hProcess: "void*",
    });

    const structSize = koffi.sizeof(SHELLEXECUTEINFOW);
    if (process.arch === "x64" && structSize !== EXPECTED_SHELLEXECUTEINFOW_X64_SIZE) {
      return null;
    }

    const FILE_ATTRIBUTE_TAG_INFO = koffi.struct({
      FileAttributes: "uint32",
      ReparseTag: "uint32",
    });
    const fileAttributeTagInfoSize = koffi.sizeof(FILE_ATTRIBUTE_TAG_INFO);
    if (fileAttributeTagInfoSize !== EXPECTED_FILE_ATTRIBUTE_TAG_INFO_SIZE) {
      return null;
    }

    const ffi = {
      structSize,
      fileAttributeTagInfoSize,
      CreateMutexW: kernel32.func("void* __stdcall CreateMutexW(void* lpMutexAttributes, bool bInitialOwner, str16 lpName)"),
      WaitForSingleObject: kernel32.func("uint32 __stdcall WaitForSingleObject(void* hHandle, uint32 dwMilliseconds)"),
      ReleaseMutex: kernel32.func("bool __stdcall ReleaseMutex(void* hMutex)"),
      CloseHandle: kernel32.func("bool __stdcall CloseHandle(void* hObject)"),
      GetLastError: kernel32.func("uint32 __stdcall GetLastError()"),
      CreateFileW: kernel32.func("intptr __stdcall CreateFileW(str16 lpFileName, uint32 dwDesiredAccess, uint32 dwShareMode, void* lpSecurityAttributes, uint32 dwCreationDisposition, uint32 dwFlagsAndAttributes, void* hTemplateFile)"),
      GetFileType: kernel32.func("uint32 __stdcall GetFileType(intptr hFile)"),
      GetFileInformationByHandleEx: kernel32.func("__stdcall", "GetFileInformationByHandleEx", "bool", ["intptr", "int32", koffi.out(koffi.pointer(FILE_ATTRIBUTE_TAG_INFO)), "uint32"]),
      GetFileSizeEx: kernel32.func("bool __stdcall GetFileSizeEx(intptr hFile, _Out_ int64* lpFileSize)"),
      ReadFile: kernel32.func("bool __stdcall ReadFile(intptr hFile, _Out_ uint8* lpBuffer, uint32 nNumberOfBytesToRead, _Out_ uint32* lpNumberOfBytesRead, void* lpOverlapped)"),
      CloseFileHandle: kernel32.func("bool __stdcall CloseHandle(intptr hObject)"),
      CoInitializeEx: ole32.func("int32 __stdcall CoInitializeEx(void* pvReserved, uint32 dwCoInit)"),
      CoUninitialize: ole32.func("void __stdcall CoUninitialize()"),
      ShellExecuteExW: shell32.func("__stdcall", "ShellExecuteExW", "bool", [koffi.pointer(SHELLEXECUTEINFOW)]),
    };
    cachedWin32Ffi.set(cacheKey, ffi);
    return ffi;
  } catch {
    return null;
  }
}

function acquireNamedMutex(name, ffi) {
  if (!ffi) return { outcome: "unavailable", handle: null };
  let handle = null;
  try {
    handle = ffi.CreateMutexW(null, false, name);
    if (!handle) return { outcome: "failed", handle: null };
    const waitResult = ffi.WaitForSingleObject(handle, 0);
    if (waitResult === WAIT_OBJECT_0) {
      return { outcome: "acquired", handle };
    }
    if (waitResult === WAIT_ABANDONED) {
      return { outcome: "abandoned", handle };
    }
    if (waitResult === WAIT_TIMEOUT) {
      try { ffi.CloseHandle(handle); } catch {}
      return { outcome: "busy", handle: null };
    }
    try { ffi.CloseHandle(handle); } catch {}
    return { outcome: "failed", handle: null };
  } catch {
    if (handle) {
      try { ffi.CloseHandle(handle); } catch {}
    }
    return { outcome: "failed", handle: null };
  }
}

function releaseNamedMutex(handle, ffi) {
  if (!handle || !ffi) return;
  try { ffi.ReleaseMutex(handle); } catch {}
  try { ffi.CloseHandle(handle); } catch {}
}

function openUrlWithShellExecuteExW(urlString, ffi) {
  if (!ffi) {
    return { status: "failed", error_code: "ffi_unavailable" };
  }
  const parsed = parseLaunchUrl(urlString);
  if (!parsed) {
    return { status: "failed", error_code: "unknown" };
  }
  let comInitialized = false;
  try {
    const hr = ffi.CoInitializeEx(null, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (hr === S_OK || hr === S_FALSE) {
      comInitialized = true;
    } else {
      return { status: "failed", error_code: "com_initialization_failed" };
    }
    const info = {
      cbSize: ffi.structSize,
      fMask: SEE_MASK_FLAG_NO_UI,
      hwnd: null,
      lpVerb: "open",
      lpFile: parsed.url,
      lpParameters: null,
      lpDirectory: null,
      nShow: SW_SHOW,
      hInstApp: null,
      lpIDList: null,
      lpClass: null,
      hkeyClass: null,
      dwHotKey: 0,
      hIconOrMonitor: null,
      hProcess: null,
    };
    const ok = ffi.ShellExecuteExW(info);
    if (ok) {
      return { status: "os_accepted", error_code: null };
    }
    const lastError = ffi.GetLastError();
    return { status: "failed", error_code: mapWin32ShellError(lastError) };
  } catch {
    return { status: "failed", error_code: "shell_execution_failed" };
  } finally {
    if (comInitialized) {
      try { ffi.CoUninitialize(); } catch {}
    }
  }
}

function isLoopbackHostname(hostname) {
  const normalized = hostname.toLowerCase().replace(/^\[|\]$/g, "");
  return normalized === "127.0.0.1" || normalized === "::1" || normalized === "localhost";
}

function parseLaunchUrl(line) {
  const match = String(line || "").match(/https?:\/\/[^\s"'<>]+/i);
  if (!match) return null;
  let url;
  try {
    url = new URL(match[0].replace(/[),.;]+$/u, ""));
  } catch {
    return null;
  }
  const tokens = url.searchParams.getAll("token");
  if (
    !isLoopbackHostname(url.hostname) ||
    (url.protocol !== "http:" && url.protocol !== "https:") ||
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    tokens.length !== 1 ||
    !/^[A-Za-z0-9_-]{20,256}$/u.test(tokens[0])
  ) return null;
  return { origin: url.origin, token: tokens[0], host: url.host, url: url.toString() };
}

function sanitizeConsoleLine(line, sensitiveValues = new Set()) {
  let safe = String(line)
    .replace(/(https?:\/\/[^\s"'<>]*?\?[^\s"'<>]*?)token=[^&\s"'<>]*/giu, "$1token=[redacted]")
    .replace(/((?:api[_-]?key|authorization|cookie|credential(?:Ref|Reference)?)["']?\s*[:=]\s*["']?)[^\s,"';&}]*/giu, "$1[redacted]")
    .replace(/\bsk-[A-Za-z0-9_-]{20,}\b/gu, "[redacted-api-key]")
    .replace(/\b[A-Z][A-Z0-9_]*API[A-Z0-9_]*KEY[A-Z0-9_]*\b/gu, "[credential reference]");
  for (const value of sensitiveValues) {
    if (value) safe = safe.replaceAll(value, "[redacted]");
  }
  return safe;
}

function appendDiagnosticLog(filePath, line) {
  try {
    const timestamp = new Date().toISOString();
    const safeLine = sanitizeConsoleLine(line);
    let record = Buffer.from(`${timestamp} ${safeLine}\n`, "utf8");
    if (record.length > MAX_DIAGNOSTIC_LINE_BYTES) {
      record = Buffer.concat([
        record.subarray(0, MAX_DIAGNOSTIC_LINE_BYTES - 24),
        Buffer.from("… [line truncated]\n", "utf8"),
      ]);
    }
    fs.mkdirSync(path.dirname(filePath), { recursive: true });
    let tail = Buffer.alloc(0);
    try {
      const size = fs.statSync(filePath).size;
      const length = Math.min(size, MAX_DIAGNOSTIC_LOG_BYTES - record.length);
      if (length > 0) {
        const fd = fs.openSync(filePath, "r");
        try {
          tail = Buffer.alloc(length);
          fs.readSync(fd, tail, 0, length, size - length);
        } finally {
          fs.closeSync(fd);
        }
      }
    } catch (error) {
      if (error?.code !== "ENOENT") throw error;
    }
    const safeContent = Buffer.concat([tail, record]);
    const tempPath = `${filePath}.${process.pid}.tmp`;
    fs.writeFileSync(tempPath, safeContent, { mode: 0o600 });
    fs.renameSync(tempPath, filePath);
    return true;
  } catch {
    return false;
  }
}

function classifyChildExit({ spawnError, code, signal }) {
  if (spawnError) return "spawn_failed";
  if (Number.isInteger(code) && code === 0) return "exited_successfully";
  if (Number.isInteger(code) && code !== 0) return "exited_with_error";
  if (signal) return "terminated_by_signal";
  return "exit_unknown";
}

function makeExitDiagnostic(start, result) {
  const endedAt = result.ended_at || new Date().toISOString();
  const outcome = classifyChildExit(result);
  const errorText = result.spawnError
    ? sanitizeConsoleLine(result.spawnError.message || String(result.spawnError))
    : (typeof result.error === "string" ? sanitizeConsoleLine(result.error) : null);
  return {
    ...start,
    outcome,
    ended_at: endedAt,
    exit_code: Number.isInteger(result.code) ? result.code : null,
    exit_signal: typeof result.signal === "string" ? result.signal : null,
    error: errorText,
  };
}

function readBoundedJson(response) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let size = 0;
    response.on("data", (chunk) => {
      size += chunk.length;
      if (size > MAX_RPC_BYTES) {
        response.destroy();
        reject(new Error("response-too-large"));
        return;
      }
      chunks.push(chunk);
    });
    response.on("end", () => {
      try { resolve(JSON.parse(Buffer.concat(chunks).toString("utf8"))); }
      catch { reject(new Error("invalid-json")); }
    });
    response.on("error", () => reject(new Error("transport-error")));
  });
}

function requestJson(url, options = {}) {
  return new Promise((resolve, reject) => {
    const transport = url.protocol === "https:" ? https : http;
    const req = transport.request(url, {
      method: options.method || "GET",
      headers: options.headers || {},
      timeout: REQUEST_TIMEOUT_MS,
    }, (res) => {
      readBoundedJson(res).then((body) => resolve({ statusCode: res.statusCode || 0, headers: res.headers, body }), reject);
    });
    req.on("timeout", () => req.destroy(new Error("timeout")));
    req.on("error", () => reject(new Error("transport-error")));
    if (options.body) req.write(options.body);
    req.end();
  });
}

function requestStatus(url, options = {}) {
  return new Promise((resolve, reject) => {
    const transport = url.protocol === "https:" ? https : http;
    const req = transport.request(url, {
      method: options.method || "GET",
      headers: options.headers || {},
      timeout: REQUEST_TIMEOUT_MS,
    }, (res) => {
      let size = 0;
      res.on("data", (chunk) => { size += chunk.length; if (size > MAX_RPC_BYTES) res.destroy(); });
      res.on("end", () => resolve({ statusCode: res.statusCode || 0, headers: res.headers }));
      res.on("error", () => reject(new Error("transport-error")));
    });
    req.on("timeout", () => req.destroy(new Error("timeout")));
    req.on("error", () => reject(new Error("transport-error")));
    req.end();
  });
}

async function exchangeApiOperatorCookie(launch) {
  const url = new URL("/connect", launch.origin);
  url.searchParams.set("token", launch.token);
  url.searchParams.set("interactions", "none");
  const response = await requestStatus(url, { headers: { host: launch.host } });
  if (response.statusCode !== 302) throw new Error("token-exchange-rejected");
  const location = response.headers.location;
  if (location !== "./api/remote.mux") throw new Error("unexpected-token-redirect");
  const cookies = response.headers["set-cookie"];
  if (!Array.isArray(cookies) || cookies.length !== 1) throw new Error("cookie-missing");
  const pair = cookies[0].split(";", 1)[0];
  const separator = pair.indexOf("=");
  const name = separator < 0 ? "" : pair.slice(0, separator);
  const value = separator < 0 ? "" : pair.slice(separator + 1);
  if (!/^dsh-auth-[A-Za-z0-9_-]+$/u.test(name) || !/^v2\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$/u.test(value)) throw new Error("cookie-invalid");
  return pair;
}

async function callRpc(origin, host, cookie, method, args = {}) {
  if (!/^[A-Za-z0-9_$.-]+\/[A-Za-z0-9_$.-]+$/u.test(method)) throw new Error("rpc-method-invalid");
  const rpcId = crypto.randomUUID();
  const url = new URL(`/api/${method}`, origin);
  const body = JSON.stringify({ type: "client-request", rpcId, method, payload: { args } });
  const response = await requestJson(url, {
    method: "POST",
    headers: {
      host,
      origin,
      cookie,
      "content-type": "application/json",
      accept: "application/json",
      "content-length": Buffer.byteLength(body),
    },
    body,
  });
  const envelope = response.body;
  if (!String(response.headers["content-type"] || "").toLowerCase().startsWith("application/json") || response.statusCode !== 200 || !envelope || envelope.type !== "server-response" || envelope.rpcId !== rpcId || !envelope.result || envelope.result.ok !== true) {
    throw new Error("rpc-rejected");
  }
  return envelope.result.value;
}

function valueAtPath(root, segments) {
  let value = root;
  for (const segment of segments) {
    if (!value || typeof value !== "object" || !Object.prototype.hasOwnProperty.call(value, segment)) return undefined;
    value = value[segment];
  }
  return value;
}

async function readApiKeyConfigured(rpc, onReference = () => {}) {
  const providers = await rpc("llm/listConfigurableProviders", {});
  if (!Array.isArray(providers)) throw new Error("provider-list-invalid");
  const matches = providers.filter((item) => item && item.provider === "deepseek-official");
  if (matches.length !== 1 || typeof matches[0].settingsNs !== "string" || !Array.isArray(matches[0].settingsPath) || !matches[0].settingsPath.every((part) => typeof part === "string")) throw new Error("provider-descriptor-invalid");

  const settings = await rpc("settings/describe", {});
  if (!settings || !Array.isArray(settings.namespaces)) throw new Error("settings-invalid");
  const namespaces = settings.namespaces.filter((item) => item && item.ns === matches[0].settingsNs);
  if (namespaces.length !== 1) throw new Error("settings-namespace-invalid");
  const profile = valueAtPath(namespaces[0].value, matches[0].settingsPath);
  const reference = profile && typeof profile.apiKeyEnv === "string" ? profile.apiKeyEnv : null;
  if (!reference || reference.length > 160 || !/^[A-Za-z0-9_.:-]+$/u.test(reference)) throw new Error("credential-reference-invalid");
  onReference(reference);

  const metadata = await rpc("credentials/describe", { refs: [reference] });
  const entry = metadata && metadata[reference];
  if (!entry || typeof entry.configured !== "boolean") throw new Error("credential-metadata-invalid");
  return entry.configured ? "configured" : "not_configured";
}

async function readAccountCredentialState(rpc) {
  const state = await rpc("account/getState", {});
  if (!state || (state.status !== "signed-out" && state.status !== "credential-stored")) throw new Error("account-state-invalid");
  return state.status === "credential-stored" ? "credential_stored" : "signed_out";
}

async function collectAuthState(launch, cookie, onReference = () => {}) {
  const rpc = (method, args) => callRpc(launch.origin, launch.host, cookie, method, args || {});
  const [apiKey, account] = await Promise.allSettled([
    readApiKeyConfigured(rpc, onReference),
    readAccountCredentialState(rpc),
  ]);
  return {
    api_key_status: apiKey.status === "fulfilled" ? apiKey.value : "unknown",
    account_status: account.status === "fulfilled" ? account.value : "unknown",
    api_connection_status: "not_tested",
    web_status: "running",
    observed_at: new Date().toISOString(),
  };
}

function sanitizeOpenWebPending(pending, monitorSessionId) {
  if (!pending || typeof pending !== "object") return null;
  if (!isValidUuid(pending.request_id) || !isValidUuid(pending.monitor_session_id)) return null;
  if (monitorSessionId && pending.monitor_session_id !== monitorSessionId) return null;
  if (typeof pending.accepted_at !== "string") return null;
  return {
    request_id: pending.request_id,
    monitor_session_id: pending.monitor_session_id,
    accepted_at: pending.accepted_at.slice(0, 64),
  };
}

function sanitizeOpenWebResult(result, monitorSessionId) {
  if (!result || typeof result !== "object") return null;
  if (!isValidUuid(result.request_id) || !isValidUuid(result.monitor_session_id)) return null;
  if (monitorSessionId && result.monitor_session_id !== monitorSessionId) return null;
  if (!ALLOWED_OPEN_WEB_STATUSES.has(result.status)) return null;
  if (typeof result.observed_at !== "string") return null;
  const errorCode = result.error_code === null || result.error_code === undefined
    ? null
    : (ALLOWED_OPEN_WEB_ERROR_CODES.has(result.error_code) ? result.error_code : "unknown");
  return {
    request_id: result.request_id,
    monitor_session_id: result.monitor_session_id,
    status: result.status,
    observed_at: result.observed_at.slice(0, 64),
    error_code: result.status === "os_accepted" ? null : (errorCode || "unknown"),
  };
}

function writeStatus(filePath, status) {
  const diagnostic = status.diagnostic && typeof status.diagnostic === "object" ? status.diagnostic : null;
  const monitorSessionId = isValidUuid(status.monitor_session_id) ? status.monitor_session_id : null;
  const safe = {
    api_key_status: ["configured", "not_configured", "unknown"].includes(status.api_key_status) ? status.api_key_status : "unknown",
    account_status: ["credential_stored", "signed_out", "unknown"].includes(status.account_status) ? status.account_status : "unknown",
    api_connection_status: "not_tested",
    web_status: ["starting", "running", "port_conflict", "stopped", "unknown"].includes(status.web_status) ? status.web_status : "unknown",
    observed_at: new Date().toISOString(),
    monitor_session_id: monitorSessionId,
    open_web_pending: sanitizeOpenWebPending(status.open_web_pending, monitorSessionId),
    open_web_result: sanitizeOpenWebResult(status.open_web_result, monitorSessionId),
    ...(diagnostic ? {
      diagnostic: {
        outcome: ["starting", "running", "spawn_failed", "exited_successfully", "exited_with_error", "terminated_by_signal", "exit_unknown"].includes(diagnostic.outcome) ? diagnostic.outcome : "exit_unknown",
        started_at: typeof diagnostic.started_at === "string" ? diagnostic.started_at.slice(0, 64) : null,
        ended_at: typeof diagnostic.ended_at === "string" ? diagnostic.ended_at.slice(0, 64) : null,
        executable: typeof diagnostic.executable === "string" ? diagnostic.executable.slice(0, 1024) : null,
        args: Array.isArray(diagnostic.args) ? diagnostic.args.slice(0, 8).map((arg) => sanitizeConsoleLine(arg).slice(0, 256)) : [],
        cwd: typeof diagnostic.cwd === "string" ? diagnostic.cwd.slice(0, 1024) : null,
        pid: Number.isInteger(diagnostic.pid) ? diagnostic.pid : null,
        exit_code: Number.isInteger(diagnostic.exit_code) ? diagnostic.exit_code : null,
        exit_signal: typeof diagnostic.exit_signal === "string" ? diagnostic.exit_signal.slice(0, 64) : null,
        error: typeof diagnostic.error === "string" ? sanitizeConsoleLine(diagnostic.error).slice(0, 2048) : null,
        log_path: typeof diagnostic.log_path === "string" ? diagnostic.log_path.slice(0, 1024) : null,
        log_write_failed: diagnostic.log_write_failed === true,
      },
    } : {}),
  };
  const temp = `${filePath}.${process.pid}.tmp`;
  try {
    fs.mkdirSync(path.dirname(filePath), { recursive: true });
    fs.writeFileSync(temp, JSON.stringify(safe), { mode: 0o600 });
    fs.renameSync(temp, filePath);
  } catch {
    try { fs.rmSync(temp, { force: true }); } catch {}
  }
}

function isRegularNonLinkFile(targetPath) {
  try {
    const st = fs.lstatSync(targetPath);
    return st.isFile() && !st.isSymbolicLink();
  } catch {
    return false;
  }
}

function safeUnlinkRegularFile(targetPath) {
  try {
    if (!isRegularNonLinkFile(targetPath)) return false;
    fs.unlinkSync(targetPath);
    return true;
  } catch {
    return false;
  }
}

function cleanupStaleOpenWebFiles(statusPath) {
  const dir = path.dirname(statusPath);
  const base = path.basename(statusPath);
  const triggerName = `${base}.open-web`;
  const processingPrefix = `${triggerName}.processing`;
  let ok = true;
  try {
    const entries = fs.readdirSync(dir);
    for (const entry of entries) {
      if (entry === triggerName || entry.startsWith(processingPrefix)) {
        const full = path.join(dir, entry);
        try {
          const st = fs.lstatSync(full);
          if (st.isFile() && !st.isSymbolicLink()) {
            fs.unlinkSync(full);
          } else {
            ok = false;
          }
        } catch {
          ok = false;
        }
      }
    }
  } catch {
    // Directory may not exist yet; safe to ignore on startup.
  }
  return ok;
}

function validateOpenWebRequest(rawText, expectedSessionId, processedRequestIds, nowMs = Date.now()) {
  let parsed;
  try {
    parsed = JSON.parse(rawText);
  } catch {
    return { ok: false, reason: "invalid_json" };
  }
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
    return { ok: false, reason: "invalid_object" };
  }
  const keys = Object.keys(parsed);
  if (keys.length !== 4 || !["request_id", "monitor_session_id", "created_at", "expires_at"].every((k) => Object.prototype.hasOwnProperty.call(parsed, k))) {
    return { ok: false, reason: "unexpected_fields" };
  }
  if (!isValidUuid(parsed.request_id) || !isValidUuid(parsed.monitor_session_id)) {
    return { ok: false, reason: "invalid_uuid" };
  }
  if (parsed.monitor_session_id !== expectedSessionId) {
    return { ok: false, reason: "session_mismatch" };
  }
  const createdMs = Date.parse(parsed.created_at);
  const expiresMs = Date.parse(parsed.expires_at);
  if (!Number.isFinite(createdMs) || !Number.isFinite(expiresMs)) {
    return { ok: false, reason: "invalid_timestamp" };
  }
  if (createdMs > nowMs + 30_000) {
    return { ok: false, reason: "future_created_at" };
  }
  if (expiresMs < createdMs || nowMs > expiresMs) {
    return { ok: false, reason: "expired" };
  }
  if (processedRequestIds.has(parsed.request_id)) {
    return { ok: false, reason: "duplicate_request_id" };
  }
  if (processedRequestIds.size >= MAX_PROCESSED_REQUEST_IDS) {
    return { ok: false, reason: "processed_id_limit_reached" };
  }
  return { ok: true, request: parsed };
}

function isInvalidWin32Handle(handle) {
  return (
    handle === null ||
    handle === undefined ||
    handle === 0 ||
    handle === 0n ||
    handle === -1 ||
    handle === -1n
  );
}

function readRegularFileNoFollowWindows(filePath, ffi, maxBytes = MAX_OPEN_WEB_REQUEST_BYTES) {
  if (
    !ffi ||
    typeof ffi.CreateFileW !== "function" ||
    typeof ffi.GetFileType !== "function" ||
    typeof ffi.GetFileInformationByHandleEx !== "function" ||
    typeof ffi.GetFileSizeEx !== "function" ||
    typeof ffi.ReadFile !== "function" ||
    (typeof ffi.CloseFileHandle !== "function" && typeof ffi.CloseHandle !== "function")
  ) {
    return { ok: false, reason: "ffi_file_api_unavailable" };
  }
  const closeFileHandle = typeof ffi.CloseFileHandle === "function" ? ffi.CloseFileHandle : ffi.CloseHandle;
  const tagInfoSize = ffi.fileAttributeTagInfoSize || EXPECTED_FILE_ATTRIBUTE_TAG_INFO_SIZE;
  let handle = -1;
  try {
    handle = ffi.CreateFileW(
      filePath,
      GENERIC_READ,
      FILE_SHARE_READ | FILE_SHARE_DELETE,
      null,
      OPEN_EXISTING,
      FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
      null
    );
  } catch {
    return { ok: false, reason: "create_file_failed" };
  }
  if (isInvalidWin32Handle(handle)) {
    return { ok: false, reason: "invalid_handle" };
  }

  try {
    const fileType = ffi.GetFileType(handle);
    if (fileType !== FILE_TYPE_DISK) {
      return { ok: false, reason: "not_disk_file" };
    }
    const tagInfo = {};
    const infoOk = ffi.GetFileInformationByHandleEx(
      handle,
      FILE_ATTRIBUTE_TAG_INFO_CLASS,
      tagInfo,
      tagInfoSize
    );
    if (!infoOk || typeof tagInfo.FileAttributes !== "number") {
      return { ok: false, reason: "attribute_query_failed" };
    }
    const attrs = tagInfo.FileAttributes;
    if ((attrs & FILE_ATTRIBUTE_REPARSE_POINT) !== 0) {
      return { ok: false, reason: "reparse_point" };
    }
    if ((attrs & FILE_ATTRIBUTE_DIRECTORY) !== 0) {
      return { ok: false, reason: "directory" };
    }
    if ((attrs & FILE_ATTRIBUTE_DEVICE) !== 0) {
      return { ok: false, reason: "device" };
    }

    const sizeOut = [0];
    const sizeOk = ffi.GetFileSizeEx(handle, sizeOut);
    if (!sizeOk) {
      return { ok: false, reason: "size_query_failed" };
    }
    const fileSize = Number(sizeOut[0]);
    if (!Number.isSafeInteger(fileSize) || fileSize <= 0 || fileSize > maxBytes) {
      return { ok: false, reason: "invalid_file_size" };
    }

    const buf = Buffer.alloc(fileSize);
    const bytesReadOut = [0];
    const readOk = ffi.ReadFile(handle, buf, fileSize, bytesReadOut, null);
    if (!readOk) {
      return { ok: false, reason: "read_failed" };
    }
    const bytesRead = Number(bytesReadOut[0]);
    if (bytesRead !== fileSize) {
      return { ok: false, reason: "short_read" };
    }
    return { ok: true, text: buf.toString("utf8") };
  } catch {
    return { ok: false, reason: "handle_read_exception" };
  } finally {
    try { closeFileHandle(handle); } catch {}
  }
}

function processOpenWebTrigger({
  statusPath,
  monitorSessionId,
  processedRequestIds,
  getLaunch,
  isRunning,
  ffi,
  openUrl = openUrlWithShellExecuteExW,
  onStateChange,
  nowMs = () => Date.now(),
  beforeOpen = null,
}) {
  const triggerPath = `${statusPath}.open-web`;
  if (!fs.existsSync(triggerPath)) return { handled: false, reason: "absent" };

  if (!ffi) {
    return { handled: false, reason: "ffi_unavailable" };
  }

  let mutexHandle = null;
  const acq = acquireNamedMutex(requestMutexName(monitorSessionId), ffi);
  if (acq.outcome === "busy") {
    return { handled: false, reason: "mutex_busy" };
  }
  if (acq.outcome === "abandoned") {
    try {
      safeUnlinkRegularFile(triggerPath);
    } finally {
      releaseNamedMutex(acq.handle, ffi);
    }
    return { handled: false, reason: "mutex_abandoned" };
  }
  if (acq.outcome !== "acquired") {
    return { handled: false, reason: "mutex_failed" };
  }
  mutexHandle = acq.handle;

  let processingPath = null;
  try {
    if (!isRegularNonLinkFile(triggerPath)) {
      return { handled: false, reason: "not_regular_file" };
    }
    processingPath = `${triggerPath}.processing.${process.pid}.${crypto.randomUUID()}`;
    try {
      fs.renameSync(triggerPath, processingPath);
    } catch {
      processingPath = null;
      return { handled: false, reason: "rename_failed" };
    }

    if (typeof beforeOpen === "function") {
      beforeOpen(processingPath);
    }

    let rawText = "";
    if (process.platform === "win32") {
      const readRes = readRegularFileNoFollowWindows(processingPath, ffi, MAX_OPEN_WEB_REQUEST_BYTES);
      if (!readRes.ok) {
        return { handled: false, reason: readRes.reason };
      }
      rawText = readRes.text;
    } else {
      const fd = fs.openSync(processingPath, "r");
      try {
        const fstat = fs.fstatSync(fd);
        if (!fstat.isFile() || fstat.size <= 0 || fstat.size > MAX_OPEN_WEB_REQUEST_BYTES) {
          return { handled: false, reason: "invalid_file_size" };
        }
        const buf = Buffer.alloc(fstat.size);
        fs.readSync(fd, buf, 0, fstat.size, 0);
        rawText = buf.toString("utf8");
      } finally {
        try { fs.closeSync(fd); } catch {}
      }
    }

    const validation = validateOpenWebRequest(rawText, monitorSessionId, processedRequestIds, nowMs());
    if (!validation.ok) {
      return { handled: false, reason: validation.reason };
    }

    const { request_id } = validation.request;
    processedRequestIds.add(request_id);

    const currentLaunch = getLaunch();
    if (!isRunning() || !currentLaunch || !currentLaunch.url) {
      onStateChange({
        open_web_pending: null,
        open_web_result: {
          request_id,
          monitor_session_id: monitorSessionId,
          status: "failed",
          observed_at: new Date(nowMs()).toISOString(),
          error_code: "unknown",
        },
      });
      return { handled: true, status: "failed", error_code: "unknown" };
    }

    onStateChange({
      open_web_pending: {
        request_id,
        monitor_session_id: monitorSessionId,
        accepted_at: new Date(nowMs()).toISOString(),
      },
      open_web_result: null,
    });

    const outcome = openUrl(currentLaunch.url, ffi);
    const result = {
      request_id,
      monitor_session_id: monitorSessionId,
      status: outcome.status === "os_accepted" ? "os_accepted" : "failed",
      observed_at: new Date(nowMs()).toISOString(),
      error_code: outcome.status === "os_accepted" ? null : (outcome.error_code || "unknown"),
    };
    onStateChange({
      open_web_pending: null,
      open_web_result: result,
    });
    return { handled: true, ...result };
  } finally {
    if (processingPath) {
      try { fs.unlinkSync(processingPath); } catch {}
    }
    if (mutexHandle && ffi) {
      releaseNamedMutex(mutexHandle, ffi);
    }
  }
}

function reportPortOwner(port, reportedPorts) {
  if (reportedPorts.has(port)) return;
  reportedPorts.add(port);
  console.log(`\n[Poverello] TCP port ${port} is already in use. Checking the process that owns the listening port...`);
  const result = spawnSync("netstat.exe", ["-ano", "-p", "tcp"], { encoding: "utf8", windowsHide: true, timeout: 5000 });
  if (result.error || result.status !== 0) {
    console.log(`[Poverello] Could not inspect listening processes: ${result.error?.message || result.stderr || "netstat failed"}`);
    return;
  }
  const listeners = (result.stdout || "").split(/\r?\n/u).flatMap((row) => {
    const match = row.match(/^\s*TCP\s+(\S+):(\d+)\s+\S+\s+LISTENING\s+(\d+)\s*$/iu);
    return match && Number(match[2]) === port ? [{ address: match[1], pid: match[3] }] : [];
  });
  if (listeners.length === 0) {
    console.log(`[Poverello] No listener was found on port ${port}. The process may have exited before it could be inspected.`);
    return;
  }
  for (const listener of listeners) {
    const task = spawnSync("tasklist.exe", ["/FO", "CSV", "/NH", "/FI", `PID eq ${listener.pid}`], { encoding: "utf8", windowsHide: true, timeout: 5000 });
    const row = (task.stdout || "").split(/\r?\n/u).find((line) => line.trim().startsWith("\""));
    const image = row?.match(/^"([^"]+)","\d+"/u)?.[1];
    console.log(`[Poverello] Listener: ${listener.address}:${port} — ${image || "process name unavailable"} (PID ${listener.pid})`);
  }
}

function listenerPids(port) {
  const result = spawnSync("netstat.exe", ["-ano", "-p", "tcp"], { encoding: "utf8", windowsHide: true, timeout: 5000 });
  if (result.error || result.status !== 0) return null;
  const pids = (result.stdout || "").split(/\r?\n/u).flatMap((row) => {
    const match = row.match(/^\s*TCP\s+(\S+):(\d+)\s+\S+\s+LISTENING\s+(\d+)\s*$/iu);
    return match && Number(match[2]) === port ? [Number(match[3])] : [];
  });
  return pids;
}

function isOnlyOwnedListener(pids, childPid) {
  return Array.isArray(pids) && pids.length === 1 && pids[0] === childPid;
}

function createQueuedPoller(task) {
  let running = false;
  let queued = false;
  return function requestPoll() {
    if (running) {
      queued = true;
      return;
    }
    running = true;
    void (async () => {
      try {
        do {
          queued = false;
          await task();
        } while (queued);
      } catch {
        // The monitor task owns safe status reporting; never surface raw failures here.
      } finally {
        running = false;
      }
    })();
  };
}

async function waitForOwnedListener(launch, child) {
  for (let attempt = 0; attempt < 10; attempt += 1) {
    const pids = listenerPids(Number(new URL(launch.origin).port || 80));
    if (pids === null) throw new Error("listener-check-failed");
    if (pids.length > 0) {
      if (!isOnlyOwnedListener(pids, child.pid)) throw new Error("listener-not-owned");
      return;
    }
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
  throw new Error("listener-not-ready");
}

function runMonitor(dshEntry, statusPath, koffiModulePath = null) {
  if (!path.isAbsolute(dshEntry) || !fs.existsSync(dshEntry)) throw new Error("dsh-entry-invalid");
  const ffi = createWin32Ffi(koffiModulePath);
  let lifecycleMutexHandle = null;
  if (process.platform === "win32") {
    if (!ffi) {
      console.error("[Poverello] Windows FFI/mutex runtime (Koffi) is unavailable; refusing to start monitor without single-flight mutex.");
      process.exitCode = 1;
      return;
    }
    const acq = acquireNamedMutex(lifecycleMutexName(statusPath), ffi);
    if (acq.outcome === "busy" || acq.outcome === "failed") {
      console.error("[Poverello] Another DeepSeek Harness monitor is already running for this status path.");
      process.exitCode = 1;
      return;
    }
    if (acq.outcome === "acquired" || acq.outcome === "abandoned") {
      lifecycleMutexHandle = acq.handle;
    }
  }
  const releaseLifecycle = () => {
    if (lifecycleMutexHandle && ffi) {
      const h = lifecycleMutexHandle;
      lifecycleMutexHandle = null;
      releaseNamedMutex(h, ffi);
    }
  };
  process.once("exit", releaseLifecycle);

  const monitorSessionId = crypto.randomUUID();
  const processedRequestIds = new Set();
  let openWebPending = null;
  let openWebResult = null;
  let currentAuthFields = {
    api_key_status: "unknown",
    account_status: "unknown",
    api_connection_status: "not_tested",
    web_status: "starting",
  };

  const args = buildDshWebArgs(dshEntry);
  const startedAt = new Date().toISOString();
  const logPath = path.join(path.dirname(statusPath), "dsh-web-startup.log");
  const startDiagnostic = {
    outcome: "starting",
    started_at: startedAt,
    ended_at: null,
    executable: process.execPath,
    args: [...args],
    cwd: process.cwd(),
    pid: null,
    exit_code: null,
    exit_signal: null,
    error: null,
    log_path: logPath,
    log_write_failed: false,
  };
  let diagnostic = { ...startDiagnostic };
  let logWriteFailed = !appendDiagnosticLog(logPath,
    `launch starting executable=${process.execPath} args=${JSON.stringify(args)} cwd=${process.cwd()}`);

  const commitSnapshot = () => {
    writeStatus(statusPath, {
      ...currentAuthFields,
      monitor_session_id: monitorSessionId,
      open_web_pending: openWebPending,
      open_web_result: openWebResult,
      diagnostic,
    });
  };

  // Initialize fresh session snapshot before invalidating stale trigger files
  commitSnapshot();
  const staleCleaned = cleanupStaleOpenWebFiles(statusPath);

  const child = spawn(process.execPath, args, {
    stdio: ["inherit", "pipe", "pipe"],
    windowsHide: false,
  });
  const reportedPorts = new Set();
  const refreshPath = `${statusPath}.refresh`;
  let launch = null;
  let cookie = null;
  let stopped = false;
  let exchanging = false;
  let terminalWebStatus = "stopped";
  let lastPollAt = 0;
  let lastStderrLine = null;
  const sensitiveValues = new Set();
  diagnostic = { ...diagnostic, pid: child.pid ?? null, log_write_failed: logWriteFailed };
  commitSnapshot();

  const requestPoll = createQueuedPoller(async () => {
    if (!launch || !cookie || stopped) return;
    lastPollAt = Date.now();
    try {
      const state = await collectAuthState(launch, cookie, (reference) => sensitiveValues.add(reference));
      currentAuthFields = {
        api_key_status: state.api_key_status,
        account_status: state.account_status,
        api_connection_status: "not_tested",
        web_status: state.web_status,
      };
      commitSnapshot();
    } catch {
      currentAuthFields = {
        api_key_status: "unknown",
        account_status: "unknown",
        api_connection_status: "not_tested",
        web_status: terminalWebStatus,
      };
      commitSnapshot();
    }
  });

  function forward(stream, destination, streamName) {
    const lines = readline.createInterface({ input: stream });
    lines.on("line", (line) => {
      if (!launch) {
        const parsed = parseLaunchUrl(line);
        if (parsed) {
          launch = parsed;
          sensitiveValues.add(parsed.token);
        }
      }
      const safeLine = sanitizeConsoleLine(line, sensitiveValues);
      if (streamName === "stderr" && safeLine.trim()) lastStderrLine = safeLine.slice(0, 2048);
      destination.write(`${safeLine}\n`);
      if (!appendDiagnosticLog(logPath, safeLine)) {
        logWriteFailed = true;
        diagnostic = { ...diagnostic, log_write_failed: true };
        commitSnapshot();
      }
      const match = line.match(/EADDRINUSE[^\r\n]*?:(\d{1,5})\b/iu);
      if (match) {
        const port = Number(match[1]);
        if (POLL_PORTS.has(port)) {
          stopped = true;
          launch = null;
          cookie = null;
          openWebPending = null;
          terminalWebStatus = "port_conflict";
          diagnostic = { ...diagnostic, outcome: "running" };
          currentAuthFields = {
            api_key_status: "unknown",
            account_status: "unknown",
            api_connection_status: "not_tested",
            web_status: "port_conflict",
          };
          commitSnapshot();
        }
        reportPortOwner(port, reportedPorts);
      }
      if (launch && !cookie && !exchanging && !stopped) {
        const captured = launch;
        exchanging = true;
        waitForOwnedListener(captured, child).then(() => {
          if (stopped || launch !== captured) throw new Error("host-stopped");
          terminalWebStatus = "running";
          diagnostic = { ...diagnostic, outcome: "running" };
          currentAuthFields = {
            ...currentAuthFields,
            web_status: "running",
          };
          commitSnapshot();
          return exchangeApiOperatorCookie(captured);
        }).then((value) => {
          if (stopped || launch !== captured) return;
          terminalWebStatus = "running";
          cookie = value;
          requestPoll();
        }).catch(() => {
          if (!stopped) {
            currentAuthFields = {
              api_key_status: "unknown",
              account_status: "unknown",
              api_connection_status: "not_tested",
              web_status: terminalWebStatus,
            };
            commitSnapshot();
          }
        }).finally(() => { exchanging = false; });
      }
    });
  }

  forward(child.stdout, process.stdout, "stdout");
  forward(child.stderr, process.stderr, "stderr");
  child.on("error", (error) => {
    stopped = true;
    launch = null;
    cookie = null;
    openWebPending = null;
    safeUnlinkRegularFile(`${statusPath}.open-web`);
    const safeError = sanitizeConsoleLine(error?.message || "Could not start the installed DeepSeek Harness CLI.", sensitiveValues);
    diagnostic = makeExitDiagnostic(startDiagnostic, { spawnError: new Error(safeError), ended_at: new Date().toISOString() });
    diagnostic.pid = child.pid ?? null;
    diagnostic.log_write_failed = !appendDiagnosticLog(logPath, `[monitor] spawn error: ${safeError}`) || logWriteFailed;
    logWriteFailed = diagnostic.log_write_failed;
    currentAuthFields = {
      api_key_status: "unknown",
      account_status: "unknown",
      api_connection_status: "not_tested",
      web_status: "stopped",
    };
    commitSnapshot();
    console.error(`[Poverello] Could not start the installed DeepSeek Harness CLI: ${safeError}`);
  });
  child.on("close", (code, signal) => {
    stopped = true;
    cookie = null;
    launch = null;
    openWebPending = null;
    safeUnlinkRegularFile(`${statusPath}.open-web`);
    const finalWebStatus = terminalWebStatus === "port_conflict" ? "port_conflict" : "stopped";
    if (diagnostic.outcome === "spawn_failed") {
      diagnostic = { ...diagnostic, ended_at: new Date().toISOString(), exit_code: Number.isInteger(code) ? code : null, exit_signal: signal || null };
    } else {
      diagnostic = makeExitDiagnostic(startDiagnostic, { code, signal, error: lastStderrLine, ended_at: new Date().toISOString() });
    }
    diagnostic.pid = child.pid ?? null;
    diagnostic.log_write_failed = !appendDiagnosticLog(logPath,
      `[monitor] dsh web exited outcome=${diagnostic.outcome} code=${code ?? "unknown"} signal=${signal || "none"}`) || logWriteFailed;
    logWriteFailed = diagnostic.log_write_failed;
    currentAuthFields = {
      api_key_status: "unknown",
      account_status: "unknown",
      api_connection_status: "not_tested",
      web_status: finalWebStatus,
    };
    commitSnapshot();
    releaseLifecycle();
    console.log(`[Poverello] dsh web exited (code ${code ?? "unknown"}${signal ? `, signal ${signal}` : ""}). Diagnostics: ${logPath}`);
    if (process.stdin.isTTY) {
      console.log("Press Enter to close this window.");
      process.stdin.resume();
      process.stdin.once("data", () => process.exit(code ?? 1));
    }
  });
  const timer = setInterval(() => {
    try {
      if (staleCleaned && !stopped && terminalWebStatus === "running" && launch) {
        processOpenWebTrigger({
          statusPath,
          monitorSessionId,
          processedRequestIds,
          getLaunch: () => launch,
          isRunning: () => !stopped && terminalWebStatus === "running",
          ffi,
          onStateChange: (patch) => {
            if (Object.prototype.hasOwnProperty.call(patch, "open_web_pending")) {
              openWebPending = patch.open_web_pending;
            }
            if (Object.prototype.hasOwnProperty.call(patch, "open_web_result")) {
              openWebResult = patch.open_web_result;
            }
            commitSnapshot();
          },
        });
      }
    } catch {}
    try {
      if (launch && cookie && fs.existsSync(refreshPath)) {
        fs.rmSync(refreshPath, { force: true });
        requestPoll();
      }
    } catch {}
    if (launch && cookie && Date.now() - lastPollAt >= POLL_INTERVAL_MS) requestPoll();
  }, 250);
  timer.unref();
}

module.exports = {
  acquireNamedMutex,
  appendDiagnosticLog,
  buildDshWebArgs,
  callRpc,
  classifyChildExit,
  cleanupStaleOpenWebFiles,
  collectAuthState,
  createQueuedPoller,
  createWin32Ffi,
  exchangeApiOperatorCookie,
  EXPECTED_SHELLEXECUTEINFOW_X64_SIZE,
  isLoopbackHostname,
  isOnlyOwnedListener,
  isValidUuid,
  lifecycleMutexName,
  MAX_DIAGNOSTIC_LOG_BYTES,
  MAX_PROCESSED_REQUEST_IDS,
  makeExitDiagnostic,
  mapWin32ShellError,
  openUrlWithShellExecuteExW,
  parseLaunchUrl,
  processOpenWebTrigger,
  readAccountCredentialState,
  readApiKeyConfigured,
  readRegularFileNoFollowWindows,
  releaseNamedMutex,
  requestMutexName,
  sanitizeConsoleLine,
  sanitizeOpenWebPending,
  sanitizeOpenWebResult,
  validateOpenWebRequest,
  valueAtPath,
  WAIT_ABANDONED,
  WAIT_FAILED,
  WAIT_OBJECT_0,
  WAIT_TIMEOUT,
  writeStatus,
};

if (require.main === module) {
  const dshEntry = process.argv[2];
  const statusPath = process.argv[3];
  const koffiModulePath = process.argv[4] || null;
  try { runMonitor(dshEntry, statusPath, koffiModulePath); }
  catch (error) {
    const safeError = sanitizeConsoleLine(error?.message || "Could not initialize the DeepSeek Harness monitor.");
    const logPath = statusPath ? path.join(path.dirname(statusPath), "dsh-web-startup.log") : null;
    const diagnostic = {
      outcome: "spawn_failed",
      started_at: new Date().toISOString(),
      ended_at: new Date().toISOString(),
      executable: process.execPath,
      args: buildDshWebArgs(dshEntry),
      cwd: process.cwd(),
      pid: null,
      exit_code: null,
      exit_signal: null,
      error: safeError,
      log_path: logPath,
      log_write_failed: logPath ? !appendDiagnosticLog(logPath, `[monitor] startup error: ${safeError}`) : true,
    };
    if (statusPath) {
      writeStatus(statusPath, { api_key_status: "unknown", account_status: "unknown", web_status: "stopped", diagnostic });
    }
    console.error(`[Poverello] Could not initialize the DeepSeek Harness monitor: ${safeError}`);
    process.exitCode = 1;
  }
}
