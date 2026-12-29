import type { CliToolsClient } from "./client";
import CliToolsCard from "./CliToolsCard";
import { NodePrerequisitesCard } from "./NodePrerequisitesCard";
import { ALL_CLI_TOOL_IDS, type CliToolId } from "./types";

export interface CliToolsSettingsPanelProps {
  client?: CliToolsClient;
  enabledTools?: readonly CliToolId[];
  showNodePrerequisites?: boolean;
}

export { NodePrerequisitesCard };

export default function CliToolsSettingsPanel({
  client,
  enabledTools = ALL_CLI_TOOL_IDS,
  showNodePrerequisites = true,
}: CliToolsSettingsPanelProps = {}) {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }} data-testid="cli-tools-settings-panel">
      {showNodePrerequisites && <NodePrerequisitesCard client={client} />}
      {enabledTools.length > 0 && <CliToolsCard client={client} enabledTools={enabledTools} />}
    </div>
  );
}
