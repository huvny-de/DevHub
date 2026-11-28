import { create } from "zustand";
import {
  api,
  errorMessage,
  isLockedError,
  type ApprovalRequest,
  type CheckResult,
  type Item,
  type Project,
  type RunInfo,
  type Settings,
  type SyncStatus,
} from "./lib/api";

export type View =
  | { kind: "dashboard" }
  | { kind: "project"; id: string; tab?: "resources" | "cloudflare" | "agent" }
  | { kind: "agent" }
  | { kind: "settings" };

export interface Toast {
  id: number;
  text: string;
  tone: "ok" | "err" | "info";
}

type Phase = "loading" | "setup" | "locked" | "unlocked";

interface State {
  phase: Phase;
  dataDir: string;
  projects: Project[];
  items: Item[];
  settings: Settings | null;
  checks: Record<string, CheckResult>;
  view: View;
  toasts: Toast[];
  runs: RunInfo[];
  runsOpen: boolean;
  focusRunId: string | null;
  approvals: ApprovalRequest[];
  paletteOpen: boolean;
  editingItem: { item: Item | null; projectId: string; kind?: string; section?: string } | null;
  editingProject: Project | null | "new";
  sync: SyncStatus | null;

  boot: () => Promise<void>;
  loadSync: () => Promise<void>;
  refresh: () => Promise<void>;
  setPhase: (p: Phase) => void;
  setView: (v: View) => void;
  toast: (text: string, tone?: Toast["tone"]) => void;
  dismissToast: (id: number) => void;
  fail: (e: unknown) => void;
  upsertProject: (p: Project) => void;
  removeProject: (id: string) => void;
  upsertItem: (i: Item) => void;
  removeItem: (id: string) => void;
  setSettings: (s: Settings) => void;
  setCheck: (c: CheckResult) => void;
  setRuns: (r: RunInfo[]) => void;
  setRunsOpen: (open: boolean, focus?: string | null) => void;
  appendRunOutput: (runId: string, chunk: string) => void;
  setApprovals: (a: ApprovalRequest[]) => void;
  setPaletteOpen: (o: boolean) => void;
  editItem: (projectId: string, item: Item | null, kind?: string, section?: string) => void;
  closeItemEditor: () => void;
  editProject: (p: Project | null | "new") => void;
}

let toastSeq = 1;

export const useStore = create<State>((set, get) => ({
  phase: "loading",
  dataDir: "",
  projects: [],
  items: [],
  settings: null,
  checks: {},
  view: { kind: "dashboard" },
  toasts: [],
  runs: [],
  runsOpen: false,
  focusRunId: null,
  approvals: [],
  paletteOpen: false,
  editingItem: null,
  editingProject: null,
  sync: null,

  loadSync: async () => {
    try {
      set({ sync: await api.syncStatus() });
    } catch {
      /* status is best-effort */
    }
  },

  boot: async () => {
    try {
      const st = await api.vaultStatus();
      set({ dataDir: st.dataDir });
      get().loadSync();
      if (!st.initialized) set({ phase: "setup" });
      else if (!st.unlocked) set({ phase: "locked" });
      else await get().refresh();
    } catch (e) {
      get().fail(e);
      set({ phase: "locked" });
    }
  },

  refresh: async () => {
    try {
      const snap = await api.snapshot();
      const checks: Record<string, CheckResult> = {};
      for (const c of snap.checks) checks[c.itemId] = c;
      set({ projects: snap.projects, items: snap.items, settings: snap.settings, checks, phase: "unlocked" });
      const [runs, approvals] = await Promise.all([api.listRuns(), api.listApprovals()]);
      set({ runs, approvals });
      get().loadSync();
    } catch (e) {
      if (isLockedError(e)) set({ phase: "locked" });
      else get().fail(e);
    }
  },

  setPhase: (phase) => {
    if (phase === "locked") {
      set({
        phase,
        projects: [],
        items: [],
        checks: {},
        settings: null,
        editingItem: null,
        editingProject: null,
        paletteOpen: false,
        approvals: [],
      });
    } else set({ phase });
  },
  setView: (view) => set({ view }),
  toast: (text, tone = "ok") => {
    const id = toastSeq++;
    set((s) => ({ toasts: [...s.toasts, { id, text, tone }] }));
    setTimeout(() => get().dismissToast(id), tone === "err" ? 6000 : 2600);
  },
  dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),
  fail: (e) => {
    if (isLockedError(e)) {
      get().setPhase("locked");
      return;
    }
    get().toast(errorMessage(e), "err");
  },
  upsertProject: (p) =>
    set((s) => {
      const exists = s.projects.some((x) => x.id === p.id);
      return { projects: exists ? s.projects.map((x) => (x.id === p.id ? p : x)) : [...s.projects, p] };
    }),
  removeProject: (id) =>
    set((s) => ({
      projects: s.projects.filter((p) => p.id !== id),
      items: s.items
        .filter((i) => i.projectId !== id)
        .map((i) => ({ ...i, linkedProjectIds: i.linkedProjectIds.filter((x) => x !== id) })),
      view: s.view.kind === "project" && s.view.id === id ? { kind: "dashboard" } : s.view,
    })),
  upsertItem: (i) =>
    set((s) => {
      const exists = s.items.some((x) => x.id === i.id);
      return { items: exists ? s.items.map((x) => (x.id === i.id ? i : x)) : [...s.items, i] };
    }),
  removeItem: (id) => set((s) => ({ items: s.items.filter((i) => i.id !== id) })),
  setSettings: (settings) => set({ settings }),
  setCheck: (c) => set((s) => ({ checks: { ...s.checks, [c.itemId]: c } })),
  setRuns: (runs) => set({ runs }),
  setRunsOpen: (runsOpen, focus) => set((s) => ({ runsOpen, focusRunId: focus === undefined ? s.focusRunId : focus })),
  appendRunOutput: (runId, chunk) =>
    set((s) => ({
      runs: s.runs.map((r) => (r.id === runId ? { ...r, output: (r.output + chunk).slice(-400_000) } : r)),
    })),
  setApprovals: (approvals) => set({ approvals }),
  setPaletteOpen: (paletteOpen) => set({ paletteOpen }),
  editItem: (projectId, item, kind, section) => set({ editingItem: { projectId, item, kind, section } }),
  closeItemEditor: () => set({ editingItem: null }),
  editProject: (editingProject) => set({ editingProject }),
}));

export function projectItems(items: Item[], projectId: string): Item[] {
  return items.filter((i) => i.projectId === projectId || i.linkedProjectIds.includes(projectId));
}
