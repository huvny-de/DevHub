import { open } from "@tauri-apps/plugin-dialog";
import { FolderSearch, Trash2 } from "lucide-react";
import { useMemo, useState } from "react";
import { api, type AgentPolicy, type Project } from "../lib/api";
import { PROJECT_COLORS } from "../lib/kinds";
import { useStore } from "../store";
import { Button, Label, Modal, Toggle, confirmDialog } from "./ui";

export const POLICIES: { value: AgentPolicy; label: string; desc: string }[] = [
  { value: "off", label: "Tắt", desc: "Agent không thấy dự án này." },
  { value: "read", label: "Chỉ đọc", desc: "Agent đọc được context (không có secret), không chạy lệnh." },
  { value: "ask", label: "Hỏi trước", desc: "Mỗi lệnh / SSH / secret đều hiện hộp duyệt trong DevHub." },
  { value: "auto", label: "Tự động", desc: "Agent chạy lệnh & SSH không cần duyệt. Lấy secret vẫn phải duyệt." },
  {
    value: "full",
    label: "Toàn quyền",
    desc: "Không hỏi gì cả: lệnh, SSH, đọc secret, sửa / xóa dữ liệu đều tự chạy. Item “Ẩn với AI agent” vẫn ẩn.",
  },
];

function blank(): Project {
  return {
    id: "",
    name: "",
    group: "",
    color: PROJECT_COLORS[Math.floor(Math.random() * PROJECT_COLORS.length)],
    description: "",
    repoPath: "",
    agentPolicy: "ask",
    agentNotes: "",
    pinned: false,
    archived: false,
    createdAt: 0,
    updatedAt: 0,
  };
}

export function ProjectEditor() {
  const editing = useStore((s) => s.editingProject);
  const close = () => useStore.getState().editProject(null);
  const upsert = useStore((s) => s.upsertProject);
  const remove = useStore((s) => s.removeProject);
  const setView = useStore((s) => s.setView);
  const projects = useStore((s) => s.projects);
  const items = useStore((s) => s.items);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const isNew = editing === "new";
  const [p, setP] = useState<Project>(isNew || !editing ? blank() : { ...editing });
  const set = (patch: Partial<Project>) => setP({ ...p, ...patch });
  const pickPolicy = async (v: AgentPolicy) => {
    if (
      v === "full" &&
      p.agentPolicy !== "full" &&
      !(await confirmDialog(
        "Bật Toàn quyền? AI agent sẽ chạy lệnh, SSH, đọc secret, sửa và xóa dữ liệu của dự án này mà không hỏi bạn. Chỉ bật khi bạn tin tưởng agent đang dùng.",
      ))
    )
      return;
    setP((cur) => ({ ...cur, agentPolicy: v }));
  };
  const groups = useMemo(() => [...new Set(projects.map((x) => x.group).filter(Boolean))].sort(), [projects]);

  const save = async () => {
    if (!p.name.trim()) return toast("Cần nhập tên dự án", "err");
    try {
      const saved = await api.saveProject({ ...p, name: p.name.trim(), group: p.group.trim(), repoPath: p.repoPath.trim() });
      upsert(saved);
      if (isNew) setView({ kind: "project", id: saved.id });
      toast(isNew ? "Đã tạo dự án" : "Đã lưu");
      close();
    } catch (e) {
      fail(e);
    }
  };

  const del = async () => {
    const n = items.filter((i) => i.projectId === p.id).length;
    if (!(await confirmDialog(`Xóa dự án "${p.name}" và ${n} tài nguyên thuộc dự án?\nKhông thể hoàn tác.`))) return;
    try {
      await api.deleteProject(p.id);
      remove(p.id);
      toast("Đã xóa dự án");
      close();
    } catch (e) {
      fail(e);
    }
  };

  const browse = async () => {
    const dir = await open({ directory: true, defaultPath: p.repoPath || undefined });
    if (typeof dir === "string") set({ repoPath: dir });
  };

  return (
    <Modal
      title={isNew ? "Dự án mới" : `Cài đặt dự án`}
      onClose={close}
      width="max-w-2xl"
      footer={
        <>
          {!isNew && (
            <Button variant="danger" className="mr-auto" onClick={del}>
              <Trash2 size={14} /> Xóa dự án
            </Button>
          )}
          <Button variant="ghost" onClick={close}>
            Hủy
          </Button>
          <Button variant="primary" onClick={save}>
            {isNew ? "Tạo" : "Lưu"}
          </Button>
        </>
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        <div className="grid grid-cols-[1fr_200px] gap-3">
          <div>
            <Label>Tên dự án</Label>
            <input autoFocus className="field-input" value={p.name} onChange={(e) => set({ name: e.target.value })} placeholder="Acme" />
          </div>
          <div>
            <Label>Nhóm / Workspace</Label>
            <input
              className="field-input"
              list="devhub-groups"
              value={p.group}
              onChange={(e) => set({ group: e.target.value })}
              placeholder="Cá nhân / Khách hàng A"
            />
            <datalist id="devhub-groups">
              {groups.map((g) => (
                <option key={g} value={g} />
              ))}
            </datalist>
          </div>
        </div>

        <div className="mt-3">
          <Label>Màu</Label>
          <div className="flex gap-1.5">
            {PROJECT_COLORS.map((c) => (
              <button
                type="button"
                key={c}
                onClick={() => set({ color: c })}
                className={`h-6 w-6 rounded-md transition-transform ${p.color === c ? "scale-110 ring-2 ring-white/70 ring-offset-2 ring-offset-panel" : ""}`}
                style={{ background: c }}
                aria-label={c}
              />
            ))}
          </div>
        </div>

        <div className="mt-3">
          <Label>Mô tả</Label>
          <input
            className="field-input"
            value={p.description}
            onChange={(e) => set({ description: e.target.value })}
            placeholder="Nền tảng anti-detect browser, Tauri + Rust"
          />
        </div>

        <div className="mt-3">
          <Label hint="terminal, lệnh và agent sẽ chạy trong thư mục này">Thư mục repo local</Label>
          <div className="flex gap-1.5">
            <input
              className="field-input font-mono text-[12.5px]"
              value={p.repoPath}
              onChange={(e) => set({ repoPath: e.target.value })}
              placeholder="C:\code\acme"
            />
            <Button type="button" onClick={browse}>
              <FolderSearch size={14} />
            </Button>
          </div>
        </div>

        <div className="mt-4">
          <Label>Quyền của AI agent</Label>
          <div className="grid grid-cols-2 gap-1.5">
            {POLICIES.map((o) => (
              <button
                type="button"
                key={o.value}
                onClick={() => pickPolicy(o.value)}
                className={`rounded-lg border px-3 py-2 text-left transition-colors ${
                  p.agentPolicy === o.value
                    ? o.value === "full"
                      ? "border-red-500/60 bg-red-500/10"
                      : "border-accent bg-accent/10"
                    : "border-line hover:border-line-2"
                }`}
              >
                <div className={`text-[13px] font-medium ${o.value === "full" ? "text-red-300" : ""}`}>{o.label}</div>
                <div className="text-[11.5px] leading-snug text-muted">{o.desc}</div>
              </button>
            ))}
          </div>
        </div>

        <div className="mt-3">
          <Label hint="agent đọc phần này đầu tiên">Hướng dẫn cho agent</Label>
          <textarea
            className="field-input min-h-[96px] resize-y text-[12.5px]"
            value={p.agentNotes}
            onChange={(e) => set({ agentNotes: e.target.value })}
            placeholder={"- Deploy portal: cd portal && npx wrangler deploy\n- Không restart service X trong giờ hành chính\n- DB production chỉ được đọc"}
          />
        </div>

        <div className="mt-3 flex gap-6">
          <Toggle checked={p.pinned} onChange={(v) => set({ pinned: v })} label="Ghim lên đầu" />
          {!isNew && <Toggle checked={p.archived} onChange={(v) => set({ archived: v })} label="Lưu trữ" />}
        </div>
        <button type="submit" className="hidden" />
      </form>
    </Modal>
  );
}
