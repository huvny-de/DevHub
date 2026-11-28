import {
  Activity,
  Bot,
  Cloud,
  Code2,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  FolderOpen,
  Link2,
  Pencil,
  Play,
  ShieldCheck,
  SquareTerminal,
  Star,
  Terminal,
  Trash2,
} from "lucide-react";
import { useEffect, useState } from "react";
import { api, type Field, type Item } from "../lib/api";
import { fieldVal, kindDef, primaryUrl } from "../lib/kinds";
import { expiryTone } from "../lib/expiry";
import { useStore } from "../store";
import { Button, IconButton, confirmDialog, daysUntil, formatDate, relTime } from "./ui";

function SecretValue({ item, field }: { item: Item; field: Field }) {
  const [shown, setShown] = useState<string | null>(null);
  const fail = useStore((s) => s.fail);
  useEffect(() => {
    if (shown === null) return;
    const t = setTimeout(() => setShown(null), 15_000);
    return () => clearTimeout(t);
  }, [shown]);
  if (!field.hasValue) return <span className="text-faint">—</span>;
  return (
    <span className="flex min-w-0 items-center gap-1">
      <span className={`selectable min-w-0 truncate font-mono text-[12px] ${shown ? "text-fg" : "text-faint"}`}>
        {shown ?? "••••••••••••"}
      </span>
      <IconButton
        title={shown ? "Ẩn" : "Hiện (15 giây)"}
        className="h-6 w-6 shrink-0"
        onClick={async () => {
          if (shown !== null) return setShown(null);
          try {
            setShown(await api.revealField(item.id, field.key));
          } catch (e) {
            fail(e);
          }
        }}
      >
        {shown ? <EyeOff size={13} /> : <Eye size={13} />}
      </IconButton>
    </span>
  );
}

function TotpChip({ item, field }: { item: Item; field: Field }) {
  const [code, setCode] = useState<{ code: string; remaining: number } | null>(null);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  useEffect(() => {
    if (!code) return;
    if (code.remaining <= 0) {
      setCode(null);
      return;
    }
    const t = setTimeout(() => setCode((c) => (c ? { ...c, remaining: c.remaining - 1 } : c)), 1000);
    return () => clearTimeout(t);
  }, [code]);
  if (!field.hasValue) return <span className="text-faint">—</span>;
  return (
    <button
      className="flex items-center gap-1.5 rounded-md border border-line bg-bg px-2 py-0.5 font-mono text-[12.5px] hover:border-line-2"
      onClick={async () => {
        try {
          const c = await api.totp(item.id, field.key);
          await api.copyText(c.code);
          setCode(c);
          toast(`Đã copy mã 2FA ${c.code}`);
        } catch (e) {
          fail(e);
        }
      }}
    >
      <ShieldCheck size={13} className="text-emerald-400" />
      {code ? (
        <>
          <span className="tracking-[0.2em] text-fg">{code.code}</span>
          <span className="text-[11px] text-faint">{code.remaining}s</span>
        </>
      ) : (
        <span className="text-muted">Lấy mã</span>
      )}
    </button>
  );
}

function FieldRow({ item, field }: { item: Item; field: Field }) {
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const label = field.label || field.key;
  const isUrl = !field.secret && /^https?:\/\//i.test(field.value);
  const isPath = !field.secret && field.type === "path" && !!field.value;
  const copy = async () => {
    try {
      await api.copyField(item.id, field.key);
      toast(field.secret ? `Đã copy ${label} — tự xóa khỏi clipboard sau ít giây` : `Đã copy ${label}`);
    } catch (e) {
      fail(e);
    }
  };
  if (!field.secret && !field.value) return null;
  return (
    <div className="group/row flex min-h-[26px] items-center gap-2 text-[12.5px]">
      <span className="w-[112px] shrink-0 truncate text-faint" title={label}>
        {label}
      </span>
      <span className="flex min-w-0 flex-1 items-center">
        {field.type === "totp" ? (
          <TotpChip item={item} field={field} />
        ) : field.secret ? (
          <SecretValue item={item} field={field} />
        ) : field.type === "multiline" ? (
          <span className="selectable truncate font-mono text-[12px]" title={field.value}>
            {field.value.split("\n")[0]}
            {field.value.includes("\n") ? " …" : ""}
          </span>
        ) : (
          <span className="selectable truncate" title={field.value}>
            {field.value}
          </span>
        )}
      </span>
      <span className="flex shrink-0 items-center opacity-0 transition-opacity group-hover/row:opacity-100">
        {isUrl && (
          <IconButton title="Mở" className="h-6 w-6" onClick={() => api.openUrl(field.value).catch(fail)}>
            <ExternalLink size={13} />
          </IconButton>
        )}
        {isPath && (
          <IconButton title="Mở thư mục" className="h-6 w-6" onClick={() => api.openPath(field.value).catch(fail)}>
            <FolderOpen size={13} />
          </IconButton>
        )}
        {(field.secret ? field.hasValue : !!field.value) && field.type !== "totp" && (
          <IconButton title="Copy" className="h-6 w-6" onClick={copy}>
            <Copy size={13} />
          </IconButton>
        )}
      </span>
    </div>
  );
}

function CheckBadge({ item }: { item: Item }) {
  const check = useStore((s) => s.checks[item.id]);
  const setCheck = useStore((s) => s.setCheck);
  const fail = useStore((s) => s.fail);
  const [busy, setBusy] = useState(false);
  const run = async () => {
    setBusy(true);
    try {
      setCheck(await api.checkItem(item.id));
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1 rounded-lg bg-bg/60 px-2.5 py-1.5 text-[11.5px]">
      {check?.domainExpiresAt && (
        <span className={expiryTone(daysUntil(check.domainExpiresAt))}>
          Domain: {formatDate(check.domainExpiresAt)} ({daysUntil(check.domainExpiresAt)}d)
        </span>
      )}
      {check?.sslExpiresAt && (
        <span className={expiryTone(daysUntil(check.sslExpiresAt))} title={check.sslIssuer ?? ""}>
          SSL: {formatDate(check.sslExpiresAt)} ({daysUntil(check.sslExpiresAt)}d)
        </span>
      )}
      {check?.httpStatus != null && (
        <span className={check.httpStatus < 400 ? "text-emerald-300" : "text-red-300"}>
          HTTP {check.httpStatus} · {check.latencyMs}ms
        </span>
      )}
      {check?.errors.map((e, i) => (
        <span key={i} className="text-amber-300/90" title={e}>
          {e.length > 60 ? e.slice(0, 60) + "…" : e}
        </span>
      ))}
      <span className="ml-auto flex items-center gap-1 text-faint">
        {check ? relTime(check.checkedAt) : "chưa kiểm tra"}
        <IconButton title="Kiểm tra ngay" className="h-6 w-6" onClick={run} disabled={busy}>
          <Activity size={13} className={busy ? "animate-pulse" : ""} />
        </IconButton>
      </span>
    </div>
  );
}

export function ItemCard({ item, projectId }: { item: Item; projectId: string }) {
  const def = kindDef(item.kind);
  const Icon = def.icon;
  const editItem = useStore((s) => s.editItem);
  const removeItem = useStore((s) => s.removeItem);
  const upsertItem = useStore((s) => s.upsertItem);
  const setView = useStore((s) => s.setView);
  const setRunsOpen = useStore((s) => s.setRunsOpen);
  const projects = useStore((s) => s.projects);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [cmdOpen, setCmdOpen] = useState(false);
  const [cmd, setCmd] = useState("");

  const url = primaryUrl(item);
  const linked = item.projectId !== projectId;
  const owner = linked ? projects.find((p) => p.id === item.projectId) : undefined;
  const checkable = !!fieldVal(item, "domain") || !!fieldVal(item, "health_url") || /^https?:/.test(fieldVal(item, "url") ?? "");

  const sshConnect = async () => {
    try {
      const r = await api.sshConnect(item.id);
      toast(r.passwordCopied ? "Đang mở SSH — mật khẩu đã copy, dán bằng chuột phải" : "Đang mở SSH…", "info");
    } catch (e) {
      fail(e);
    }
  };
  const runSsh = async () => {
    if (!cmd.trim()) return;
    try {
      const id = await api.startSshExec(item.id, cmd.trim());
      setRunsOpen(true, id);
      setCmd("");
    } catch (e) {
      fail(e);
    }
  };
  const runCommand = async (inTerminal: boolean) => {
    try {
      const id = await api.runCommandItem(item.id, inTerminal);
      if (id) setRunsOpen(true, id);
    } catch (e) {
      fail(e);
    }
  };
  const del = async () => {
    if (!(await confirmDialog(`Xóa "${item.title}"? Không thể hoàn tác.`))) return;
    try {
      await api.deleteItem(item.id);
      removeItem(item.id);
      toast("Đã xóa");
    } catch (e) {
      fail(e);
    }
  };
  const toggleFav = async () => {
    try {
      const full = await api.getItem(item.id);
      upsertItem(await api.saveItem({ ...full, favorite: !item.favorite }));
    } catch (e) {
      fail(e);
    }
  };
  const repoPath = fieldVal(item, "path");

  return (
    <div className="group flex flex-col rounded-xl border border-line bg-panel p-3.5 transition-colors hover:border-line-2">
      <div className="mb-2 flex items-start gap-2.5">
        <div className={`mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-panel-2 ${def.color}`}>
          <Icon size={16} />
        </div>
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-1.5">
            <span className="truncate font-medium">{item.title}</span>
            {item.favorite && <Star size={12} className="shrink-0 fill-amber-400 text-amber-400" />}
          </div>
          <div className="flex flex-wrap items-center gap-1.5 text-[11.5px] text-faint">
            <span>{def.label}</span>
            {linked && owner && (
              <span className="inline-flex items-center gap-0.5 rounded bg-panel-2 px-1.5 text-muted" title="Dùng chung từ dự án khác">
                <Link2 size={10} /> {owner.name}
              </span>
            )}
            {!linked && item.linkedProjectIds.length > 0 && (
              <span className="inline-flex items-center gap-0.5 rounded bg-panel-2 px-1.5 text-muted">
                <Link2 size={10} /> chia sẻ {item.linkedProjectIds.length}
              </span>
            )}
            {item.agentHidden && (
              <span className="inline-flex items-center gap-0.5 rounded bg-panel-2 px-1.5 text-muted" title="Agent không thấy item này">
                <Bot size={10} /> ẩn
              </span>
            )}
            {item.tags.map((t) => (
              <span key={t} className="rounded bg-panel-2 px-1.5 text-muted">
                #{t}
              </span>
            ))}
          </div>
        </div>
        <div className="flex shrink-0 items-center opacity-0 transition-opacity group-hover:opacity-100">
          <IconButton title={item.favorite ? "Bỏ ghim" : "Ghim"} onClick={toggleFav}>
            <Star size={14} />
          </IconButton>
          <IconButton title="Sửa" onClick={() => editItem(projectId, item)}>
            <Pencil size={14} />
          </IconButton>
          <IconButton title="Xóa" onClick={del} className="hover:text-red-300">
            <Trash2 size={14} />
          </IconButton>
        </div>
      </div>

      <div className="min-h-0 flex-1 space-y-0.5">
        {item.fields.map((f) => (
          <FieldRow key={f.key} item={item} field={f} />
        ))}
        {item.notes && (
          <p className="selectable mt-1.5 line-clamp-3 whitespace-pre-wrap text-[12px] leading-relaxed text-muted">{item.notes}</p>
        )}
      </div>

      {checkable && <CheckBadge item={item} />}

      {cmdOpen && item.kind === "ssh" && (
        <form
          className="mt-2 flex gap-1.5"
          onSubmit={(e) => {
            e.preventDefault();
            runSsh();
          }}
        >
          <input
            autoFocus
            className="field-input h-8 font-mono text-[12px]"
            placeholder="uptime && df -h"
            value={cmd}
            onChange={(e) => setCmd(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setCmdOpen(false)}
          />
          <Button size="md" variant="primary" type="submit">
            <Play size={13} />
          </Button>
        </form>
      )}

      <div className="mt-3 flex flex-wrap gap-1.5">
        {item.kind === "ssh" && (
          <>
            <Button size="sm" variant="primary" onClick={sshConnect}>
              <Terminal size={13} /> Kết nối
            </Button>
            <Button size="sm" onClick={() => setCmdOpen((v) => !v)}>
              <SquareTerminal size={13} /> Chạy lệnh
            </Button>
            <Button
              size="sm"
              variant="ghost"
              onClick={async () => {
                try {
                  await api.copyText(await api.sshCommandLine(item.id));
                  toast("Đã copy lệnh ssh");
                } catch (e) {
                  fail(e);
                }
              }}
            >
              <Copy size={13} /> Lệnh ssh
            </Button>
          </>
        )}
        {item.kind === "command" && (
          <>
            <Button size="sm" variant="primary" onClick={() => runCommand(false)}>
              <Play size={13} /> Chạy
            </Button>
            <Button size="sm" onClick={() => runCommand(true)}>
              <Terminal size={13} /> Trong terminal
            </Button>
          </>
        )}
        {item.kind === "cloudflare" && (
          <Button size="sm" variant="primary" onClick={() => setView({ kind: "project", id: projectId, tab: "cloudflare" })}>
            <Cloud size={13} /> Zones & DNS
          </Button>
        )}
        {item.kind === "repo" && repoPath && (
          <>
            <Button size="sm" onClick={() => api.openInEditor(repoPath).catch(fail)}>
              <Code2 size={13} /> VS Code
            </Button>
            <Button size="sm" variant="ghost" onClick={() => api.openPath(repoPath).catch(fail)}>
              <FolderOpen size={13} /> Thư mục
            </Button>
          </>
        )}
        {url && (
          <Button size="sm" variant={item.kind === "account" ? "primary" : "subtle"} onClick={() => api.openUrl(url).catch(fail)}>
            <ExternalLink size={13} /> Mở
          </Button>
        )}
        {item.kind === "account" && item.fields.some((f) => f.key === "password" && f.hasValue) && (
          <Button
            size="sm"
            variant="ghost"
            onClick={async () => {
              try {
                await api.copyField(item.id, "password");
                toast("Đã copy mật khẩu");
              } catch (e) {
                fail(e);
              }
            }}
          >
            <Copy size={13} /> Mật khẩu
          </Button>
        )}
      </div>
    </div>
  );
}
