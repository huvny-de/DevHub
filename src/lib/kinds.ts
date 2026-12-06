import type { LucideIcon } from "lucide-react";
import {
  Cloud,
  Database,
  FileText,
  Globe,
  KeyRound,
  Link2,
  Server,
  SquareTerminal,
  TerminalSquare,
  User,
  Variable,
  GitBranch,
} from "lucide-react";
import type { Field, FieldType } from "./api";
import secretNameRules from "./secretNames.json" with { type: "json" };

export interface FieldTemplate {
  key: string;
  label: string;
  type: FieldType;
  secret?: boolean;
  placeholder?: string;
}

export interface KindDef {
  kind: string;
  label: string;
  icon: LucideIcon;
  color: string;
  defaultSection: string;
  fields: FieldTemplate[];
  hint?: string;
}

export const KINDS: KindDef[] = [
  {
    kind: "account",
    label: "Tài khoản / Dashboard",
    icon: User,
    color: "text-sky-400",
    defaultSection: "Accounts",
    fields: [
      { key: "url", label: "URL đăng nhập", type: "url", placeholder: "https://dash.example.com" },
      { key: "username", label: "Username", type: "text" },
      { key: "email", label: "Email", type: "email" },
      { key: "password", label: "Mật khẩu", type: "password", secret: true },
      { key: "totp", label: "2FA (TOTP secret / otpauth://)", type: "totp", secret: true },
    ],
  },
  {
    kind: "ssh",
    label: "SSH / VPS",
    icon: TerminalSquare,
    color: "text-emerald-400",
    defaultSection: "Hosting",
    hint: "Ưu tiên key_path (file key trên máy) hoặc dán private_key vào vault. Agent chỉ dùng được SSH bằng key.",
    fields: [
      { key: "host", label: "Host / IP", type: "text", placeholder: "203.0.113.10" },
      { key: "port", label: "Port", type: "text", placeholder: "22" },
      { key: "user", label: "User", type: "text", placeholder: "root" },
      { key: "key_path", label: "Đường dẫn private key", type: "path", placeholder: "C:\\Users\\me\\.ssh\\id_ed25519" },
      { key: "private_key", label: "Private key (lưu trong vault)", type: "multiline", secret: true },
      { key: "password", label: "Mật khẩu", type: "password", secret: true },
      { key: "jump_host", label: "Jump host (-J)", type: "text" },
      { key: "provider_url", label: "Trang quản lý VPS", type: "url" },
      { key: "expires", label: "Ngày hết hạn", type: "date" },
    ],
  },
  {
    kind: "domain",
    label: "Domain",
    icon: Globe,
    color: "text-violet-400",
    defaultSection: "Domain",
    hint: "DevHub tự kiểm tra hạn domain (RDAP) và SSL cho trường domain.",
    fields: [
      { key: "domain", label: "Domain", type: "text", placeholder: "example.com" },
      { key: "registrar", label: "Nhà đăng ký", type: "text" },
      { key: "registrar_url", label: "Trang quản lý domain", type: "url" },
      { key: "expires", label: "Ngày hết hạn (thủ công)", type: "date" },
      { key: "nameservers", label: "Nameservers", type: "text" },
    ],
  },
  {
    kind: "cloudflare",
    label: "Cloudflare",
    icon: Cloud,
    color: "text-orange-400",
    defaultSection: "DevOps",
    hint: "api_token + account_id sẽ được inject thành CLOUDFLARE_API_TOKEN / CLOUDFLARE_ACCOUNT_ID cho terminal, wrangler và agent.",
    fields: [
      { key: "email", label: "Email tài khoản", type: "email" },
      { key: "account_id", label: "Account ID", type: "text" },
      { key: "api_token", label: "API Token", type: "password", secret: true },
      { key: "api_key", label: "Global API Key (không khuyến nghị)", type: "password", secret: true },
      { key: "url", label: "Dashboard", type: "url", placeholder: "https://dash.cloudflare.com" },
    ],
  },
  {
    kind: "server",
    label: "Hosting / Server / Service",
    icon: Server,
    color: "text-teal-400",
    defaultSection: "Hosting",
    fields: [
      { key: "provider", label: "Nhà cung cấp", type: "text" },
      { key: "url", label: "URL dịch vụ / dashboard", type: "url" },
      { key: "health_url", label: "Health check URL", type: "url" },
      { key: "ip", label: "IP", type: "text" },
      { key: "plan", label: "Gói", type: "text" },
      { key: "username", label: "Username", type: "text" },
      { key: "password", label: "Mật khẩu", type: "password", secret: true },
      { key: "expires", label: "Ngày hết hạn", type: "date" },
    ],
  },
  {
    kind: "database",
    label: "Database",
    icon: Database,
    color: "text-amber-400",
    defaultSection: "Database",
    fields: [
      { key: "engine", label: "Engine", type: "text", placeholder: "postgres / mysql / d1 / mongo" },
      { key: "host", label: "Host", type: "text" },
      { key: "port", label: "Port", type: "text" },
      { key: "database", label: "Database", type: "text" },
      { key: "user", label: "User", type: "text" },
      { key: "password", label: "Mật khẩu", type: "password", secret: true },
      { key: "connection_url", label: "Connection URL", type: "password", secret: true },
      { key: "url", label: "Console", type: "url" },
    ],
  },
  {
    kind: "apikey",
    label: "API key / Token",
    icon: KeyRound,
    color: "text-rose-400",
    defaultSection: "Backend",
    fields: [
      { key: "service", label: "Dịch vụ", type: "text" },
      { key: "key", label: "Key / Token", type: "password", secret: true },
      { key: "url", label: "Trang quản lý key", type: "url" },
      { key: "expires", label: "Ngày hết hạn", type: "date" },
    ],
  },
  {
    kind: "env",
    label: "Biến môi trường",
    icon: Variable,
    color: "text-lime-400",
    defaultSection: "DevOps",
    hint: "Mỗi field = 1 biến (KEY viết HOA_GẠCH_DƯỚI). Được inject vào terminal dự án, lệnh chạy và agent.",
    fields: [{ key: "NODE_ENV", label: "", type: "text", placeholder: "production" }],
  },
  {
    kind: "command",
    label: "Lệnh / Script",
    icon: SquareTerminal,
    color: "text-cyan-400",
    defaultSection: "DevOps",
    hint: "PowerShell, chạy trong thư mục repo với env của dự án. VD: npx wrangler deploy",
    fields: [
      { key: "command", label: "Lệnh", type: "multiline", placeholder: "npx wrangler deploy" },
      { key: "cwd", label: "Thư mục (tương đối repo)", type: "path" },
    ],
  },
  {
    kind: "repo",
    label: "Git repo",
    icon: GitBranch,
    color: "text-fuchsia-400",
    defaultSection: "Frontend",
    fields: [
      { key: "url", label: "Remote URL", type: "url" },
      { key: "path", label: "Đường dẫn local", type: "path" },
      { key: "branch", label: "Branch chính", type: "text", placeholder: "main" },
    ],
  },
  {
    kind: "link",
    label: "Link",
    icon: Link2,
    color: "text-blue-400",
    defaultSection: "Khác",
    fields: [{ key: "url", label: "URL", type: "url" }],
  },
  {
    kind: "note",
    label: "Ghi chú",
    icon: FileText,
    color: "text-zinc-400",
    defaultSection: "Khác",
    fields: [],
  },
];

export const KIND_MAP: Record<string, KindDef> = Object.fromEntries(KINDS.map((k) => [k.kind, k]));

export function kindDef(kind: string): KindDef {
  return KIND_MAP[kind] ?? KIND_MAP.note;
}

export function templateFields(kind: string): Field[] {
  return kindDef(kind).fields.map((f) => ({
    key: f.key,
    label: f.label,
    value: "",
    secret: !!f.secret,
    type: f.type,
  }));
}

/** Field names that must be treated as secret even when a caller forgets the flag. */
export function looksSecret(name: string): boolean {
  const lower = name.toLowerCase();
  if (
    secretNameRules.substrings.some((word) => lower.includes(word)) ||
    secretNameRules.suffixes.some((suffix) => lower.endsWith(suffix)) ||
    secretNameRules.exact.some((exact) => lower === exact)
  ) {
    return true;
  }

  const words: string[] = [];
  let current = "";
  let previousLower = false;
  for (const char of name) {
    if (!/[\p{L}\p{N}]/u.test(char)) {
      if (current) words.push(current.toLowerCase());
      current = "";
      previousLower = false;
      continue;
    }
    if (/\p{Uppercase}/u.test(char) && previousLower && current) {
      words.push(current.toLowerCase());
      current = "";
    }
    current += char;
    previousLower = /\p{Lowercase}/u.test(char);
  }
  if (current) words.push(current.toLowerCase());
  return words.some((word) => secretNameRules.words.includes(word));
}

/** Template-secret fields and conventionally secret field names share one rule. */
export function mustBeSecret(kind: string, key: string): boolean {
  return (
    looksSecret(key) ||
    kindDef(kind).fields.some((field) => field.secret && field.key.toLowerCase() === key.toLowerCase())
  );
}

/** Lock fields by convention without ever clearing a flag already set by a user. */
export function lockSecretFields<T extends { kind: string; fields: Field[] }>(item: T): T {
  return {
    ...item,
    fields: item.fields.map((field) => {
      if (!mustBeSecret(item.kind, field.key) || field.secret) return field;
      return {
        ...field,
        secret: true,
        type: !field.type || field.type === "text" ? "password" : field.type,
      };
    }),
  };
}

export function fieldPlaceholder(kind: string, key: string): string | undefined {
  return kindDef(kind).fields.find((f) => f.key === key)?.placeholder;
}

export const PROJECT_COLORS = [
  "#6366f1",
  "#0ea5e9",
  "#10b981",
  "#f59e0b",
  "#ef4444",
  "#ec4899",
  "#8b5cf6",
  "#14b8a6",
  "#84cc16",
  "#64748b",
];

export function fieldVal(item: { fields: Field[] }, key: string): string | undefined {
  const f = item.fields.find((x) => x.key.toLowerCase() === key.toLowerCase());
  const v = f?.value?.trim();
  return v ? v : undefined;
}

export function hasField(item: { fields: Field[] }, key: string): boolean {
  const f = item.fields.find((x) => x.key.toLowerCase() === key.toLowerCase());
  return !!f && (!!f.value || !!f.hasValue);
}

/** Primary URL to open for an item. */
export function primaryUrl(item: { kind: string; fields: Field[] }): string | undefined {
  const keys = ["url", "registrar_url", "provider_url", "dashboard"];
  for (const k of keys) {
    const v = fieldVal(item, k);
    if (v && /^https?:\/\//i.test(v)) return v;
  }
  if (item.kind === "cloudflare") return "https://dash.cloudflare.com";
  const d = fieldVal(item, "domain");
  if (d) return `https://${d}`;
  return undefined;
}
