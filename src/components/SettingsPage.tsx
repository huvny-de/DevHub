import { save } from "@tauri-apps/plugin-dialog";
import { Download, KeyRound } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { api, type Settings } from "../lib/api";
import { useStore } from "../store";
import { PasswordMeter, usePasswordCheck } from "./PasswordStrength";
import { SyncSettings } from "./SyncSettings";
import { Button, Label, Toggle } from "./ui";

function Section({ title, desc, children }: { title: string; desc?: string; children: ReactNode }) {
  return (
    <section className="mb-5 rounded-xl border border-line bg-panel p-5">
      <h2 className="font-medium">{title}</h2>
      {desc && <p className="mb-3 mt-0.5 text-[12.5px] text-muted">{desc}</p>}
      <div className={desc ? "" : "mt-3"}>{children}</div>
    </section>
  );
}

export function SettingsPage() {
  const settings = useStore((s) => s.settings);
  const setSettings = useStore((s) => s.setSettings);
  const dataDir = useStore((s) => s.dataDir);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [draft, setDraft] = useState<Settings | null>(settings);
  const [sections, setSections] = useState("");
  const [pw, setPw] = useState({ old: "", next: "", again: "" });
  const [busy, setBusy] = useState(false);
  const loadSync = useStore((s) => s.loadSync);
  const pwCheck = usePasswordCheck(pw.next);

  useEffect(() => {
    setDraft(settings);
    setSections(settings?.sections.join(", ") ?? "");
  }, [settings]);

  if (!draft) return null;
  const set = (patch: Partial<Settings>) => setDraft({ ...draft, ...patch });

  const saveSettings = async () => {
    try {
      const saved = await api.saveSettings({
        ...draft,
        sections: sections
          .split(",")
          .map((s) => s.trim())
          .filter(Boolean),
      });
      setSettings(saved);
      toast("Đã lưu cài đặt");
    } catch (e) {
      fail(e);
    }
  };

  const changePw = async () => {
    if (pw.next !== pw.again) return toast("Mật khẩu mới chưa khớp", "err");
    setBusy(true);
    try {
      await api.vaultChangePassword(pw.old, pw.next);
      setPw({ old: "", next: "", again: "" });
      loadSync();
      toast("Đã đổi master password và mã hóa lại toàn bộ vault. Máy khác sẽ được hỏi mật khẩu mới khi đồng bộ.");
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };

  const backup = async () => {
    const stamp = new Date().toISOString().slice(0, 10);
    const path = await save({ defaultPath: `devhub-backup-${stamp}.db`, filters: [{ name: "DevHub vault", extensions: ["db"] }] });
    if (!path) return;
    try {
      await api.exportBackup(path);
      toast("Đã xuất backup (vẫn được mã hóa bằng master password)");
    } catch (e) {
      fail(e);
    }
  };

  return (
    <div className="h-full overflow-y-auto px-8 py-7">
      <div className="mx-auto max-w-3xl">
        <h1 className="mb-5 text-[20px] font-semibold tracking-tight">Cài đặt</h1>

        <Section title="Bảo mật">
          <div className="grid grid-cols-2 gap-4">
            <div>
              <Label hint="0 = không tự khóa">Tự khóa sau (phút không hoạt động)</Label>
              <input
                type="number"
                min={0}
                className="field-input"
                value={draft.autoLockMinutes}
                onChange={(e) => set({ autoLockMinutes: Math.max(0, Number(e.target.value)) })}
              />
            </div>
            <div>
              <Label>Xóa clipboard sau (giây)</Label>
              <input
                type="number"
                min={5}
                className="field-input"
                value={draft.clipboardClearSeconds}
                onChange={(e) => set({ clipboardClearSeconds: Number(e.target.value) })}
              />
            </div>
          </div>
          <div className="mt-4 border-t border-line pt-4">
            <Toggle
              checked={draft.screenGuard}
              onChange={(v) => set({ screenGuard: v })}
              label="Ẩn nội dung khi chụp / quay màn hình"
            />
            <p className="mt-1.5 pl-10 text-[12px] leading-relaxed text-muted">
              Cửa sổ DevHub hiện thành vùng trống trong ảnh chụp, bản quay và khi chia sẻ màn hình (Teams, Zoom, Meet…).
              Khi phát hiện công cụ chụp / quay (Snipping Tool, Win+Shift+S, Print Screen, OBS, Bandicam, Zoom đang
              chia sẻ…), DevHub che toàn bộ nội dung cho tới khi công cụ đóng. Tắt nếu bạn cần chia sẻ hay quay màn hình
              DevHub. Chỉ áp dụng trên máy này.
            </p>
          </div>
        </Section>

        <Section title="Phím tắt & tổ chức">
          <div className="grid grid-cols-2 gap-4">
            <div>
              <Label hint="mở DevHub + ô tìm nhanh từ bất kỳ đâu">Phím tắt toàn cục</Label>
              <input
                className="field-input font-mono text-[12.5px]"
                value={draft.globalShortcut}
                onChange={(e) => set({ globalShortcut: e.target.value })}
                placeholder="CommandOrControl+Shift+Space"
              />
            </div>
            <div>
              <Label hint="thứ tự hiển thị trong dự án">Các nhóm (layer) tài nguyên</Label>
              <input className="field-input" value={sections} onChange={(e) => setSections(e.target.value)} />
            </div>
          </div>
        </Section>

        <Section title="Agent bridge" desc="Cổng HTTP chỉ lắng nghe 127.0.0.1, xác thực bằng token ngẫu nhiên đổi mỗi lần khởi động.">
          <div className="flex items-end gap-6">
            <Toggle checked={draft.bridgeEnabled} onChange={(v) => set({ bridgeEnabled: v })} label="Bật agent bridge (MCP)" />
            <div className="w-40">
              <Label>Cổng</Label>
              <input
                type="number"
                className="field-input"
                value={draft.bridgePort}
                onChange={(e) => set({ bridgePort: Number(e.target.value) })}
              />
            </div>
          </div>
        </Section>

        <div className="mb-8 flex justify-end">
          <Button variant="primary" onClick={saveSettings}>
            Lưu cài đặt
          </Button>
        </div>

        <Section
          title="Đồng bộ mã hóa"
          desc="Toàn bộ vault được mã hóa bằng master password (Argon2id + XChaCha20-Poly1305) trước khi rời máy — Google / dịch vụ cloud chỉ thấy một file nhị phân. Các máy dùng chung master password; thay đổi được hợp nhất theo từng mục."
        >
          <SyncSettings />
        </Section>

        <Section title="Đổi master password" desc="Toàn bộ dữ liệu được mã hóa lại bằng khóa mới. Nhật ký hoạt động sẽ bị xóa.">
          <div className="grid grid-cols-3 gap-3">
            <input type="password" className="field-input" placeholder="Mật khẩu hiện tại" value={pw.old} onChange={(e) => setPw({ ...pw, old: e.target.value })} />
            <input type="password" className="field-input" placeholder="Mật khẩu mới (≥ 12)" value={pw.next} onChange={(e) => setPw({ ...pw, next: e.target.value })} />
            <input type="password" className="field-input" placeholder="Nhập lại" value={pw.again} onChange={(e) => setPw({ ...pw, again: e.target.value })} />
          </div>
          <div className="mt-2 grid grid-cols-3 gap-3">
            <PasswordMeter check={pwCheck} className="col-start-2" />
            {pw.again && pw.next !== pw.again && <div className="text-[11.5px] text-amber-300">Chưa khớp</div>}
          </div>
          <Button className="mt-3" onClick={changePw} disabled={busy || !pw.old || !pwCheck?.ok || pw.next !== pw.again}>
            <KeyRound size={14} /> Đổi mật khẩu
          </Button>
        </Section>

        <Section title="Sao lưu" desc="File backup là bản sao vault đã mã hóa — cần master password để mở. Muốn khôi phục: tắt app, chép file đè lên vault.db trong thư mục dữ liệu.">
          <div className="flex items-center gap-3">
            <Button onClick={backup}>
              <Download size={14} /> Xuất backup
            </Button>
            <Button variant="ghost" onClick={() => api.openPath(dataDir).catch(fail)}>
              Mở thư mục dữ liệu
            </Button>
            <span className="truncate font-mono text-[11.5px] text-faint">{dataDir}</span>
          </div>
        </Section>
      </div>
    </div>
  );
}
