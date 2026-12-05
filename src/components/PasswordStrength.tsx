import { useEffect, useState } from "react";
import { api, type PasswordCheck } from "../lib/api";

const LABELS = ["Rất yếu", "Yếu", "Tạm", "Tốt", "Mạnh"];
const COLORS = ["bg-red-500", "bg-red-500", "bg-amber-500", "bg-emerald-500", "bg-emerald-400"];

/** Live strength of a candidate master password (scored by zxcvbn in the backend). */
export function usePasswordCheck(password: string): PasswordCheck | null {
  const [check, setCheck] = useState<PasswordCheck | null>(null);
  useEffect(() => {
    if (!password) {
      setCheck(null);
      return;
    }
    let stale = false;
    const t = setTimeout(() => {
      api
        .passwordCheck(password)
        .then((c) => !stale && setCheck(c))
        .catch(() => !stale && setCheck(null));
    }, 120);
    return () => {
      stale = true;
      clearTimeout(t);
    };
  }, [password]);
  return password ? check : null;
}

export function PasswordMeter({ check, className = "" }: { check: PasswordCheck | null; className?: string }) {
  const score = check?.score ?? 0;
  return (
    <div className={className}>
      <div className="flex items-center gap-2">
        <div className="flex flex-1 gap-1">
          {[0, 1, 2, 3].map((i) => (
            <div key={i} className={`h-1 flex-1 rounded-full ${check && i < Math.max(1, score) ? COLORS[score] : "bg-line"}`} />
          ))}
        </div>
        <span className="w-14 text-right text-[11px] text-muted">{check ? LABELS[score] : ""}</span>
      </div>
      {check && (
        <div className="mt-1 text-[11.5px] leading-relaxed">
          {check.crackTime && (
            <div className="text-faint">Ước tính thời gian bẻ offline: {check.crackTime}</div>
          )}
          {check.problems.map((p) => (
            <div key={p} className="text-amber-300">
              {p}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
