import { Bot, Cloud, Code2, Copy, FolderOpen, Play, Plus, Search, Settings2, Star, Terminal, TerminalSquare, Boxes } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import { KINDS } from "../lib/kinds";
import { projectItems, useStore } from "../store";
import { CloudflarePanel } from "./CloudflarePanel";
import { ItemCard } from "./ItemCard";
import { POLICIES } from "./ProjectEditor";
import { SshImportModal } from "./SshImportModal";
import { Button, Empty } from "./ui";

type Tab = "resources" | "cloudflare" | "agent";

function AgentContextTab({ projectId }: { projectId: string }) {
  const [md, setMd] = useState("");
  const items = useStore((s) => s.items);
  const projects = useStore((s) => s.projects);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  useEffect(() => {
    api.agentContext(projectId).then(setMd).catch(fail);
  }, [projectId, items, projects, fail]);
  return (
    <div>
      <div className="mb-3 flex items-center gap-2">
        <p className="flex-1 text-[12.5px] text-muted">
          Đây chính xác là nội dung agent nhận được khi gọi <code className="text-fg">devhub_context</code>. Không bao giờ chứa giá trị bí mật.
        </p>
        <Button
          size="sm"
          onClick={async () => {
            await api.copyText(md).catch(fail);
            toast("Đã copy context — dán vào chat với agent bất kỳ");
          }}
        >
          <Copy size={13} /> Copy
        </Button>
      </div>
      <pre className="selectable whitespace-pre-wrap rounded-xl border border-line bg-bg p-4 font-mono text-[12px] leading-relaxed text-muted">
        {md}
      </pre>
    </div>
  );
}

export function ProjectView({ id, tab: initialTab }: { id: string; tab?: Tab }) {
  const project = useStore((s) => s.projects.find((p) => p.id === id));
  const allItems = useStore((s) => s.items);
  const settings = useStore((s) => s.settings);
  const setSettings = useStore((s) => s.setSettings);
  const editItem = useStore((s) => s.editItem);
  const editProject = useStore((s) => s.editProject);
  const setRunsOpen = useStore((s) => s.setRunsOpen);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [tab, setTab] = useState<Tab>(initialTab ?? "resources");
  const [filter, setFilter] = useState("");
  const [cmd, setCmd] = useState("");
  const [sshImport, setSshImport] = useState(false);

  useEffect(() => {
    setTab(initialTab ?? "resources");
    setFilter("");
  }, [id, initialTab]);

  const items = useMemo(() => projectItems(allItems, id), [allItems, id]);
  const cfItems = items.filter((i) => i.kind === "cloudflare");

  const grouped = useMemo(() => {
    const q = filter.trim().toLowerCase();
    const list = items.filter(
      (i) =>
        !q ||
        i.title.toLowerCase().includes(q) ||
        i.kind.includes(q) ||
        i.section.toLowerCase().includes(q) ||
        i.tags.some((t) => t.toLowerCase().includes(q)) ||
        i.fields.some((f) => !f.secret && f.value.toLowerCase().includes(q))
    );
    const order = settings?.sections ?? [];
    const map = new Map<string, typeof list>();
    for (const i of list) {
      const s = i.section || "Khác";
      if (!map.has(s)) map.set(s, []);
      map.get(s)!.push(i);
    }
    for (const l of map.values()) l.sort((a, b) => Number(b.favorite) - Number(a.favorite) || a.title.localeCompare(b.title));
    return [...map.entries()].sort(([a], [b]) => {
      const ia = order.indexOf(a);
      const ib = order.indexOf(b);
      return (ia < 0 ? 999 : ia) - (ib < 0 ? 999 : ib) || a.localeCompare(b);
    });
  }, [items, filter, settings]);

  if (!project) return <Empty icon={<Boxes size={28} />} title="Không tìm thấy dự án" />;

  const isActive = settings?.activeProjectId === project.id;
  const policy = POLICIES.find((p) => p.value === project.agentPolicy);

  const toggleActive = async () => {
    try {
      setSettings(await api.setActiveProject(isActive ? null : project.id));
      toast(isActive ? "Đã bỏ project active" : `Agent giờ làm việc với “${project.name}”`);
    } catch (e) {
      fail(e);
    }
  };

  const runQuick = async () => {
    if (!cmd.trim()) return;
    try {
      const rid = await api.startRun(project.id, cmd.trim());
      setRunsOpen(true, rid);
      setCmd("");
    } catch (e) {
      fail(e);
    }
  };

  const tabBtn = (t: Tab, label: React.ReactNode) => (
    <button
      onClick={() => setTab(t)}
      className={`flex h-9 items-center gap-1.5 border-b-2 px-1 text-[13px] transition-colors ${
        tab === t ? "border-accent text-fg" : "border-transparent text-muted hover:text-fg"
      }`}
    >
      {label}
    </button>
  );

  return (
    <div className="flex h-full flex-col">
      <header className="border-b border-line px-7 pt-6">
        <div className="flex items-start gap-4">
          <div
            className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl text-[18px] font-bold text-white"
            style={{ background: project.color || "#6366f1" }}
          >
            {project.name.slice(0, 1).toUpperCase()}
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <h1 className="truncate text-[20px] font-semibold tracking-tight">{project.name}</h1>
              {project.group && <span className="rounded-md bg-panel-2 px-2 py-0.5 text-[11.5px] text-muted">{project.group}</span>}
            </div>
            <div className="mt-0.5 flex flex-wrap items-center gap-x-3 text-[12.5px] text-muted">
              {project.description && <span>{project.description}</span>}
              {project.repoPath && <span className="font-mono text-[11.5px] text-faint">{project.repoPath}</span>}
            </div>
          </div>
          <div className="flex shrink-0 flex-wrap items-center justify-end gap-1.5">
            <Button
              variant={isActive ? "primary" : "subtle"}
              onClick={toggleActive}
              title="Agent (MCP) mặc định làm việc với project active"
            >
              <Star size={14} className={isActive ? "fill-current" : ""} /> {isActive ? "Đang active" : "Đặt active"}
            </Button>
            <Button onClick={() => api.openProjectTerminal(project.id).catch(fail)} title="PowerShell trong repo, đã nạp env của dự án">
              <Terminal size={14} /> Terminal
            </Button>
            {project.repoPath && (
              <>
                <Button onClick={() => api.openInEditor(project.repoPath).catch(fail)} title="Mở bằng VS Code">
                  <Code2 size={14} />
                </Button>
                <Button onClick={() => api.openPath(project.repoPath).catch(fail)} title="Mở thư mục">
                  <FolderOpen size={14} />
                </Button>
              </>
            )}
            <Button onClick={() => editProject(project)} title="Cài đặt dự án">
              <Settings2 size={14} />
            </Button>
          </div>
        </div>

        <div className="mt-4 flex items-center gap-5">
          {tabBtn("resources", <>Tài nguyên <span className="text-faint">{items.length}</span></>)}
          {cfItems.length > 0 && tabBtn("cloudflare", <><Cloud size={14} /> Cloudflare</>)}
          {tabBtn("agent", <><Bot size={14} /> Agent context</>)}
          <span className="ml-auto pb-2 text-[11.5px] text-faint" title={policy?.desc}>
            Agent:{" "}
            <span className={project.agentPolicy === "full" ? "font-medium text-red-300" : "text-muted"}>
              {policy?.label}
            </span>
          </span>
        </div>
      </header>

      <div className="min-h-0 flex-1 overflow-y-auto px-7 py-5">
        {tab === "resources" && (
          <>
            <div className="mb-4 flex flex-wrap items-center gap-2">
              <div className="relative w-64">
                <Search size={14} className="absolute left-2.5 top-1/2 -translate-y-1/2 text-faint" />
                <input
                  className="field-input h-8 pl-8"
                  placeholder="Lọc trong dự án…"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                />
              </div>
              <form
                className="flex min-w-[280px] flex-1 items-center gap-1.5"
                onSubmit={(e) => {
                  e.preventDefault();
                  runQuick();
                }}
              >
                <div className="relative flex-1">
                  <Play size={13} className="absolute left-2.5 top-1/2 -translate-y-1/2 text-faint" />
                  <input
                    className="field-input h-8 pl-8 font-mono text-[12px]"
                    placeholder="Chạy lệnh trong repo với env dự án — VD: npx wrangler whoami"
                    value={cmd}
                    onChange={(e) => setCmd(e.target.value)}
                  />
                </div>
              </form>
              <Button onClick={() => setSshImport(true)} title="Import các Host trong ~/.ssh/config thành SSH item">
                <TerminalSquare size={14} /> Import SSH config
              </Button>
              <Button variant="primary" onClick={() => editItem(project.id, null, "account")}>
                <Plus size={14} /> Thêm
              </Button>
            </div>

            {items.length === 0 ? (
              <div className="rounded-xl border border-dashed border-line-2 p-6">
                <div className="mb-3 text-[14px] font-medium">Thêm tài nguyên đầu tiên cho {project.name}</div>
                <div className="grid grid-cols-2 gap-2 md:grid-cols-4">
                  {KINDS.filter((k) => ["ssh", "cloudflare", "domain", "account", "server", "database", "env", "command"].includes(k.kind)).map(
                    (k) => {
                      const I = k.icon;
                      return (
                        <button
                          key={k.kind}
                          onClick={() => editItem(project.id, null, k.kind)}
                          className="flex items-center gap-2 rounded-lg border border-line bg-panel px-3 py-2.5 text-left text-[12.5px] hover:border-line-2"
                        >
                          <I size={15} className={k.color} /> {k.label}
                        </button>
                      );
                    }
                  )}
                </div>
                <button className="mt-3 text-[12.5px] text-muted hover:text-fg" onClick={() => setSshImport(true)}>
                  hoặc import các host trong ~/.ssh/config →
                </button>
              </div>
            ) : grouped.length === 0 ? (
              <Empty icon={<Search size={24} />} title="Không có kết quả" />
            ) : (
              grouped.map(([section, list]) => (
                <section key={section} className="mb-6">
                  <div className="mb-2 flex items-center gap-2">
                    <h2 className="text-[12px] font-semibold uppercase tracking-wider text-faint">{section}</h2>
                    <span className="text-[11px] text-faint">{list.length}</span>
                    <div className="h-px flex-1 bg-line" />
                    <button
                      className="text-[11.5px] text-faint hover:text-fg"
                      onClick={() =>
                        editItem(project.id, null, KINDS.find((k) => k.defaultSection === section)?.kind ?? "account", section)
                      }
                    >
                      + thêm vào {section}
                    </button>
                  </div>
                  <div className="grid grid-cols-[repeat(auto-fill,minmax(360px,1fr))] gap-3">
                    {list.map((i) => (
                      <ItemCard key={i.id} item={i} projectId={project.id} />
                    ))}
                  </div>
                </section>
              ))
            )}
          </>
        )}
        {tab === "cloudflare" && cfItems.length > 0 && <CloudflarePanel items={cfItems} />}
        {tab === "agent" && <AgentContextTab projectId={project.id} />}
      </div>
      {sshImport && <SshImportModal projectId={project.id} onClose={() => setSshImport(false)} />}
    </div>
  );
}

