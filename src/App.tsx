import { listen } from "@tauri-apps/api/event";
import { Cloud, CloudAlert, CloudOff, Loader2, Star, TerminalSquare } from "lucide-react";
import { useEffect } from "react";
import { api, type ApprovalRequest, type RunInfo, type ScreenGuardStatus } from "./lib/api";
import { useStore } from "./store";
import { AgentPage } from "./components/AgentPage";
import { ApprovalModal } from "./components/ApprovalModal";
import { CaptureShield } from "./components/CaptureShield";
import { CommandPalette } from "./components/CommandPalette";
import { Dashboard } from "./components/Dashboard";
import { ItemEditor } from "./components/ItemEditor";
import { LockScreen } from "./components/LockScreen";
import { ProjectEditor } from "./components/ProjectEditor";
import { ProjectView } from "./components/ProjectView";
import { RunsPanel } from "./components/RunsPanel";
import { SettingsPage } from "./components/SettingsPage";
import { Sidebar } from "./components/Sidebar";
import { ConfirmHost, Toasts } from "./components/ui";

function useBackendEvents() {
  useEffect(() => {
    const s = useStore.getState;
    const subs = [
      listen("vault-locked", () => s().setPhase("locked")),
      listen("vault-unlocked", () => s().refresh()),
      listen<RunInfo>("run-started", (e) =>
        useStore.setState((st) => ({ runs: [e.payload, ...st.runs.filter((r) => r.id !== e.payload.id)] }))
      ),
      listen<{ runId: string; chunk: string }>("run-output", (e) => s().appendRunOutput(e.payload.runId, e.payload.chunk)),
      listen<{ runId: string; exitCode: number | null }>("run-exit", (e) =>
        useStore.setState((st) => ({
          runs: st.runs.map((r) => (r.id === e.payload.runId ? { ...r, finishedAt: Date.now(), exitCode: e.payload.exitCode } : r)),
        }))
      ),
      listen<ApprovalRequest>("approval-request", (e) =>
        useStore.setState((st) => ({ approvals: [...st.approvals.filter((a) => a.id !== e.payload.id), e.payload] }))
      ),
      listen<string>("approval-closed", (e) =>
        useStore.setState((st) => ({ approvals: st.approvals.filter((a) => a.id !== e.payload) }))
      ),
      listen("checks-updated", () => {
        if (s().phase === "unlocked") s().refresh();
      }),
      listen("open-palette", () => {
        if (s().phase === "unlocked") s().setPaletteOpen(true);
      }),
      listen("active-project-changed", () => s().refresh()),
      listen("vault-changed", () => {
        if (s().phase === "unlocked") s().refresh();
      }),
      listen("sync-status", () => s().loadSync()),
      listen<ScreenGuardStatus>("screen-guard", (e) => s().setGuard(e.payload)),
    ];
    return () => {
      subs.forEach((p) => p.then((un) => un()));
    };
  }, []);
}

function useActivityAndKeys() {
  useEffect(() => {
    let last = 0;
    const activity = () => {
      const now = Date.now();
      if (now - last > 20_000 && useStore.getState().phase === "unlocked") {
        last = now;
        api.touch().catch(() => {});
      }
    };
    const keys = (e: KeyboardEvent) => {
      activity();
      const st = useStore.getState();
      if (st.phase !== "unlocked") return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        st.setPaletteOpen(!st.paletteOpen);
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "j") {
        e.preventDefault();
        st.setRunsOpen(!st.runsOpen);
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "l") {
        e.preventDefault();
        api.vaultLock().then(() => st.setPhase("locked"));
      }
    };
    window.addEventListener("mousemove", activity, { passive: true });
    window.addEventListener("mousedown", activity, { passive: true });
    // Windows only sends key-up for Print Screen.
    const printScreen = (e: KeyboardEvent) => {
      if (e.key === "PrintScreen") useStore.getState().guardKeyPressed();
    };
    window.addEventListener("keydown", keys);
    window.addEventListener("keyup", printScreen);
    return () => {
      window.removeEventListener("mousemove", activity);
      window.removeEventListener("mousedown", activity);
      window.removeEventListener("keydown", keys);
      window.removeEventListener("keyup", printScreen);
    };
  }, []);
}

function StatusBar() {
  const runs = useStore((s) => s.runs);
  const runsOpen = useStore((s) => s.runsOpen);
  const setRunsOpen = useStore((s) => s.setRunsOpen);
  const settings = useStore((s) => s.settings);
  const projects = useStore((s) => s.projects);
  const setView = useStore((s) => s.setView);
  const sync = useStore((s) => s.sync);
  const running = runs.filter((r) => r.finishedAt == null).length;
  const active = projects.find((p) => p.id === settings?.activeProjectId);
  const syncOn = sync && sync.provider !== "none";
  const syncProblem = sync && (sync.lastError || sync.needsPassword);
  return (
    <div className="flex h-7 shrink-0 items-center gap-4 border-t border-line bg-panel px-3 text-[11.5px] text-faint">
      <button className="flex items-center gap-1.5 hover:text-fg" onClick={() => setRunsOpen(!runsOpen)}>
        {running > 0 ? <Loader2 size={12} className="animate-spin text-sky-400" /> : <TerminalSquare size={12} />}
        Output {running > 0 ? `· ${running} đang chạy` : runs.length ? `· ${runs.length}` : ""}
        <span className="text-faint/70">Ctrl+J</span>
      </button>
      {active && (
        <button className="flex items-center gap-1 hover:text-fg" onClick={() => setView({ kind: "project", id: active.id })}>
          <Star size={11} className="fill-amber-400 text-amber-400" /> agent → {active.name}
        </button>
      )}
      {syncOn && (
        <button
          className={`flex items-center gap-1.5 hover:text-fg ${syncProblem ? "text-amber-300" : ""}`}
          onClick={() => setView({ kind: "settings" })}
          title={sync.lastError ?? (sync.needsPassword ? "Cần mật khẩu của bản đồng bộ" : "Đồng bộ mã hóa")}
        >
          {sync.syncing ? (
            <Loader2 size={12} className="animate-spin text-sky-400" />
          ) : syncProblem ? (
            <CloudAlert size={12} />
          ) : (
            <Cloud size={12} />
          )}
          {sync.syncing
            ? "Đang đồng bộ…"
            : sync.needsPassword
              ? "Đồng bộ cần mật khẩu"
              : sync.lastError
                ? "Lỗi đồng bộ"
                : sync.lastSyncAt
                  ? `Đã đồng bộ ${new Date(sync.lastSyncAt).toLocaleTimeString("vi-VN", { hour: "2-digit", minute: "2-digit" })}`
                  : "Chưa đồng bộ"}
        </button>
      )}
      {sync && sync.provider === "none" && (
        <button className="flex items-center gap-1.5 hover:text-fg" onClick={() => setView({ kind: "settings" })}>
          <CloudOff size={12} /> Chưa bật đồng bộ
        </button>
      )}
      <span className="ml-auto">Ctrl+K tìm nhanh · Ctrl+L khóa</span>
    </div>
  );
}

export default function App() {
  const phase = useStore((s) => s.phase);
  const view = useStore((s) => s.view);
  const editingItem = useStore((s) => s.editingItem);
  const editingProject = useStore((s) => s.editingProject);
  const boot = useStore((s) => s.boot);

  useBackendEvents();
  useActivityAndKeys();
  useEffect(() => {
    boot();
  }, [boot]);

  if (phase === "loading")
    return (
      <div className="flex h-full items-center justify-center text-faint">
        <Loader2 className="animate-spin" />
      </div>
    );
  if (phase === "setup" || phase === "locked")
    return (
      <>
        <LockScreen mode={phase} />
        <Toasts />
      </>
    );

  return (
    <div className="flex h-full">
      <Sidebar />
      <div className="flex min-w-0 flex-1 flex-col">
        <main className="min-h-0 flex-1">
          {view.kind === "dashboard" && <Dashboard />}
          {view.kind === "project" && <ProjectView key={view.id} id={view.id} tab={view.tab} />}
          {view.kind === "agent" && <AgentPage />}
          {view.kind === "settings" && <SettingsPage />}
        </main>
        <RunsPanel />
        <StatusBar />
      </div>
      {editingItem && <ItemEditor key={editingItem.item?.id ?? `new-${editingItem.kind}-${editingItem.section}`} />}
      {editingProject && <ProjectEditor key={editingProject === "new" ? "new" : editingProject.id} />}
      <CommandPalette />
      <ApprovalModal />
      <ConfirmHost />
      <Toasts />
      <CaptureShield />
    </div>
  );
}
