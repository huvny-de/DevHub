import { Bot, ChevronDown, Copy, Loader2, Square, Trash2 } from "lucide-react";
import { useEffect, useRef } from "react";
import { api } from "../lib/api";
import { useStore } from "../store";
import { IconButton } from "./ui";

export function RunsPanel() {
  const runs = useStore((s) => s.runs);
  const open = useStore((s) => s.runsOpen);
  const focus = useStore((s) => s.focusRunId);
  const setOpen = useStore((s) => s.setRunsOpen);
  const setRuns = useStore((s) => s.setRuns);
  const projects = useStore((s) => s.projects);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const outRef = useRef<HTMLPreElement>(null);

  const current = runs.find((r) => r.id === focus) ?? runs[0];

  useEffect(() => {
    const el = outRef.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [current?.output, current?.id]);

  if (!open) return null;
  const pname = (id: string) => projects.find((p) => p.id === id)?.name ?? "";

  return (
    <div className="flex h-[300px] shrink-0 border-t border-line bg-panel">
      <div className="flex w-[260px] shrink-0 flex-col border-r border-line">
        <div className="flex h-9 items-center gap-1 border-b border-line px-3 text-[12px] font-medium text-muted">
          Lệnh đã chạy
          <IconButton
            title="Xóa các lệnh đã xong"
            className="ml-auto h-6 w-6"
            onClick={async () => {
              await api.clearRuns().catch(fail);
              setRuns(await api.listRuns());
            }}
          >
            <Trash2 size={13} />
          </IconButton>
          <IconButton title="Đóng" className="h-6 w-6" onClick={() => setOpen(false)}>
            <ChevronDown size={14} />
          </IconButton>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-1">
          {runs.length === 0 && <div className="p-4 text-[12px] text-faint">Chưa có lệnh nào.</div>}
          {runs.map((r) => (
            <button
              key={r.id}
              onClick={() => setOpen(true, r.id)}
              className={`flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-[12px] ${
                current?.id === r.id ? "bg-panel-2" : "hover:bg-panel-2/50"
              }`}
            >
              {r.finishedAt == null ? (
                <Loader2 size={12} className="shrink-0 animate-spin text-sky-400" />
              ) : (
                <span className={`h-2 w-2 shrink-0 rounded-full ${r.exitCode === 0 ? "bg-emerald-400" : "bg-red-400"}`} />
              )}
              {r.source === "agent" && <Bot size={12} className="shrink-0 text-accent" />}
              <span className="truncate">{r.title}</span>
              <span className="ml-auto shrink-0 text-[10.5px] text-faint">{pname(r.projectId)}</span>
            </button>
          ))}
        </div>
      </div>
      <div className="flex min-w-0 flex-1 flex-col">
        {current ? (
          <>
            <div className="flex h-9 items-center gap-2 border-b border-line px-3 text-[12px]">
              <span className="truncate font-mono text-muted" title={current.display}>
                $ {current.display.split("\n")[0]}
              </span>
              <span className="ml-auto shrink-0 text-faint">
                {current.finishedAt == null
                  ? "đang chạy…"
                  : `exit ${current.exitCode ?? "?"} · ${((current.finishedAt - current.startedAt) / 1000).toFixed(1)}s`}
              </span>
              <IconButton
                title="Copy output"
                className="h-6 w-6"
                onClick={async () => {
                  await api.copyText(current.output).catch(fail);
                  toast("Đã copy output");
                }}
              >
                <Copy size={13} />
              </IconButton>
              {current.finishedAt == null && (
                <IconButton title="Dừng" className="h-6 w-6 hover:text-red-300" onClick={() => api.killRun(current.id).catch(fail)}>
                  <Square size={12} />
                </IconButton>
              )}
            </div>
            <pre
              ref={outRef}
              className="selectable min-h-0 flex-1 overflow-auto whitespace-pre-wrap break-all bg-bg p-3 font-mono text-[12px] leading-relaxed text-zinc-300"
            >
              {current.output || (current.finishedAt == null ? "" : "(không có output)")}
            </pre>
          </>
        ) : (
          <div className="flex flex-1 items-center justify-center text-[12px] text-faint">Chọn một lệnh để xem output</div>
        )}
      </div>
    </div>
  );
}
