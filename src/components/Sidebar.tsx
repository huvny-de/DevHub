import { Bot, ChevronDown, ChevronRight, LayoutDashboard, Lock, Pin, Plus, Search, Settings, Star } from "lucide-react";
import { useMemo, useState } from "react";
import { api } from "../lib/api";
import { useStore } from "../store";
import { IconButton, Kbd } from "./ui";

export function Sidebar() {
  const projects = useStore((s) => s.projects);
  const items = useStore((s) => s.items);
  const view = useStore((s) => s.view);
  const setView = useStore((s) => s.setView);
  const settings = useStore((s) => s.settings);
  const approvals = useStore((s) => s.approvals);
  const editProject = useStore((s) => s.editProject);
  const setPaletteOpen = useStore((s) => s.setPaletteOpen);
  const setPhase = useStore((s) => s.setPhase);
  const fail = useStore((s) => s.fail);
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [showArchived, setShowArchived] = useState(false);

  const counts = useMemo(() => {
    const m: Record<string, number> = {};
    for (const i of items) {
      m[i.projectId] = (m[i.projectId] ?? 0) + 1;
      for (const l of i.linkedProjectIds) m[l] = (m[l] ?? 0) + 1;
    }
    return m;
  }, [items]);

  const groups = useMemo(() => {
    const visible = projects.filter((p) => showArchived || !p.archived);
    const map = new Map<string, typeof projects>();
    for (const p of visible) {
      const g = p.group.trim() || "Dự án";
      if (!map.has(g)) map.set(g, []);
      map.get(g)!.push(p);
    }
    for (const list of map.values())
      list.sort((a, b) => Number(b.pinned) - Number(a.pinned) || a.name.localeCompare(b.name));
    return [...map.entries()].sort(([a], [b]) => a.localeCompare(b));
  }, [projects, showArchived]);

  const activeId = settings?.activeProjectId ?? null;
  const archivedCount = projects.filter((p) => p.archived).length;

  const navBtn = (active: boolean) =>
    `flex h-8 w-full items-center gap-2.5 rounded-lg px-2.5 text-[13px] transition-colors ${
      active ? "bg-panel-2 text-fg" : "text-muted hover:bg-panel-2/60 hover:text-fg"
    }`;

  const lock = async () => {
    try {
      await api.vaultLock();
      setPhase("locked");
    } catch (e) {
      fail(e);
    }
  };

  return (
    <aside className="flex w-[248px] shrink-0 flex-col border-r border-line bg-panel">
      <div className="flex items-center gap-2 px-4 pb-2 pt-4">
        <div className="flex h-7 w-7 items-center justify-center rounded-lg bg-gradient-to-br from-indigo-500 to-sky-500 text-[13px] font-bold text-white">
          D
        </div>
        <div className="font-semibold tracking-tight">DevHub</div>
      </div>

      <div className="px-3 pb-2">
        <button
          onClick={() => setPaletteOpen(true)}
          className="flex h-8 w-full items-center gap-2 rounded-lg border border-line bg-bg px-2.5 text-[12.5px] text-faint hover:border-line-2 hover:text-muted"
        >
          <Search size={14} />
          <span className="flex-1 text-left">Tìm nhanh…</span>
          <Kbd>Ctrl K</Kbd>
        </button>
      </div>

      <nav className="space-y-0.5 px-3">
        <button className={navBtn(view.kind === "dashboard")} onClick={() => setView({ kind: "dashboard" })}>
          <LayoutDashboard size={15} /> Tổng quan
        </button>
        <button className={navBtn(view.kind === "agent")} onClick={() => setView({ kind: "agent" })}>
          <Bot size={15} /> Agent
          {approvals.length > 0 && (
            <span className="ml-auto rounded-full bg-amber-500 px-1.5 text-[10.5px] font-semibold text-black">
              {approvals.length}
            </span>
          )}
        </button>
      </nav>

      <div className="mt-4 flex items-center justify-between px-5 pb-1">
        <span className="text-[11px] font-semibold uppercase tracking-wider text-faint">Dự án</span>
        <IconButton title="Thêm dự án" onClick={() => editProject("new")} className="h-6 w-6">
          <Plus size={14} />
        </IconButton>
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-3">
        {groups.length === 0 && (
          <button
            onClick={() => editProject("new")}
            className="mt-1 w-full rounded-lg border border-dashed border-line-2 px-3 py-4 text-[12.5px] text-muted hover:text-fg"
          >
            + Tạo dự án đầu tiên
          </button>
        )}
        {groups.map(([group, list]) => (
          <div key={group} className="mb-1">
            {groups.length > 1 || group !== "Dự án" ? (
              <button
                onClick={() => setCollapsed((c) => ({ ...c, [group]: !c[group] }))}
                className="flex h-6 w-full items-center gap-1 px-1.5 text-[11.5px] font-medium text-faint hover:text-muted"
              >
                {collapsed[group] ? <ChevronRight size={12} /> : <ChevronDown size={12} />}
                {group}
              </button>
            ) : null}
            {!collapsed[group] &&
              list.map((p) => {
                const selected = view.kind === "project" && view.id === p.id;
                return (
                  <button
                    key={p.id}
                    onClick={() => setView({ kind: "project", id: p.id })}
                    className={`${navBtn(selected)} ${p.archived ? "opacity-50" : ""}`}
                  >
                    <span className="h-2.5 w-2.5 shrink-0 rounded-[3px]" style={{ background: p.color || "#6366f1" }} />
                    <span className="truncate">{p.name}</span>
                    <span className="ml-auto flex items-center gap-1">
                      {p.pinned && <Pin size={11} className="text-faint" />}
                      {activeId === p.id && (
                        <span title="Project active cho agent">
                          <Star size={12} className="fill-amber-400 text-amber-400" />
                        </span>
                      )}
                      <span className="min-w-4 text-right text-[11px] text-faint">{counts[p.id] ?? 0}</span>
                    </span>
                  </button>
                );
              })}
          </div>
        ))}
        {archivedCount > 0 && (
          <button
            onClick={() => setShowArchived((v) => !v)}
            className="mt-2 px-2 text-[11.5px] text-faint hover:text-muted"
          >
            {showArchived ? "Ẩn" : "Hiện"} {archivedCount} dự án lưu trữ
          </button>
        )}
      </div>

      <div className="space-y-0.5 border-t border-line p-3">
        <button className={navBtn(view.kind === "settings")} onClick={() => setView({ kind: "settings" })}>
          <Settings size={15} /> Cài đặt
        </button>
        <button className={navBtn(false)} onClick={lock}>
          <Lock size={15} /> Khóa vault
        </button>
      </div>
    </aside>
  );
}
