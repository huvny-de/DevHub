import { X } from "lucide-react";
import { useEffect, useRef, useState, type ComponentProps, type ReactNode } from "react";
import { useStore } from "../store";

type Variant = "primary" | "ghost" | "subtle" | "danger";

export function Button({
  variant = "subtle",
  size = "md",
  className = "",
  children,
  ...rest
}: ComponentProps<"button"> & { variant?: Variant; size?: "sm" | "md" }) {
  const base =
    "inline-flex items-center justify-center gap-1.5 rounded-lg font-medium transition-colors disabled:opacity-40 disabled:pointer-events-none whitespace-nowrap";
  const sizes = { sm: "h-7 px-2 text-[12.5px]", md: "h-8 px-3 text-[13px]" };
  const variants: Record<Variant, string> = {
    primary: "bg-accent-2 hover:bg-accent text-white",
    subtle: "bg-panel-2 hover:bg-line text-fg border border-line",
    ghost: "hover:bg-panel-2 text-muted hover:text-fg",
    danger: "bg-red-500/10 hover:bg-red-500/20 text-red-300 border border-red-500/30",
  };
  return (
    <button className={`${base} ${sizes[size]} ${variants[variant]} ${className}`} {...rest}>
      {children}
    </button>
  );
}

export function IconButton({
  title,
  onClick,
  children,
  className = "",
  disabled,
}: {
  title: string;
  onClick: (e: React.MouseEvent) => void;
  children: ReactNode;
  className?: string;
  disabled?: boolean;
}) {
  return (
    <button
      title={title}
      aria-label={title}
      disabled={disabled}
      onClick={(e) => {
        e.stopPropagation();
        onClick(e);
      }}
      className={`inline-flex h-7 w-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-line hover:text-fg disabled:opacity-30 ${className}`}
    >
      {children}
    </button>
  );
}

export function Modal({
  title,
  onClose,
  children,
  footer,
  width = "max-w-xl",
}: {
  title: ReactNode;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
  width?: string;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div className="fixed inset-0 z-40 flex items-start justify-center bg-black/60 p-6 pt-[7vh] backdrop-blur-[2px]" onMouseDown={onClose}>
      <div
        className={`animate-pop flex max-h-[86vh] w-full ${width} flex-col overflow-hidden rounded-xl border border-line bg-panel shadow-2xl shadow-black/50`}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="flex items-center justify-between border-b border-line px-4 py-3">
          <div className="text-[14px] font-semibold">{title}</div>
          <IconButton title="Đóng" onClick={onClose}>
            <X size={16} />
          </IconButton>
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto p-4">{children}</div>
        {footer && <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-3">{footer}</div>}
      </div>
    </div>
  );
}

export function Label({ children, hint }: { children: ReactNode; hint?: ReactNode }) {
  return (
    <div className="mb-1 flex items-baseline justify-between gap-2">
      <span className="text-[12px] font-medium text-muted">{children}</span>
      {hint && <span className="text-[11px] text-faint">{hint}</span>}
    </div>
  );
}

export function Toggle({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label?: ReactNode }) {
  return (
    <label className="inline-flex cursor-pointer items-center gap-2 text-[13px]">
      <span
        role="switch"
        aria-checked={checked}
        tabIndex={0}
        onKeyDown={(e) => (e.key === " " || e.key === "Enter") && onChange(!checked)}
        onClick={() => onChange(!checked)}
        className={`relative h-[18px] w-8 rounded-full transition-colors ${checked ? "bg-accent-2" : "bg-line-2"}`}
      >
        <span
          className={`absolute top-[2px] h-[14px] w-[14px] rounded-full bg-white transition-transform ${checked ? "translate-x-[16px]" : "translate-x-[2px]"}`}
        />
      </span>
      {label}
    </label>
  );
}

export function Toasts() {
  const toasts = useStore((s) => s.toasts);
  const dismiss = useStore((s) => s.dismissToast);
  return (
    <div className="pointer-events-none fixed bottom-4 left-1/2 z-[60] flex -translate-x-1/2 flex-col items-center gap-2">
      {toasts.map((t) => (
        <div
          key={t.id}
          onClick={() => dismiss(t.id)}
          className={`animate-pop pointer-events-auto max-w-[560px] cursor-pointer rounded-lg border px-3.5 py-2 text-[13px] shadow-xl shadow-black/40 ${
            t.tone === "err"
              ? "border-red-500/40 bg-[#2a1215] text-red-200"
              : t.tone === "info"
                ? "border-line-2 bg-panel-2 text-fg"
                : "border-emerald-500/30 bg-[#0f2219] text-emerald-200"
          }`}
        >
          {t.text}
        </div>
      ))}
    </div>
  );
}

let confirmResolver: ((v: boolean) => void) | null = null;
let setConfirmState: ((s: { text: string; danger: boolean } | null) => void) | null = null;

/** Promise-based confirm dialog. */
export function confirmDialog(text: string, danger = true): Promise<boolean> {
  return new Promise((resolve) => {
    confirmResolver = resolve;
    setConfirmState?.({ text, danger });
  });
}

export function ConfirmHost() {
  const [state, setState] = useState<{ text: string; danger: boolean } | null>(null);
  const okRef = useRef<HTMLButtonElement>(null);
  setConfirmState = setState;
  useEffect(() => {
    if (state) okRef.current?.focus();
  }, [state]);
  if (!state) return null;
  const done = (v: boolean) => {
    setState(null);
    confirmResolver?.(v);
    confirmResolver = null;
  };
  return (
    <Modal
      title="Xác nhận"
      onClose={() => done(false)}
      width="max-w-md"
      footer={
        <>
          <Button variant="ghost" onClick={() => done(false)}>
            Hủy
          </Button>
          <Button ref={okRef} variant={state.danger ? "danger" : "primary"} onClick={() => done(true)}>
            Đồng ý
          </Button>
        </>
      }
    >
      <p className="whitespace-pre-wrap text-[13.5px] leading-relaxed">{state.text}</p>
    </Modal>
  );
}

export function Empty({ icon, title, children }: { icon: ReactNode; title: string; children?: ReactNode }) {
  return (
    <div className="flex flex-col items-center justify-center gap-2 py-14 text-center">
      <div className="text-faint">{icon}</div>
      <div className="text-[14px] font-medium">{title}</div>
      {children && <div className="max-w-md text-[12.5px] text-muted">{children}</div>}
    </div>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <kbd className="rounded border border-line-2 bg-panel-2 px-1.5 py-[1px] font-mono text-[10.5px] text-muted">{children}</kbd>
  );
}

export function formatDate(ms: number | null | undefined): string {
  if (!ms) return "—";
  return new Date(ms).toLocaleDateString("vi-VN", { day: "2-digit", month: "2-digit", year: "numeric" });
}

export function daysUntil(ms: number): number {
  return Math.floor((ms - Date.now()) / 86_400_000);
}

export function relTime(ms: number): string {
  const d = Date.now() - ms;
  if (d < 60_000) return "vừa xong";
  if (d < 3_600_000) return `${Math.floor(d / 60_000)} phút trước`;
  if (d < 86_400_000) return `${Math.floor(d / 3_600_000)} giờ trước`;
  return `${Math.floor(d / 86_400_000)} ngày trước`;
}
