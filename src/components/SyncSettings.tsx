import { open } from "@tauri-apps/plugin-dialog";
import { Cloud, CloudAlert, ExternalLink, FolderOpen, HardDrive, Loader2, LogOut, RefreshCw, ShieldAlert } from "lucide-react";
import { useEffect, useState } from "react";
import { api, errorCode, errorMessage, type SyncProvider, type SyncStatus } from "../lib/api";
import { useStore } from "../store";
import { Button, Label, Toggle } from "./ui";
import { relTime } from "./ui";

const CONSOLE_URL = "https://console.cloud.google.com/apis/credentials";

function GoogleSetupHelp() {
  const fail = useStore((s) => s.fail);
  return (
    <details className="mt-3 rounded-lg border border-line bg-bg/60 px-3 py-2 text-[12.5px] text-muted">
      <summary className="cursor-pointer select-none text-fg">Cách lấy Client ID (làm 1 lần, ~3 phút)</summary>
      <ol className="mt-2 list-decimal space-y-1 pl-5 leading-relaxed">
        <li>
          Mở Google Cloud Console, tạo project (VD <b>DevHub</b>).{" "}
          <button className="inline-flex items-center gap-1 text-accent hover:underline" onClick={() => api.openUrl(CONSOLE_URL).catch(fail)}>
            Mở console <ExternalLink size={11} />
          </button>
        </li>
        <li>
          <b>APIs &amp; Services → Library</b>: bật <b>Google Drive API</b>.
        </li>
        <li>
          <b>OAuth consent screen</b>: chọn External, điền tên app + email. Ở mục Audience bấm <b>Publish app</b> (In
          production) — nếu để Testing, Google sẽ bắt đăng nhập lại sau 7 ngày.
        </li>
        <li>
          <b>Credentials → Create credentials → OAuth client ID</b>, loại <b>Desktop app</b>. Copy Client ID và Client
          secret dán vào đây.
        </li>
        <li>
          Bấm <b>Kết nối</b>, đăng nhập Google. Nếu thấy cảnh báo “Google hasn’t verified this app”, chọn Advanced → Go to
          DevHub (đây là app của chính bạn).
        </li>
      </ol>
      <p className="mt-2 text-faint">
        DevHub chỉ xin quyền <code>drive.appdata</code>: một thư mục ẩn riêng của app, không đọc được file nào khác trong
        Drive của bạn.
      </p>
    </details>
  );
}

function GDriveConnect({ status, onChange }: { status: SyncStatus; onChange: (s: SyncStatus) => void }) {
  const fail = useStore((s) => s.fail);
  const toast = useStore((s) => s.toast);
  const [clientId, setClientId] = useState(status.clientId);
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);

  if (status.provider === "gdrive" && status.connected) {
    return (
      <div className="flex items-center gap-3 rounded-lg border border-emerald-500/30 bg-emerald-500/[0.06] px-3 py-2.5 text-[13px]">
        <Cloud size={16} className="text-emerald-300" />
        <span>
          Đã kết nối Google Drive{status.account ? <> · <b>{status.account}</b></> : null}
        </span>
        <Button
          size="sm"
          variant="ghost"
          className="ml-auto"
          onClick={async () => {
            try {
              onChange(await api.gdriveDisconnect());
              toast("Đã ngắt kết nối Google Drive");
            } catch (e) {
              fail(e);
            }
          }}
        >
          <LogOut size={13} /> Ngắt kết nối
        </Button>
      </div>
    );
  }

  const connect = async () => {
    setBusy(true);
    try {
      const s = await api.gdriveConnect(clientId.trim(), secret.trim());
      setSecret("");
      onChange(s);
      toast(`Đã kết nối Google Drive${s.account ? ` (${s.account})` : ""}`);
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div>
      <div className="grid grid-cols-2 gap-3">
        <div>
          <Label>OAuth Client ID</Label>
          <input
            className="field-input font-mono text-[12px]"
            placeholder="xxxx.apps.googleusercontent.com"
            value={clientId}
            onChange={(e) => setClientId(e.target.value)}
          />
        </div>
        <div>
          <Label hint={status.hasClientSecret ? "đã lưu — để trống nếu không đổi" : undefined}>Client secret</Label>
          <input
            type="password"
            className="field-input font-mono text-[12px]"
            placeholder={status.hasClientSecret ? "••••••••" : "GOCSPX-…"}
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
          />
        </div>
      </div>
      <div className="mt-3 flex items-center gap-3">
        <Button variant="primary" onClick={connect} disabled={busy || !clientId.trim() || (!secret.trim() && !status.hasClientSecret)}>
          {busy ? <Loader2 size={14} className="animate-spin" /> : <Cloud size={14} />}
          {busy ? "Đang chờ đăng nhập trong trình duyệt…" : "Kết nối Google Drive"}
        </Button>
      </div>
      <GoogleSetupHelp />
    </div>
  );
}

function FolderPicker({ value, onPick }: { value: string; onPick: (path: string) => void }) {
  const [detected, setDetected] = useState<string[]>([]);
  const [path, setPath] = useState(value);
  useEffect(() => {
    api.syncDetectFolders().then(setDetected).catch(() => {});
  }, []);
  useEffect(() => setPath(value), [value]);
  const browse = async () => {
    const dir = await open({ directory: true, multiple: false, title: "Chọn thư mục được đồng bộ lên cloud" });
    if (typeof dir === "string") {
      setPath(dir);
      onPick(dir);
    }
  };
  return (
    <div>
      <Label hint="Google Drive for desktop, OneDrive, Dropbox… sẽ tự đẩy file lên cloud">Thư mục đồng bộ</Label>
      <div className="flex gap-2">
        <input
          className="field-input font-mono text-[12px]"
          placeholder="VD: G:\My Drive\DevHub"
          value={path}
          onChange={(e) => setPath(e.target.value)}
          onBlur={() => path.trim() && path !== value && onPick(path.trim())}
        />
        <Button onClick={browse}>
          <FolderOpen size={14} /> Chọn
        </Button>
      </div>
      {detected.length > 0 && (
        <div className="mt-2 flex flex-wrap items-center gap-1.5 text-[12px] text-faint">
          Tìm thấy:
          {detected.map((d) => (
            <button
              key={d}
              className="rounded-md border border-line bg-panel-2 px-2 py-0.5 font-mono text-[11.5px] text-muted hover:text-fg"
              onClick={() => {
                setPath(d);
                onPick(d);
              }}
            >
              {d}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function ProviderTabs({ value, onChange, allowNone }: { value: SyncProvider; onChange: (p: SyncProvider) => void; allowNone: boolean }) {
  const opts: { v: SyncProvider; label: string; icon: React.ReactNode }[] = [
    ...(allowNone ? [{ v: "none" as const, label: "Tắt", icon: null }] : []),
    { v: "gdrive", label: "Google Drive", icon: <Cloud size={13} /> },
    { v: "folder", label: "Thư mục đồng bộ", icon: <HardDrive size={13} /> },
  ];
  return (
    <div className="mb-4 inline-flex rounded-lg border border-line bg-bg p-0.5">
      {opts.map((o) => (
        <button
          key={o.v}
          onClick={() => onChange(o.v)}
          className={`flex items-center gap-1.5 rounded-md px-3 py-1.5 text-[12.5px] ${
            value === o.v ? "bg-panel-2 text-fg shadow" : "text-muted hover:text-fg"
          }`}
        >
          {o.icon}
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** Settings page section: configure and run encrypted sync. */
export function SyncSettings() {
  const status = useStore((s) => s.sync);
  const loadSync = useStore((s) => s.loadSync);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [provider, setProvider] = useState<SyncProvider>(status?.provider ?? "none");
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    loadSync();
  }, [loadSync]);
  useEffect(() => {
    if (status) setProvider(status.provider === "none" && provider !== "none" ? provider : status.provider);
  }, [status?.provider]);

  if (!status) return null;
  const set = (s: SyncStatus) => useStore.setState({ sync: s });

  const configure = async (p: SyncProvider, folder?: string, auto = status.auto) => {
    try {
      set(await api.syncConfigure({ provider: p, folder: folder ?? status.folder, auto }));
    } catch (e) {
      fail(e);
    }
  };

  const pickProvider = (p: SyncProvider) => {
    setProvider(p);
    if (p === "none") configure("none");
    else if (p === "folder" && status.folder) configure("folder", status.folder);
    else if (p === "gdrive" && status.account) configure("gdrive");
  };

  const syncNow = async (password?: string) => {
    setBusy(true);
    try {
      const r = await api.syncNow(password);
      setPw("");
      toast(
        r.adoptedRemoteKey
          ? "Đã hợp nhất. Master password trên máy này giờ là mật khẩu của bản đồng bộ."
          : r.changedLocal
            ? "Đã đồng bộ — có dữ liệu mới từ máy khác"
            : r.pushed
              ? "Đã đẩy bản mã hóa lên"
              : "Đã đồng bộ, không có thay đổi"
      );
    } catch (e) {
      if (errorCode(e) !== "sync_password") fail(e);
    } finally {
      setBusy(false);
      loadSync();
    }
  };

  const ready = status.provider !== "none" && status.provider === provider && status.connected;

  return (
    <div>
      <ProviderTabs value={provider} onChange={pickProvider} allowNone />

      {provider === "gdrive" && <GDriveConnect status={status} onChange={set} />}
      {provider === "folder" && <FolderPicker value={status.folder} onPick={(f) => configure("folder", f)} />}
      {provider !== "none" && status.weakPassword && (
        <div className="mt-3 flex items-start gap-2 rounded-md border border-amber-500/40 bg-amber-500/[0.06] px-3 py-2 text-[12.5px] text-amber-200/90">
          <ShieldAlert size={14} className="mt-0.5 shrink-0" />
          <span>
            Master password hiện tại yếu. Ai đọc được file đồng bộ (ví dụ chiếm được tài khoản Google) có thể đoán mật khẩu
            offline không giới hạn. Hãy đổi sang passphrase mạnh ở mục <b>Đổi master password</b> bên dưới.
          </span>
        </div>
      )}
      {provider === "none" && (
        <p className="text-[12.5px] text-muted">
          Vault chỉ nằm trên máy này. Bật đồng bộ để dùng trên nhiều máy và có bản sao an toàn trên cloud.
        </p>
      )}

      {ready && (
        <div className="mt-4 border-t border-line pt-4">
          <div className="flex flex-wrap items-center gap-3">
            <Button onClick={() => syncNow()} disabled={busy || status.syncing}>
              <RefreshCw size={14} className={busy || status.syncing ? "animate-spin" : ""} /> Đồng bộ ngay
            </Button>
            <Toggle checked={status.auto} onChange={(v) => configure(status.provider, undefined, v)} label="Tự động (sau mỗi thay đổi + 5 phút/lần)" />
            <span className="ml-auto text-[12px] text-faint">
              {status.lastSyncAt ? `Lần cuối ${relTime(status.lastSyncAt)}` : "Chưa đồng bộ lần nào"}
              {status.remoteDevice ? ` · bản trên cloud từ ${status.remoteDevice}` : ""}
            </span>
          </div>
          {status.lastError && (
            <div className="mt-3 flex items-start gap-2 rounded-md bg-red-500/10 px-3 py-2 text-[12.5px] text-red-300">
              <CloudAlert size={14} className="mt-0.5 shrink-0" /> {status.lastError}
            </div>
          )}
          {status.needsPassword && (
            <form
              className="mt-3 rounded-lg border border-amber-500/40 bg-amber-500/[0.06] p-3"
              onSubmit={(e) => {
                e.preventDefault();
                if (pw) syncNow(pw);
              }}
            >
              <p className="mb-2 text-[12.5px] text-amber-200/90">
                Bản đồng bộ được mã hóa bằng mật khẩu khác (đã đổi mật khẩu trên máy khác, hoặc là vault của máy khác). Nhập
                mật khẩu đó để hợp nhất. Nếu bản trên cloud mới hơn, master password ở máy này sẽ đổi theo nó.
              </p>
              <div className="flex gap-2">
                <input
                  type="password"
                  className="field-input"
                  placeholder="Mật khẩu của bản đồng bộ"
                  value={pw}
                  onChange={(e) => setPw(e.target.value)}
                  autoFocus
                />
                <Button type="submit" variant="primary" disabled={!pw || busy}>
                  {busy && <Loader2 size={14} className="animate-spin" />} Hợp nhất
                </Button>
              </div>
            </form>
          )}
        </div>
      )}
    </div>
  );
}

/** Lock screen (no vault yet): rebuild the vault from a sync copy. */
export function RestorePanel({ onDone, onCancel }: { onDone: () => void; onCancel: () => void }) {
  const [status, setStatus] = useState<SyncStatus | null>(null);
  const [provider, setProvider] = useState<SyncProvider>("gdrive");
  const [found, setFound] = useState<boolean | null>(null);
  const [pw, setPw] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    api.syncStatus().then((s) => {
      setStatus(s);
      if (s.provider !== "none") setProvider(s.provider);
    });
  }, []);

  const probe = async () => {
    setBusy(true);
    setError("");
    try {
      const r = await api.syncProbe();
      setFound(r.found);
      if (!r.found) setError("Không thấy bản đồng bộ nào ở đây.");
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const restore = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError("");
    try {
      await api.syncRestore(pw);
      setPw("");
      onDone();
    } catch (err) {
      setError(errorMessage(err));
      setPw("");
    } finally {
      setBusy(false);
    }
  };

  if (!status) return null;
  const ready = status.provider === provider && status.connected;

  return (
    <div>
      <ProviderTabs
        value={provider}
        onChange={(p) => {
          setProvider(p);
          setFound(null);
          setError("");
        }}
        allowNone={false}
      />
      {provider === "gdrive" && (
        <GDriveConnect
          status={status}
          onChange={(s) => {
            setStatus(s);
            setFound(null);
          }}
        />
      )}
      {provider === "folder" && (
        <FolderPicker
          value={status.folder}
          onPick={async (f) => {
            try {
              setStatus(await api.syncConfigure({ provider: "folder", folder: f, auto: true }));
              setFound(null);
            } catch (e) {
              setError(errorMessage(e));
            }
          }}
        />
      )}

      {ready && found !== true && (
        <Button className="mt-4 w-full" onClick={probe} disabled={busy}>
          {busy ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />} Tìm bản đồng bộ
        </Button>
      )}
      {ready && found && (
        <form onSubmit={restore} className="mt-4">
          <Label>Master password của vault đã đồng bộ</Label>
          <input type="password" className="field-input h-10" value={pw} onChange={(e) => setPw(e.target.value)} autoFocus />
          <Button type="submit" variant="primary" className="mt-3 h-10 w-full" disabled={!pw || busy}>
            {busy && <Loader2 size={15} className="animate-spin" />} Khôi phục vault
          </Button>
        </form>
      )}
      {error && <div className="mt-3 rounded-md bg-red-500/10 px-3 py-2 text-[12.5px] text-red-300">{error}</div>}
      <button type="button" className="mt-4 w-full text-center text-[12px] text-muted hover:text-fg" onClick={onCancel}>
        ← Tạo vault mới thay vì khôi phục
      </button>
    </div>
  );
}
