import { Activity, AlarmClock, Bot, Boxes, CircleAlert, Plus, RefreshCw, Star } from "lucide-react";
import { useMemo, useState } from "react";
import { api } from "../lib/api";
import { collectExpiries, expiryTone } from "../lib/expiry";
import { kindDef } from "../lib/kinds";
import { useStore } from "../store";
import { Button, Empty, formatDate, relTime } from "./ui";

export function Dashboard() {
  const projects = useStore((s) => s.projects);
  const items = useStore((s) => s.items);
  const checks = useStore((s) => s.checks);
  const settings = useStore((s) => s.settings);
  const setView = useStore((s) => s.setView);
  const editProject = useStore((s) => s.editProject);
  const refresh = useStore((s) => s.refresh);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [checking, setChecking] = useState(false);

  const expiries = useMemo(() => collectExpiries(items, projects, checks), [items, projects, checks]);
  const soon = expiries.filter((e) => e.days <= 45);
  const down = useMemo(
    () => items.filter((i) => {
      const c = checks[i.id];
      return c && ((c.httpStatus != null && c.httpStatus >= 400) || (c.errors.length > 0 && c.httpStatus == null && c.sslExpiresAt == null));
    }),
    [items, checks]
  );
  const favorites = items.filter((i) => i.favorite);
  const active = projects.find((p) => p.id === settings?.activeProjectId);
  const visibleProjects = projects.filter((p) => !p.archived);

  const checkAll = async () => {
    setChecking(true);
    try {
      const n = await api.checkAll();
      await refresh();
      toast(`Đã kiểm tra ${n} mục`);
    } catch (e) {
      fail(e);
    } finally {
      setChecking(false);
    }
  };

  const projectName = (id: string) => projects.find((p) => p.id === id)?.name ?? "";

  if (projects.length === 0)
    return (
      <div className="flex h-full items-center justify-center">
        <Empty icon={<Boxes size={32} />} title="Chào mừng tới DevHub">
          Tạo dự án đầu tiên, sau đó thêm SSH/VPS, Cloudflare, domain, tài khoản, biến môi trường… vào từng dự án.
          <div className="mt-4">
            <Button variant="primary" onClick={() => editProject("new")}>
              <Plus size={14} /> Tạo dự án
            </Button>
          </div>
        </Empty>
      </div>
    );

  return (
    <div className="h-full overflow-y-auto px-8 py-7">
      <div className="mb-6 flex items-center">
        <div>
          <h1 className="text-[20px] font-semibold tracking-tight">Tổng quan</h1>
          <p className="text-[12.5px] text-muted">
            {visibleProjects.length} dự án · {items.length} tài nguyên
            {settings?.lastCheckAt ? ` · kiểm tra lần cuối ${relTime(settings.lastCheckAt)}` : ""}
          </p>
        </div>
        <Button className="ml-auto" onClick={checkAll} disabled={checking}>
          <RefreshCw size={14} className={checking ? "animate-spin" : ""} /> Kiểm tra domain / SSL / uptime
        </Button>
      </div>

      <div className="mb-6 grid grid-cols-1 gap-4 xl:grid-cols-3">
        <div className="rounded-xl border border-line bg-panel p-4 xl:col-span-2">
          <div className="mb-3 flex items-center gap-2 text-[13px] font-medium">
            <AlarmClock size={15} className="text-amber-300" /> Sắp hết hạn (45 ngày)
          </div>
          {soon.length === 0 ? (
            <div className="py-4 text-[12.5px] text-muted">
              Không có gì sắp hết hạn{expiries.length ? ` · gần nhất: ${expiries[0].item.title} ${formatDate(expiries[0].at)}` : ""}.
            </div>
          ) : (
            <div className="divide-y divide-line/70">
              {soon.map((e, idx) => (
                <button
                  key={idx}
                  onClick={() => setView({ kind: "project", id: e.item.projectId })}
                  className="flex w-full items-center gap-3 py-2 text-left text-[13px] hover:bg-panel-2/40"
                >
                  <span className={`w-20 shrink-0 font-mono text-[12px] ${expiryTone(e.days)}`}>
                    {e.days < 0 ? `quá ${-e.days}d` : `${e.days} ngày`}
                  </span>
                  <span className="w-16 shrink-0 text-[11.5px] text-faint">{e.label}</span>
                  <span className="truncate">{e.item.title}</span>
                  <span className="ml-auto shrink-0 text-[12px] text-faint">
                    {e.project?.name} · {formatDate(e.at)}
                  </span>
                </button>
              ))}
            </div>
          )}
          {down.length > 0 && (
            <div className="mt-3 border-t border-line pt-3">
              <div className="mb-1 flex items-center gap-2 text-[12.5px] font-medium text-red-300">
                <CircleAlert size={14} /> Đang lỗi
              </div>
              {down.map((i) => (
                <div key={i.id} className="flex gap-3 py-1 text-[12.5px]">
                  <span className="truncate">{i.title}</span>
                  <span className="truncate text-red-300/80">
                    {checks[i.id]?.httpStatus ? `HTTP ${checks[i.id]?.httpStatus}` : checks[i.id]?.errors[0]}
                  </span>
                  <span className="ml-auto text-faint">{projectName(i.projectId)}</span>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="rounded-xl border border-line bg-panel p-4">
          <div className="mb-3 flex items-center gap-2 text-[13px] font-medium">
            <Bot size={15} className="text-accent" /> Agent
          </div>
          {active ? (
            <button
              onClick={() => setView({ kind: "project", id: active.id })}
              className="flex w-full items-center gap-3 rounded-lg bg-panel-2 p-3 text-left"
            >
              <span className="h-8 w-8 shrink-0 rounded-lg" style={{ background: active.color }} />
              <span className="min-w-0">
                <span className="flex items-center gap-1 font-medium">
                  <Star size={12} className="fill-amber-400 text-amber-400" /> {active.name}
                </span>
                <span className="block truncate text-[11.5px] text-muted">project active cho agent</span>
              </span>
            </button>
          ) : (
            <p className="text-[12.5px] text-muted">
              Chưa có project active. Mở dự án và bấm <b>Đặt active</b> — agent sẽ mặc định làm việc với dự án đó.
            </p>
          )}
          <Button size="sm" variant="ghost" className="mt-3" onClick={() => setView({ kind: "agent" })}>
            <Activity size={13} /> Kết nối & nhật ký agent
          </Button>
        </div>
      </div>

      {favorites.length > 0 && (
        <div className="mb-6">
          <h2 className="mb-2 text-[12px] font-semibold uppercase tracking-wider text-faint">Đã ghim</h2>
          <div className="flex flex-wrap gap-2">
            {favorites.map((i) => {
              const d = kindDef(i.kind);
              const I = d.icon;
              return (
                <button
                  key={i.id}
                  onClick={() => setView({ kind: "project", id: i.projectId })}
                  className="flex items-center gap-2 rounded-lg border border-line bg-panel px-3 py-2 text-[12.5px] hover:border-line-2"
                >
                  <I size={14} className={d.color} /> {i.title}
                  <span className="text-faint">· {projectName(i.projectId)}</span>
                </button>
              );
            })}
          </div>
        </div>
      )}

      <h2 className="mb-2 text-[12px] font-semibold uppercase tracking-wider text-faint">Dự án</h2>
      <div className="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
        {visibleProjects.map((p) => {
          const its = items.filter((i) => i.projectId === p.id || i.linkedProjectIds.includes(p.id));
          const kinds = [...new Set(its.map((i) => i.kind))];
          const pExp = expiries.filter((e) => e.item.projectId === p.id && e.days <= 30).length;
          return (
            <button
              key={p.id}
              onClick={() => setView({ kind: "project", id: p.id })}
              className="group rounded-xl border border-line bg-panel p-4 text-left transition-colors hover:border-line-2"
            >
              <div className="flex items-center gap-2.5">
                <span
                  className="flex h-8 w-8 items-center justify-center rounded-lg text-[14px] font-bold text-white"
                  style={{ background: p.color }}
                >
                  {p.name.slice(0, 1).toUpperCase()}
                </span>
                <div className="min-w-0">
                  <div className="truncate font-medium">{p.name}</div>
                  <div className="truncate text-[11.5px] text-faint">{p.group || p.description || "—"}</div>
                </div>
                {settings?.activeProjectId === p.id && <Star size={14} className="ml-auto fill-amber-400 text-amber-400" />}
              </div>
              <div className="mt-3 flex items-center gap-1.5">
                {kinds.slice(0, 8).map((k) => {
                  const d = kindDef(k);
                  const I = d.icon;
                  return (
                    <span key={k} title={d.label} className={`flex h-6 w-6 items-center justify-center rounded-md bg-panel-2 ${d.color}`}>
                      <I size={13} />
                    </span>
                  );
                })}
                <span className="ml-auto whitespace-nowrap text-[11.5px] text-faint">
                  {pExp > 0 && <span className="mr-2 text-amber-300">{pExp} sắp hết hạn</span>}
                  {its.length} mục
                </span>
              </div>
            </button>
          );
        })}
      </div>
    </div>
  );
}
