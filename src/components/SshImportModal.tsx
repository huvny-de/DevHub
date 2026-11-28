import { open } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, FileSearch, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { api, type SshConfigScan } from "../lib/api";
import { useStore } from "../store";
import { Button, Label, Modal } from "./ui";

function target(h: { user: string; host: string; port: string }) {
  return `${h.user ? `${h.user}@` : ""}${h.host}${h.port && h.port !== "22" ? `:${h.port}` : ""}`;
}

export function SshImportModal({ projectId, onClose }: { projectId: string; onClose: () => void }) {
  const project = useStore((s) => s.projects.find((p) => p.id === projectId));
  const sections = useStore((s) => s.settings?.sections ?? []);
  const refresh = useStore((s) => s.refresh);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [path, setPath] = useState<string | null>(null);
  const [draft, setDraft] = useState("");
  const [scan, setScan] = useState<SshConfigScan | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [section, setSection] = useState("Hosting");
  const [busy, setBusy] = useState(false);

  const load = useCallback(
    async (p: string | null) => {
      try {
        const r = await api.sshConfigScan(p ?? undefined);
        setScan(r);
        setDraft(r.path);
        // New hosts are ticked; ones already in the vault are left for the user to opt in.
        setPicked(new Set(r.hosts.filter((h) => !h.existingId).map((h) => h.alias)));
      } catch (e) {
        fail(e);
      }
    },
    [fail]
  );

  useEffect(() => {
    load(path);
  }, [path, load]);

  const pickFile = async () => {
    const f = await open({ multiple: false, directory: false, title: "Chọn file SSH config" });
    if (typeof f === "string") setPath(f);
  };

  const toggle = (alias: string) =>
    setPicked((s) => {
      const n = new Set(s);
      if (n.has(alias)) n.delete(alias);
      else n.add(alias);
      return n;
    });

  const hosts = scan?.hosts ?? [];
  const nNew = hosts.filter((h) => picked.has(h.alias) && !h.existingId).length;
  const nUpd = hosts.filter((h) => picked.has(h.alias) && h.existingId).length;

  const run = async () => {
    setBusy(true);
    try {
      const r = await api.sshConfigImport(path, projectId, section, [...picked]);
      await refresh();
      toast(
        [r.created && `Đã thêm ${r.created} SSH host`, r.updated && `cập nhật ${r.updated}`].filter(Boolean).join(", ") ||
          "Không có gì thay đổi"
      );
      onClose();
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      title={`Import SSH config vào ${project?.name ?? ""}`}
      onClose={onClose}
      width="max-w-2xl"
      footer={
        <>
          <span className="mr-auto text-[12px] text-faint">
            {nNew} mới{nUpd > 0 && ` · ${nUpd} cập nhật`}
          </span>
          <Button variant="ghost" onClick={onClose}>
            Hủy
          </Button>
          <Button variant="primary" disabled={busy || picked.size === 0} onClick={run}>
            Import {picked.size} host
          </Button>
        </>
      }
    >
      <div className="mb-3 flex items-center gap-2">
        <form
          className="min-w-0 flex-1"
          onSubmit={(e) => {
            e.preventDefault();
            const p = draft.trim();
            if (p === (path ?? scan?.path)) load(path);
            else setPath(p || null);
          }}
        >
          <input
            className="field-input h-7 font-mono text-[12px]"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            placeholder="Đường dẫn file SSH config — Enter để đọc"
            spellCheck={false}
          />
        </form>
        <Button size="sm" onClick={() => load(path)} title="Đọc lại">
          <RefreshCw size={13} />
        </Button>
        <Button size="sm" onClick={pickFile}>
          <FileSearch size={13} /> Chọn file khác…
        </Button>
      </div>

      {scan && !scan.found && (
        <div className="rounded-lg border border-dashed border-line-2 p-5 text-center text-[13px] text-muted">
          Không tìm thấy file này. Chọn một file SSH config khác (VD: copy từ máy cũ).
        </div>
      )}
      {scan?.found && hosts.length === 0 && (
        <div className="rounded-lg border border-dashed border-line-2 p-5 text-center text-[13px] text-muted">
          File không có dòng <code>Host</code> cụ thể nào (chỉ có wildcard như <code>Host *</code>).
        </div>
      )}

      {hosts.length > 0 && (
        <>
          <div className="mb-1.5 flex items-center gap-3 text-[12px] text-faint">
            <span>{hosts.length} host</span>
            <button className="hover:text-fg" onClick={() => setPicked(new Set(hosts.map((h) => h.alias)))}>
              Chọn tất cả
            </button>
            <button className="hover:text-fg" onClick={() => setPicked(new Set())}>
              Bỏ chọn
            </button>
          </div>
          <div className="divide-y divide-line overflow-hidden rounded-lg border border-line">
            {hosts.map((h) => (
              <label key={h.alias} className="flex cursor-pointer items-start gap-3 px-3 py-2.5 hover:bg-panel-2">
                <input
                  type="checkbox"
                  className="mt-1 accent-[var(--color-accent)]"
                  checked={picked.has(h.alias)}
                  onChange={() => toggle(h.alias)}
                />
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    <span className="text-[13.5px] font-medium">{h.alias}</span>
                    <span className="truncate font-mono text-[12px] text-muted">{target(h)}</span>
                    {h.existingId && (
                      <span className="ml-auto shrink-0 rounded bg-amber-500/10 px-1.5 py-0.5 text-[11px] text-amber-300">
                        Đã có{h.existingProject ? ` trong ${h.existingProject}` : ""} — chọn để cập nhật
                      </span>
                    )}
                  </div>
                  <div className="mt-0.5 flex flex-wrap gap-x-3 text-[11.5px] text-faint">
                    {h.keyPath && (
                      <span className={`font-mono ${h.keyExists ? "" : "text-amber-300"}`}>
                        {!h.keyExists && <AlertTriangle size={11} className="mr-1 inline" />}
                        key: {h.keyPath}
                        {!h.keyExists && " (không có trên máy này)"}
                      </span>
                    )}
                    {h.jumpHost && <span className="font-mono">jump: {h.jumpHost}</span>}
                    {h.extra.length > 0 && <span title={h.extra.join("\n")}>+{h.extra.length} tùy chọn khác (ghi vào notes)</span>}
                  </div>
                </div>
              </label>
            ))}
          </div>

          <div className="mt-4 w-56">
            <Label>Mục cho host mới</Label>
            <input className="field-input" list="ssh-import-sections" value={section} onChange={(e) => setSection(e.target.value)} />
            <datalist id="ssh-import-sections">
              {sections.map((s) => (
                <option key={s} value={s} />
              ))}
            </datalist>
          </div>
          <p className="mt-3 text-[11.5px] text-faint">
            Chỉ lấy host, port, user, đường dẫn key và jump host — không đọc nội dung private key. Host đã có chỉ được bổ sung / sửa các
            trường này; mật khẩu, ghi chú và tag giữ nguyên.
          </p>
        </>
      )}
    </Modal>
  );
}
