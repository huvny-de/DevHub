import { invoke } from "@tauri-apps/api/core";

export type AgentPolicy = "off" | "read" | "ask" | "auto";

export interface Project {
  id: string;
  name: string;
  group: string;
  color: string;
  description: string;
  repoPath: string;
  agentPolicy: AgentPolicy;
  agentNotes: string;
  pinned: boolean;
  archived: boolean;
  createdAt: number;
  updatedAt: number;
}

export type FieldType = "text" | "url" | "email" | "password" | "multiline" | "date" | "path" | "totp";

export interface Field {
  key: string;
  label: string;
  value: string;
  secret: boolean;
  type: FieldType | string;
  hasValue?: boolean;
}

export interface Item {
  id: string;
  projectId: string;
  linkedProjectIds: string[];
  kind: string;
  title: string;
  section: string;
  tags: string[];
  fields: Field[];
  notes: string;
  agentHidden: boolean;
  favorite: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface Settings {
  autoLockMinutes: number;
  clipboardClearSeconds: number;
  bridgeEnabled: boolean;
  bridgePort: number;
  activeProjectId: string | null;
  globalShortcut: string;
  sections: string[];
  groups: string[];
  lastCheckAt: number;
}

export interface CheckResult {
  itemId: string;
  checkedAt: number;
  domainExpiresAt: number | null;
  registrar: string | null;
  sslExpiresAt: number | null;
  sslIssuer: string | null;
  httpStatus: number | null;
  latencyMs: number | null;
  errors: string[];
}

export interface Snapshot {
  projects: Project[];
  items: Item[];
  settings: Settings;
  checks: CheckResult[];
}

export interface VaultStatus {
  initialized: boolean;
  unlocked: boolean;
  dataDir: string;
}

export interface RunInfo {
  id: string;
  title: string;
  projectId: string;
  source: "app" | "agent";
  display: string;
  startedAt: number;
  finishedAt: number | null;
  exitCode: number | null;
  output: string;
}

export interface ApprovalRequest {
  id: string;
  projectId: string;
  projectName: string;
  action: string;
  detail: string;
  secret: boolean;
  ts: number;
}

export interface AuditEntry {
  ts: number;
  source: "app" | "agent";
  action: string;
  project: string;
  detail: string;
  outcome: string;
}

export interface BridgeInfo {
  running: boolean;
  port: number | null;
  bridgeFile: string;
  mcpScript: string;
  grants: [string, number][];
}

export interface TotpCode {
  code: string;
  remaining: number;
  period: number;
}

export interface AppErrorDto {
  code: string;
  message: string;
}

export function errorMessage(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e) return String((e as AppErrorDto).message);
  return String(e);
}

export function isLockedError(e: unknown): boolean {
  return !!e && typeof e === "object" && (e as AppErrorDto).code === "locked";
}

// Cloudflare (subset of fields we render)
export interface CfZone {
  id: string;
  name: string;
  status: string;
  plan?: { name: string };
  name_servers?: string[];
}
export interface CfDns {
  id: string;
  type: string;
  name: string;
  content: string;
  proxied?: boolean;
  ttl: number;
  priority?: number;
  comment?: string | null;
}

export const api = {
  vaultStatus: () => invoke<VaultStatus>("vault_status"),
  vaultInit: (password: string) => invoke<void>("vault_init", { password }),
  vaultUnlock: (password: string) => invoke<void>("vault_unlock", { password }),
  vaultLock: () => invoke<void>("vault_lock"),
  vaultChangePassword: (old: string, next: string) => invoke<void>("vault_change_password", { old, new: next }),
  touch: () => invoke<void>("touch"),
  snapshot: () => invoke<Snapshot>("get_snapshot"),
  exportBackup: (path: string) => invoke<void>("export_backup", { path }),

  saveProject: (project: Project) => invoke<Project>("save_project", { project }),
  deleteProject: (id: string) => invoke<void>("delete_project", { id }),
  saveItem: (item: Item) => invoke<Item>("save_item", { item }),
  deleteItem: (id: string) => invoke<void>("delete_item", { id }),
  getItem: (id: string) => invoke<Item>("get_item", { id }),
  revealField: (itemId: string, key: string) => invoke<string>("reveal_field", { itemId, key }),
  copyField: (itemId: string, key: string) => invoke<void>("copy_field", { itemId, key }),
  copyText: (text: string) => invoke<void>("copy_text", { text }),
  totp: (itemId: string, key: string) => invoke<TotpCode>("totp_code", { itemId, key }),

  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  setActiveProject: (id: string | null) => invoke<Settings>("set_active_project", { id }),

  openUrl: (url: string) => invoke<void>("open_url", { url }),
  openPath: (path: string) => invoke<void>("open_path", { path }),
  openInEditor: (path: string) => invoke<void>("open_in_editor", { path }),
  openProjectTerminal: (projectId: string) => invoke<void>("open_project_terminal", { projectId }),
  sshConnect: (itemId: string) => invoke<{ passwordCopied: boolean }>("ssh_connect", { itemId }),
  sshCommandLine: (itemId: string) => invoke<string>("ssh_command_line", { itemId }),
  startRun: (projectId: string, script: string, cwd?: string) => invoke<string>("start_run", { projectId, script, cwd }),
  startSshExec: (itemId: string, command: string) => invoke<string>("start_ssh_exec", { itemId, command }),
  runCommandItem: (itemId: string, inTerminal: boolean) =>
    invoke<string | null>("run_command_item", { itemId, inTerminal }),
  listRuns: () => invoke<RunInfo[]>("list_runs"),
  killRun: (runId: string) => invoke<void>("kill_run", { runId }),
  clearRuns: () => invoke<void>("clear_runs"),

  cfVerify: (itemId: string) => invoke<Record<string, unknown>>("cf_verify", { itemId }),
  cfAccounts: (itemId: string) => invoke<{ id: string; name: string }[]>("cf_accounts", { itemId }),
  cfZones: (itemId: string) => invoke<CfZone[]>("cf_zones", { itemId }),
  cfDns: (itemId: string, zoneId: string) => invoke<CfDns[]>("cf_dns", { itemId, zoneId }),
  cfSaveDns: (itemId: string, zoneId: string, record: Partial<CfDns>) =>
    invoke<CfDns>("cf_save_dns", { itemId, zoneId, record }),
  cfDeleteDns: (itemId: string, zoneId: string, recordId: string) =>
    invoke<void>("cf_delete_dns", { itemId, zoneId, recordId }),
  cfPurge: (itemId: string, zoneId: string) => invoke<void>("cf_purge", { itemId, zoneId }),
  cfWorkers: (itemId: string) => invoke<{ id: string; modified_on?: string }[]>("cf_workers", { itemId }),
  cfPages: (itemId: string) =>
    invoke<{ name: string; subdomain?: string; domains?: string[] }[]>("cf_pages", { itemId }),

  checkItem: (itemId: string) => invoke<CheckResult>("check_item", { itemId }),
  checkAll: () => invoke<number>("check_all"),

  agentContext: (projectId: string) => invoke<string>("agent_context", { projectId }),
  listApprovals: () => invoke<ApprovalRequest[]>("list_approvals"),
  resolveApproval: (id: string, approved: boolean, grantMinutes: number) =>
    invoke<void>("resolve_approval", { id, approved, grantMinutes }),
  revokeGrants: () => invoke<void>("revoke_grants"),
  listAudit: (limit: number) => invoke<AuditEntry[]>("list_audit", { limit }),
  bridgeInfo: () => invoke<BridgeInfo>("bridge_info"),
  restartBridge: () => invoke<void>("restart_bridge"),
};
