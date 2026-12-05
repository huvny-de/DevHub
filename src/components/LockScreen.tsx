import { CloudDownload, Loader2, Lock, ShieldCheck } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { api, errorMessage } from "../lib/api";
import { useStore } from "../store";
import { PasswordMeter, usePasswordCheck } from "./PasswordStrength";
import { RestorePanel } from "./SyncSettings";
import { Button } from "./ui";

export function LockScreen({ mode }: { mode: "setup" | "locked" }) {
  const refresh = useStore((s) => s.refresh);
  const dataDir = useStore((s) => s.dataDir);
  const [pw, setPw] = useState("");
  const [pw2, setPw2] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [restoring, setRestoring] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);

  useEffect(() => inputRef.current?.focus(), [mode]);

  const check = usePasswordCheck(mode === "setup" ? pw : "");
  const canSubmit = mode === "locked" ? pw.length > 0 : !!check?.ok && pw === pw2;

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!canSubmit || busy) return;
    setBusy(true);
    setError("");
    try {
      if (mode === "setup") await api.vaultInit(pw);
      else await api.vaultUnlock(pw);
      setPw("");
      setPw2("");
      await refresh();
    } catch (err) {
      setError(errorMessage(err));
      setPw("");
      inputRef.current?.focus();
    } finally {
      setBusy(false);
    }
  };

  if (restoring)
    return (
      <div className="flex h-full items-center justify-center overflow-y-auto bg-[radial-gradient(ellipse_at_top,#1b1f3a_0%,var(--color-bg)_55%)] py-8">
        <div className="animate-pop w-[560px] rounded-2xl border border-line bg-panel/90 p-7 shadow-2xl shadow-black/60">
          <div className="mb-5 flex items-center gap-3">
            <div className="flex h-11 w-11 items-center justify-center rounded-xl bg-gradient-to-br from-indigo-500 to-sky-500">
              <CloudDownload size={21} className="text-white" />
            </div>
            <div>
              <div className="text-[17px] font-semibold">Khôi phục từ bản đồng bộ</div>
              <div className="text-[12.5px] text-muted">Dùng lại vault đã đồng bộ từ máy khác (cần master password của vault đó)</div>
            </div>
          </div>
          <RestorePanel onDone={refresh} onCancel={() => setRestoring(false)} />
        </div>
      </div>
    );

  return (
    <div className="flex h-full items-center justify-center bg-[radial-gradient(ellipse_at_top,#1b1f3a_0%,var(--color-bg)_55%)]">
      <form onSubmit={submit} className="animate-pop w-[380px] rounded-2xl border border-line bg-panel/90 p-7 shadow-2xl shadow-black/60">
        <div className="mb-5 flex items-center gap-3">
          <div className="flex h-11 w-11 items-center justify-center rounded-xl bg-gradient-to-br from-indigo-500 to-sky-500">
            {mode === "setup" ? <ShieldCheck size={22} className="text-white" /> : <Lock size={20} className="text-white" />}
          </div>
          <div>
            <div className="text-[17px] font-semibold">DevHub</div>
            <div className="text-[12.5px] text-muted">
              {mode === "setup" ? "Tạo master password cho vault" : "Nhập master password để mở khóa"}
            </div>
          </div>
        </div>

        <input
          ref={inputRef}
          type="password"
          className="field-input mb-2 h-10"
          placeholder={mode === "setup" ? "Master password (≥ 12 ký tự)" : "Master password"}
          value={pw}
          onChange={(e) => setPw(e.target.value)}
          autoComplete="current-password"
        />
        {mode === "setup" && (
          <>
            <PasswordMeter check={check} className="mb-3" />
            <input
              type="password"
              className="field-input mb-2 h-10"
              placeholder="Nhập lại master password"
              value={pw2}
              onChange={(e) => setPw2(e.target.value)}
              autoComplete="new-password"
            />
            {pw2 && pw !== pw2 && <div className="mb-2 text-[12px] text-amber-300">Hai mật khẩu chưa khớp</div>}
            <p className="mb-3 text-[12px] leading-relaxed text-muted">
              Toàn bộ dữ liệu được mã hóa bằng khóa sinh từ mật khẩu này (Argon2id + XChaCha20-Poly1305). Nên dùng passphrase
              4–5 từ ngẫu nhiên — dễ nhớ mà khó đoán.{" "}
              <span className="text-amber-300">Quên mật khẩu = mất dữ liệu</span>, không có cách khôi phục.
            </p>
          </>
        )}
        {error && <div className="mb-3 rounded-md bg-red-500/10 px-3 py-2 text-[12.5px] text-red-300">{error}</div>}
        <Button type="submit" variant="primary" className="h-10 w-full" disabled={!canSubmit || busy}>
          {busy && <Loader2 size={15} className="animate-spin" />}
          {mode === "setup" ? "Tạo vault" : "Mở khóa"}
        </Button>
        {mode === "setup" && (
          <button
            type="button"
            className="mt-3 flex w-full items-center justify-center gap-1.5 text-[12.5px] text-muted hover:text-fg"
            onClick={() => setRestoring(true)}
          >
            <CloudDownload size={14} /> Đã dùng DevHub ở máy khác? Khôi phục từ Google Drive
          </button>
        )}
        <div className="mt-4 truncate text-center text-[11px] text-faint" title={dataDir}>
          {dataDir}
        </div>
      </form>
    </div>
  );
}
