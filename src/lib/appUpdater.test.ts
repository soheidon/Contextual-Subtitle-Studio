import { describe, expect, it, vi } from "vitest";
import { createAppUpdaterController, type UpdateHandle } from "./appUpdater";

describe("appUpdater controller", () => {
  it("skips checkForUpdate and notifies when updater pubkey is not configured", async () => {
    const checkForUpdate = vi.fn();
    const notify = vi.fn();
    const ctrl = createAppUpdaterController({
      isConfigured: vi.fn().mockResolvedValue(false),
      checkForUpdate,
      restartApp: vi.fn(),
      notify,
    });

    await ctrl.checkForUpdates();

    expect(checkForUpdate).not.toHaveBeenCalled();
    expect(ctrl.getSnapshot().state).toBe("idle");
    expect(notify).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "アップデート確認",
        type: "info",
        message: expect.stringContaining("plugins.updater.pubkey"),
      }),
    );
  });

  it("transitions idle -> checking -> current and notifies when up to date", async () => {
    const states: string[] = [];
    const notify = vi.fn();
    const ctrl = createAppUpdaterController(
      {
        isConfigured: vi.fn().mockResolvedValue(true),
        checkForUpdate: vi.fn().mockResolvedValue(null),
        restartApp: vi.fn(),
        notify,
      },
      (snap) => states.push(snap.state),
    );

    await ctrl.checkForUpdates();

    expect(states).toEqual(["checking", "current"]);
    expect(notify).toHaveBeenCalledWith({
      title: "アップデート確認",
      message: "現在最新版です。",
      type: "info",
    });
  });

  it("downloads, tracks progress, closes handle, and restarts on available update", async () => {
    const close = vi.fn().mockResolvedValue(undefined);
    const restartApp = vi.fn().mockResolvedValue(undefined);
    const update: UpdateHandle = {
      version: "0.10.3",
      downloadAndInstall: vi.fn(async (onEvent) => {
        onEvent?.({ event: "Started", data: { contentLength: 200 } });
        onEvent?.({ event: "Progress", data: { chunkLength: 100 } });
        onEvent?.({ event: "Finished" });
      }),
      close,
    };
    const progress: Array<number | null> = [];
    const ctrl = createAppUpdaterController(
      {
        isConfigured: vi.fn().mockResolvedValue(true),
        checkForUpdate: vi.fn().mockResolvedValue(update),
        restartApp,
        notify: vi.fn(),
      },
      (snap) => {
        if (snap.state === "installing") progress.push(snap.progressPercent);
      },
    );

    await ctrl.checkForUpdates();
    expect(ctrl.getSnapshot().state).toBe("available");
    expect(ctrl.getSnapshot().availableVersion).toBe("0.10.3");

    await ctrl.installAvailableUpdate();
    expect(progress).toEqual([0, 0, 50, 100]);
    expect(close).toHaveBeenCalledTimes(1);
    expect(restartApp).toHaveBeenCalledTimes(1);
  });

  it("prevents duplicate checks and disposes active update handle", async () => {
    let resolveCheck!: (val: UpdateHandle | null) => void;
    const checkForUpdate = vi.fn(
      () =>
        new Promise<UpdateHandle | null>((resolve) => {
          resolveCheck = resolve;
        }),
    );
    const close = vi.fn().mockResolvedValue(undefined);
    const ctrl = createAppUpdaterController({
      isConfigured: vi.fn().mockResolvedValue(true),
      checkForUpdate,
      restartApp: vi.fn(),
      notify: vi.fn(),
    });

    const p1 = ctrl.checkForUpdates();
    const p2 = ctrl.checkForUpdates();
    expect(checkForUpdate).toHaveBeenCalledTimes(0); // waiting for isConfigured microtask
    await Promise.resolve();
    await Promise.resolve();
    expect(checkForUpdate).toHaveBeenCalledTimes(1);
    resolveCheck({ version: "0.10.4", downloadAndInstall: vi.fn(), close });
    await Promise.all([p1, p2]);

    await ctrl.dispose();
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("records error state, logs error, and notifies when checkForUpdate throws", async () => {
    const notify = vi.fn();
    const log = vi.fn();
    const ctrl = createAppUpdaterController({
      isConfigured: vi.fn().mockResolvedValue(true),
      checkForUpdate: vi.fn().mockRejectedValue(new Error("network down")),
      restartApp: vi.fn(),
      notify,
      log,
    });

    await ctrl.checkForUpdates();

    expect(ctrl.getSnapshot().state).toBe("error");
    expect(ctrl.getSnapshot().errorMessage).toContain("network down");
    expect(log).toHaveBeenCalledWith(
      "error",
      expect.stringContaining("network down"),
    );
    expect(notify).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "アップデート確認失敗",
        type: "error",
      }),
    );
  });

  it("logs error and notifies when downloadAndInstall fails", async () => {
    const notify = vi.fn();
    const log = vi.fn();
    const update: UpdateHandle = {
      version: "0.10.4",
      downloadAndInstall: vi.fn().mockRejectedValue(new Error("signature mismatch")),
      close: vi.fn().mockResolvedValue(undefined),
    };
    const ctrl = createAppUpdaterController({
      isConfigured: vi.fn().mockResolvedValue(true),
      checkForUpdate: vi.fn().mockResolvedValue(update),
      restartApp: vi.fn(),
      notify,
      log,
    });

    await ctrl.checkForUpdates();
    await ctrl.installAvailableUpdate();

    expect(ctrl.getSnapshot().state).toBe("error");
    expect(ctrl.getSnapshot().errorMessage).toContain("signature mismatch");
    expect(log).toHaveBeenCalledWith(
      "error",
      expect.stringContaining("signature mismatch"),
    );
    expect(notify).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "アップデート失敗",
        type: "error",
      }),
    );
  });
});
