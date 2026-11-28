import { listen } from "@tauri-apps/api/event";
import { Bot, Copy, RefreshCw, ShieldOff, Terminal } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { api, type AuditEntry, type BridgeInfo } from "../lib/api";
import { useStore } from "../store";
import { Button, IconButton } from "./ui";

function Snippet({ title, code }: { title: string; code: string }) {
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  return (
    <div className="rounded-xl border border-line bg-panel">
      <div className="flex items-center border-b border-line px-3 py-2 text-[12.5px] font-medium">
        {title}
        <IconButton
          title="Copy"
          className="ml-auto h-6 w-6"
          onClick={async () => {
            await api.copyText(code).catch(fail);
            toast("Đã copy");
          }}
        >
          <Copy size={13} />
        </IconButton>
      </div>
      <pre className="selectable overflow-x-auto p-3 font-mono text-[11.5px] leading-relaxed text-muted">{code}</pre>
    </div>
  );
}

export function AgentPage() {
  const projects = useStore((s) => s.projects);
  const settings = useStore((s) => s.settings);
  const approvals = useStore((s) => s.approvals);
  const setView = useStore((s) => s.setView);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [info, setInfo] = useState<BridgeInfo | null>(null);
  const [audit, setAudit] = useState<AuditEntry[]>([]);
  const [onlyAgent, setOnlyAgent] = useState(true);

  const load = useCallback(async () => {
    try {
      const [i, a] = await Promise.all([api.bridgeInfo(), api.listAudit(300)]);
      setInfo(i);
      setAudit(a);
    } catch (e) {
      fail(e);
    }
  }, [fail]);

  useEffect(() => {
    load();
    const uns = [listen("audit-changed", load), listen("bridge-changed", load)];
    return () => {
      uns.forEach((u) => u.then((f) => f()));
    };
  }, [load]);

  const script = info?.mcpScript ?? "";
  const scriptJson = script.replace(/\\/g, "\\\\");
  const active = projects.find((p) => p.id === settings?.activeProjectId);
  const exposed = projects.filter((p) => p.agentPolicy !== "off" && !p.archived);
  const shown = audit.filter((a) => !onlyAgent || a.source === "agent");

  return (
    <div className="h-full overflow-y-auto px-8 py-7">
      <div className="mb-6 flex items-center gap-3">
        <div className="flex h-10 w-10 items-center justify-center rounded-xl bg-accent/15 text-accent">
          <Bot size={20} />
        </div>
        <div>
          <h1 className="text-[20px] font-semibold tracking-tight">AI Agent</h1>
          <p className="text-[12.5px] text-muted">
            Claude Code, Codex, Gemini, Cursor… truy cập dự án qua MCP — secret được inject, không lộ ra ngoài.
          </p>
        </div>
        <div className="ml-auto flex items-center gap-2">
          <span
            className={`flex items-center gap-1.5 rounded-full px-2.5 py-1 text-[12px] ${
              info?.running ? "bg-emerald-500/10 text-emerald-300" : "bg-red-500/10 text-red-300"
            }`}
          >
            <span className={`h-1.5 w-1.5 rounded-full ${info?.running ? "bg-emerald-400" : "bg-red-400"}`} />
            {info?.running ? `Bridge chạy · 127.0.0.1:${info.port}` : "Bridge tắt"}
          </span>
          <Button
            size="sm"
            variant="ghost"
            onClick={async () => {
              await api.restartBridge().catch(fail);
              load();
            }}
          >
            <RefreshCw size={13} />
          </Button>
        </div>
      </div>

      <div className="mb-6 grid grid-cols-1 gap-4 xl:grid-cols-3">
        <div className="rounded-xl border border-line bg-panel p-4">
          <div className="mb-2 text-[12px] font-semibold uppercase tracking-wider text-faint">Project active</div>
          {active ? (
            <button className="text-left" onClick={() => setView({ kind: "project", id: active.id })}>
              <div className="font-medium">★ {active.name}</div>
              <div className="text-[12px] text-muted">Agent dùng project này khi không truyền tham số project.</div>
            </button>
          ) : (
            <div className="text-[12.5px] text-muted">Chưa chọn. Dùng Ctrl+K → chọn dự án → Shift+Enter để đặt active nhanh.</div>
          )}
          <div className="mt-3 text-[12px] text-faint">
            {exposed.length}/{projects.length} dự án hiển thị với agent
          </div>
        </div>
        <div className="rounded-xl border border-line bg-panel p-4">
          <div className="mb-2 text-[12px] font-semibold uppercase tracking-wider text-faint">Đang chờ duyệt</div>
          {approvals.length === 0 ? (
            <div className="text-[12.5px] text-muted">Không có yêu cầu.</div>
          ) : (
            approvals.map((a) => (
              <div key={a.id} className="truncate text-[12.5px]">
                {a.projectName}: {a.action}
              </div>
            ))
          )}
        </div>
        <div className="rounded-xl border border-line bg-panel p-4">
          <div className="mb-2 flex items-center text-[12px] font-semibold uppercase tracking-wider text-faint">
            Tự động cho phép tạm thời
            {(info?.grants.length ?? 0) > 0 && (
              <Button
                size="sm"
                variant="ghost"
                className="ml-auto"
                onClick={async () => {
                  await api.revokeGrants().catch(fail);
                  toast("Đã thu hồi");
                  load();
                }}
              >
                <ShieldOff size={13} /> Thu hồi
              </Button>
            )}
          </div>
          {(info?.grants ?? []).length === 0 ? (
            <div className="text-[12.5px] text-muted">Không có.</div>
          ) : (
            info!.grants.map(([pid, secs]) => (
              <div key={pid} className="text-[12.5px]">
                {projects.find((p) => p.id === pid)?.name ?? pid} · còn {Math.ceil(secs / 60)} phút
              </div>
            ))
          )}
        </div>
      </div>

      <h2 className="mb-2 text-[12px] font-semibold uppercase tracking-wider text-faint">Kết nối agent (chạy 1 lần)</h2>
      <div className="mb-6 grid grid-cols-1 gap-3 xl:grid-cols-2">
        <Snippet title="Claude Code" code={`claude mcp add devhub --scope user -- node "${script}"`} />
        <Snippet
          title="Codex CLI — ~/.codex/config.toml"
          code={`[mcp_servers.devhub]\ncommand = "node"\nargs = ['${script}']`}
        />
        <Snippet
          title="Gemini CLI / Cursor / Claude Desktop / Antigravity (JSON)"
          code={`{\n  "mcpServers": {\n    "devhub": {\n      "command": "node",\n      "args": ["${scriptJson}"]\n    }\n  }\n}`}
        />
        <Snippet
          title="CLI (cho script / agent không hỗ trợ MCP)"
          code={`node "${script}" cli context\nnode "${script}" cli ssh "VPS prod" "uptime"\nnode "${script}" cli wrangler deploy --project Acme`}
        />
      </div>

      <div className="mb-2 flex items-center gap-3">
        <h2 className="text-[12px] font-semibold uppercase tracking-wider text-faint">Nhật ký hoạt động</h2>
        <label className="flex items-center gap-1.5 text-[12px] text-muted">
          <input type="checkbox" checked={onlyAgent} onChange={(e) => setOnlyAgent(e.target.checked)} /> chỉ agent
        </label>
        <Button size="sm" variant="ghost" className="ml-auto" onClick={load}>
          <RefreshCw size={13} />
        </Button>
      </div>
      <div className="overflow-hidden rounded-xl border border-line bg-panel">
        <table className="w-full table-fixed text-[12.5px]">
          <thead>
            <tr className="text-left text-[11px] uppercase tracking-wider text-faint">
              <th className="w-36 px-3 py-2 font-medium">Thời gian</th>
              <th className="w-14 px-2 py-2 font-medium">Nguồn</th>
              <th className="w-28 px-2 py-2 font-medium">Hành động</th>
              <th className="w-32 px-2 py-2 font-medium">Dự án</th>
              <th className="px-2 py-2 font-medium">Chi tiết</th>
              <th className="w-28 px-2 py-2 font-medium">Kết quả</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((a, i) => (
              <tr key={i} className="border-t border-line/70">
                <td className="px-3 py-1.5 text-faint">{new Date(a.ts).toLocaleString("vi-VN")}</td>
                <td className="px-2 py-1.5">{a.source === "agent" ? <Bot size={13} className="text-accent" /> : <Terminal size={13} className="text-faint" />}</td>
                <td className="truncate px-2 py-1.5 font-mono text-[11.5px]">{a.action}</td>
                <td className="truncate px-2 py-1.5">{a.project}</td>
                <td className="selectable truncate px-2 py-1.5 font-mono text-[11.5px] text-muted" title={a.detail}>
                  {a.detail}
                </td>
                <td
                  className={`truncate px-2 py-1.5 text-[11.5px] ${
                    a.outcome.startsWith("denied") ? "text-red-300" : a.outcome === "exit 0" || a.outcome === "ok" || a.outcome === "approved" ? "text-emerald-300" : "text-muted"
                  }`}
                >
                  {a.outcome}
                </td>
              </tr>
            ))}
            {shown.length === 0 && (
              <tr>
                <td colSpan={6} className="py-8 text-center text-faint">
                  Chưa có hoạt động
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
    </div>
  );
}
