import { CornerDownLeft, FolderGit2, Search, Star, Terminal } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api, type Item, type Project } from "../lib/api";
import { kindDef, primaryUrl } from "../lib/kinds";
import { useStore } from "../store";
import { Kbd } from "./ui";

type Entry =
  | { type: "project"; project: Project; score: number }
  | { type: "item"; item: Item; project?: Project; score: number }
  | { type: "action"; id: string; label: string; hint: string; run: () => void; score: number };

function score(hay: string, q: string): number {
  if (!q) return 1;
  const h = hay.toLowerCase();
  const terms = q.toLowerCase().split(/\s+/).filter(Boolean);
  let s = 0;
  for (const t of terms) {
    const i = h.indexOf(t);
    if (i < 0) return 0;
    s += i === 0 ? 3 : h[i - 1] === " " ? 2 : 1;
  }
  return s;
}

/** Default action for an item when pressing Enter. */
function primaryActionLabel(item: Item): string {
  switch (item.kind) {
    case "ssh":
      return "Kết nối SSH";
    case "command":
      return "Chạy";
    case "account":
      return primaryUrl(item) ? "Mở + copy mật khẩu" : "Copy mật khẩu";
    default:
      return primaryUrl(item) ? "Mở" : "Xem";
  }
}

export function CommandPalette() {
  const open = useStore((s) => s.paletteOpen);
  const setOpen = useStore((s) => s.setPaletteOpen);
  const projects = useStore((s) => s.projects);
  const items = useStore((s) => s.items);
  const settings = useStore((s) => s.settings);
  const setView = useStore((s) => s.setView);
  const setSettings = useStore((s) => s.setSettings);
  const setRunsOpen = useStore((s) => s.setRunsOpen);
  const editProject = useStore((s) => s.editProject);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [q, setQ] = useState("");
  const [sel, setSel] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (open) {
      setQ("");
      setSel(0);
      setTimeout(() => inputRef.current?.focus(), 0);
    }
  }, [open]);

  const byId = useMemo(() => new Map(projects.map((p) => [p.id, p])), [projects]);

  const entries = useMemo<Entry[]>(() => {
    const out: Entry[] = [];
    const query = q.trim();
    for (const p of projects) {
      if (p.archived && !query) continue;
      const s = score(`${p.name} ${p.group} ${p.description}`, query);
      if (s) out.push({ type: "project", project: p, score: s + 2 + (p.id === settings?.activeProjectId ? 1 : 0) });
    }
    if (query) {
      for (const i of items) {
        const p = byId.get(i.projectId);
        const hay = `${p?.name ?? ""} ${i.title} ${i.kind} ${kindDef(i.kind).label} ${i.section} ${i.tags.join(" ")} ${i.fields
          .filter((f) => !f.secret)
          .map((f) => f.value)
          .join(" ")}`;
        const s = score(hay, query);
        if (s) out.push({ type: "item", item: i, project: p, score: s + (i.favorite ? 1 : 0) });
      }
    } else {
      for (const i of items.filter((x) => x.favorite))
        out.push({ type: "item", item: i, project: byId.get(i.projectId), score: 1 });
    }
    const actions: Entry[] = [
      { type: "action", id: "new-project", label: "Tạo dự án mới", hint: "action", run: () => editProject("new"), score: 0 },
      { type: "action", id: "dashboard", label: "Tổng quan", hint: "đi tới", run: () => setView({ kind: "dashboard" }), score: 0 },
      { type: "action", id: "agent", label: "Agent: kết nối & nhật ký", hint: "đi tới", run: () => setView({ kind: "agent" }), score: 0 },
      { type: "action", id: "runs", label: "Mở bảng output lệnh", hint: "action", run: () => setRunsOpen(true), score: 0 },
      { type: "action", id: "settings", label: "Cài đặt", hint: "đi tới", run: () => setView({ kind: "settings" }), score: 0 },
    ];
    for (const a of actions) {
      if (a.type !== "action") continue;
      const s = score(a.label, query);
      if (s) out.push({ ...a, score: query ? s : 0 });
    }
    return out.sort((a, b) => b.score - a.score).slice(0, 60);
  }, [q, projects, items, byId, settings, editProject, setView, setRunsOpen]);

  useEffect(() => setSel(0), [q]);
  useEffect(() => {
    listRef.current?.querySelector(`[data-idx="${sel}"]`)?.scrollIntoView({ block: "nearest" });
  }, [sel]);

  if (!open) return null;

  const close = () => setOpen(false);

  const runItem = async (item: Item, alt: boolean) => {
    close();
    try {
      if (alt) {
        setView({ kind: "project", id: item.projectId });
        return;
      }
      switch (item.kind) {
        case "ssh": {
          const r = await api.sshConnect(item.id);
          toast(r.passwordCopied ? "Đang mở SSH — mật khẩu đã copy" : "Đang mở SSH…", "info");
          return;
        }
        case "command": {
          const id = await api.runCommandItem(item.id, false);
          if (id) setRunsOpen(true, id);
          return;
        }
        case "account": {
          const url = primaryUrl(item);
          if (item.fields.some((f) => f.key === "password" && f.hasValue)) {
            await api.copyField(item.id, "password");
            toast("Đã copy mật khẩu");
          }
          if (url) await api.openUrl(url);
          return;
        }
        default: {
          const url = primaryUrl(item);
          if (url) await api.openUrl(url);
          else setView({ kind: "project", id: item.projectId });
        }
      }
    } catch (e) {
      fail(e);
    }
  };

  const activate = async (e: Entry, alt: boolean) => {
    if (e.type === "project") {
      close();
      if (alt) {
        try {
          setSettings(await api.setActiveProject(e.project.id));
          toast(`Agent giờ làm việc với “${e.project.name}”`);
        } catch (err) {
          fail(err);
        }
      }
      setView({ kind: "project", id: e.project.id });
    } else if (e.type === "item") runItem(e.item, alt);
    else {
      close();
      e.run();
    }
  };

  const onKey = (ev: React.KeyboardEvent) => {
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      setSel((s) => Math.min(entries.length - 1, s + 1));
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      setSel((s) => Math.max(0, s - 1));
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      const e = entries[sel];
      if (e) activate(e, ev.shiftKey);
    } else if (ev.key === "Escape") {
      close();
    } else if (ev.key === "t" && ev.ctrlKey) {
      ev.preventDefault();
      const e = entries[sel];
      const pid = e?.type === "project" ? e.project.id : e?.type === "item" ? e.item.projectId : null;
      if (pid) {
        close();
        api.openProjectTerminal(pid).catch(fail);
      }
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/50 pt-[12vh]" onMouseDown={close}>
      <div
        className="animate-pop w-[640px] overflow-hidden rounded-xl border border-line-2 bg-panel shadow-2xl shadow-black/60"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-2.5 border-b border-line px-4">
          <Search size={16} className="text-faint" />
          <input
            ref={inputRef}
            className="h-12 flex-1 bg-transparent text-[15px] outline-none placeholder:text-faint"
            placeholder="Tìm dự án, server, domain, tài khoản…  (vd: acme ssh)"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={onKey}
          />
        </div>
        <div ref={listRef} className="max-h-[52vh] overflow-y-auto p-1.5">
          {entries.length === 0 && <div className="py-8 text-center text-[13px] text-faint">Không có kết quả</div>}
          {entries.map((e, idx) => {
            const active = idx === sel;
            const base = `flex w-full items-center gap-3 rounded-lg px-3 py-2 text-left ${active ? "bg-panel-2" : ""}`;
            if (e.type === "project")
              return (
                <button key={`p-${e.project.id}`} data-idx={idx} className={base} onMouseEnter={() => setSel(idx)} onClick={() => activate(e, false)}>
                  <span className="h-6 w-6 shrink-0 rounded-md" style={{ background: e.project.color }} />
                  <span className="truncate font-medium">{e.project.name}</span>
                  {settings?.activeProjectId === e.project.id && <Star size={12} className="fill-amber-400 text-amber-400" />}
                  <span className="truncate text-[12px] text-faint">{e.project.group}</span>
                  <span className="ml-auto flex items-center gap-1 text-[11px] text-faint">
                    <FolderGit2 size={12} /> dự án
                  </span>
                </button>
              );
            if (e.type === "item") {
              const d = kindDef(e.item.kind);
              const I = d.icon;
              return (
                <button key={`i-${e.item.id}`} data-idx={idx} className={base} onMouseEnter={() => setSel(idx)} onClick={() => activate(e, false)}>
                  <span className={`flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-panel-2 ${d.color}`}>
                    <I size={13} />
                  </span>
                  <span className="truncate">{e.item.title}</span>
                  <span className="truncate text-[12px] text-faint">{e.project?.name}</span>
                  {active && (
                    <span className="ml-auto flex shrink-0 items-center gap-1 text-[11px] text-muted">
                      {primaryActionLabel(e.item)} <CornerDownLeft size={11} />
                    </span>
                  )}
                </button>
              );
            }
            return (
              <button key={`a-${e.id}`} data-idx={idx} className={base} onMouseEnter={() => setSel(idx)} onClick={() => activate(e, false)}>
                <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-md bg-panel-2 text-muted">›</span>
                <span className="truncate text-muted">{e.label}</span>
                <span className="ml-auto text-[11px] text-faint">{e.hint}</span>
              </button>
            );
          })}
        </div>
        <div className="flex items-center gap-4 border-t border-line px-4 py-2 text-[11px] text-faint">
          <span>
            <Kbd>↵</Kbd> mở / chạy
          </span>
          <span>
            <Kbd>Shift ↵</Kbd> dự án: đặt active · item: tới dự án
          </span>
          <span className="flex items-center gap-1">
            <Kbd>Ctrl T</Kbd> <Terminal size={11} /> terminal dự án
          </span>
        </div>
      </div>
    </div>
  );
}
