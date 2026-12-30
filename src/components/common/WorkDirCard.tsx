import { FolderOpen } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { useProjectStore } from "../../stores/useProjectStore";

export interface WorkDirCardProps {
  disabled?: boolean;
  onWorkDirSelected?: (dir: string) => void | Promise<void>;
}

/**
 * Shared working-directory selector synced via `useProjectStore`.
 * Mounted on both `自動字幕作成` and `文字起こし` so either page can set/view it.
 */
export function WorkDirCard({ disabled = false, onWorkDirSelected }: WorkDirCardProps) {
  const workDir = useProjectStore((s) => s.baseDir);
  const setProject = useProjectStore((s) => s.setProject);

  const handleSelectWorkDir = async () => {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: "作業ディレクトリを選択",
      });
      if (selected && typeof selected === "string") {
        const name = selected.split(/[/\\]/).pop() || selected;
        setProject(name, selected);
        if (onWorkDirSelected) {
          await onWorkDirSelected(selected);
        }
      }
    } catch (e) {
      console.error("ディレクトリ選択エラー:", e);
    }
  };

  return (
    <div className="card" style={{ marginBottom: 16 }}>
      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
        <span style={{ fontSize: 13, fontWeight: 600, whiteSpace: "nowrap" }}>作業ディレクトリ</span>
        <input
          className="form-input"
          value={workDir ?? ""}
          disabled={disabled}
          onChange={(e) => {
            const val = e.target.value;
            const name = val.split(/[/\\]/).pop() || val;
            setProject(name, val);
          }}
          onBlur={() => {
            if (workDir && onWorkDirSelected) {
              void onWorkDirSelected(workDir);
            }
          }}
          placeholder="C:\Users\...\project"
          style={{ flex: 1, fontSize: 12 }}
        />
        <button
          type="button"
          className="btn btn-secondary"
          disabled={disabled}
          onClick={() => void handleSelectWorkDir()}
          style={{ fontSize: 12, whiteSpace: "nowrap" }}
        >
          <FolderOpen size={14} aria-hidden="true" />
          参照
        </button>
      </div>
    </div>
  );
}
