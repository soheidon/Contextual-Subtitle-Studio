import { invoke } from "@tauri-apps/api/core";
import { message } from "@tauri-apps/plugin-dialog";
import { check, type DownloadEvent, type Update } from "@tauri-apps/plugin-updater";
import { useAppLogStore } from "../stores/useAppLogStore";

export type AppUpdaterState =
  | "idle"
  | "checking"
  | "current"
  | "available"
  | "installing"
  | "error";

export interface UpdateHandle {
  version: string;
  downloadAndInstall(onEvent?: (event: DownloadEvent) => void): Promise<void>;
  close(): Promise<void>;
}

export interface UpdaterNotification {
  title: string;
  message: string;
  type: "info" | "error";
}

export type UpdaterLogLevel = "info" | "warning" | "error";

export interface AppUpdaterDeps {
  isConfigured: () => Promise<boolean>;
  checkForUpdate: () => Promise<UpdateHandle | null>;
  restartApp: () => Promise<void>;
  notify?: (notification: UpdaterNotification) => Promise<void> | void;
  log?: (level: UpdaterLogLevel, msg: string) => void;
}

export interface AppUpdaterSnapshot {
  state: AppUpdaterState;
  availableVersion: string | null;
  progressPercent: number | null;
  errorMessage: string | null;
}

const LOG_SOURCE = "アップデーター";

const defaultDeps: AppUpdaterDeps = {
  isConfigured: async () => {
    try {
      return await invoke<boolean>("is_updater_configured");
    } catch (err: unknown) {
      const detail = err instanceof Error ? err.message : String(err);
      useAppLogStore
        .getState()
        .addLog("error", LOG_SOURCE, `アップデーター設定確認に失敗しました: ${detail}`);
      return false;
    }
  },
  checkForUpdate: async () => (await check()) as Update | null,
  restartApp: async () => {
    await invoke("restart_app_for_update");
  },
  notify: async (notification) => {
    await message(notification.message, {
      title: notification.title,
      kind: notification.type === "error" ? "error" : "info",
    });
  },
  log: (level, msg) => {
    useAppLogStore.getState().addLog(level, LOG_SOURCE, msg);
    if (level === "error") {
      console.error(`[${LOG_SOURCE}] ${msg}`);
    }
  },
};

export function createAppUpdaterController(
  deps: AppUpdaterDeps = defaultDeps,
  onChange?: (snapshot: AppUpdaterSnapshot) => void,
) {
  const notifyFn = deps.notify ?? defaultDeps.notify!;
  const logFn = deps.log ?? defaultDeps.log!;
  let state: AppUpdaterState = "idle";
  let availableVersion: string | null = null;
  let progressPercent: number | null = null;
  let errorMessage: string | null = null;
  let currentUpdate: UpdateHandle | null = null;

  function getSnapshot(): AppUpdaterSnapshot {
    return {
      state,
      availableVersion,
      progressPercent,
      errorMessage,
    };
  }

  function emit(): void {
    onChange?.(getSnapshot());
  }

  async function closeCurrentUpdate(except?: UpdateHandle | null): Promise<void> {
    if (currentUpdate && currentUpdate !== except) {
      const prev = currentUpdate;
      currentUpdate = null;
      try {
        await prev.close();
      } catch {
        // Ignore close errors during cleanup
      }
    }
  }

  async function checkForUpdates(): Promise<void> {
    if (state === "checking" || state === "installing") {
      return;
    }
    state = "checking";
    errorMessage = null;
    progressPercent = null;
    emit();

    let notifyPayload: UpdaterNotification | null = null;

    try {
      const configured = await deps.isConfigured();
      if (!configured) {
        await closeCurrentUpdate();
        availableVersion = null;
        state = "idle";
        const msg =
          "署名公開鍵（plugins.updater.pubkey）が未設定のため更新確認は無効です。";
        logFn("warning", msg);
        notifyPayload = {
          title: "アップデート確認",
          message: msg,
          type: "info",
        };
        return;
      }

      logFn("info", "アップデートを確認中...");
      const nextUpdate = await deps.checkForUpdate();
      await closeCurrentUpdate(nextUpdate);
      currentUpdate = nextUpdate;

      if (nextUpdate) {
        availableVersion = nextUpdate.version;
        state = "available";
        logFn("info", `新しいバージョン v${nextUpdate.version} が利用可能です。`);
      } else {
        availableVersion = null;
        state = "current";
        logFn("info", "現在最新版です。");
        notifyPayload = {
          title: "アップデート確認",
          message: "現在最新版です。",
          type: "info",
        };
      }
    } catch (err: unknown) {
      await closeCurrentUpdate();
      availableVersion = null;
      errorMessage = err instanceof Error ? err.message : String(err);
      state = "error";
      logFn("error", `アップデートの確認に失敗しました: ${errorMessage}`);
      notifyPayload = {
        title: "アップデート確認失敗",
        message: `アップデートの確認に失敗しました。\n${errorMessage}`,
        type: "error",
      };
    } finally {
      emit();
      if (notifyPayload) {
        await notifyFn(notifyPayload);
      }
    }
  }

  async function installAvailableUpdate(): Promise<void> {
    if (state !== "available" || !currentUpdate) {
      return;
    }
    const targetUpdate = currentUpdate;
    state = "installing";
    progressPercent = 0;
    errorMessage = null;
    emit();

    let totalBytes = 0;
    let downloadedBytes = 0;

    try {
      logFn("info", `v${targetUpdate.version} のダウンロードとインストールを開始しました。`);
      await targetUpdate.downloadAndInstall((event) => {
        if (event.event === "Started") {
          totalBytes = event.data.contentLength ?? 0;
          downloadedBytes = 0;
          progressPercent = totalBytes > 0 ? 0 : null;
          emit();
        } else if (event.event === "Progress") {
          downloadedBytes += event.data.chunkLength;
          if (totalBytes > 0) {
            progressPercent = Math.min(100, Math.round((downloadedBytes / totalBytes) * 100));
          }
          emit();
        } else if (event.event === "Finished") {
          progressPercent = 100;
          emit();
        }
      });

      await closeCurrentUpdate();
      logFn("info", `v${targetUpdate.version} のインストールが完了しました。アプリを再起動します。`);
      await deps.restartApp();
    } catch (err: unknown) {
      errorMessage = err instanceof Error ? err.message : String(err);
      state = "error";
      logFn("error", `アップデートの適用に失敗しました: ${errorMessage}`);
      emit();
      await notifyFn({
        title: "アップデート失敗",
        message: `アップデートの適用に失敗しました。\n${errorMessage}`,
        type: "error",
      });
    }
  }

  async function dispose(): Promise<void> {
    await closeCurrentUpdate();
  }

  return {
    getSnapshot,
    checkForUpdates,
    installAvailableUpdate,
    dispose,
  };
}
