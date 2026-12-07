import { EyeOff } from "lucide-react";
import { useEffect, useRef } from "react";
import { activeDetections, PRINT_SCREEN_DETECTION, useStore } from "../store";
import { Button } from "./ui";

/**
 * Covers the whole app while a screenshot / recording / screen-share tool is
 * detected. The backend also keeps the window out of captures, so this is the
 * visible second layer. Opaque on purpose: a blur can stay readable.
 */
export function CaptureShield() {
  const guard = useStore((s) => s.guard);
  const guardKeyUntil = useStore((s) => s.guardKeyUntil);
  const revealed = useStore((s) => s.guardRevealed);
  const reveal = useStore((s) => s.revealGuarded);
  const setView = useStore((s) => s.setView);
  const showRef = useRef<HTMLButtonElement>(null);

  const detections = activeDetections({ guard, guardKeyUntil });
  const hidden = detections.some((d) => !revealed.includes(d));

  // Take focus so keys pressed now can't act on a dialog hidden underneath.
  useEffect(() => {
    if (hidden) showRef.current?.focus();
  }, [hidden]);

  if (!hidden) return null;
  const onlyKey = detections.length === 1 && detections[0] === PRINT_SCREEN_DETECTION;

  return (
    <div
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="capture-shield-title"
      className="fixed inset-0 z-[80] flex items-center justify-center bg-bg"
      onKeyDown={(e) => e.stopPropagation()}
    >
      <div className="animate-pop w-[460px] rounded-2xl border border-line bg-panel p-6 text-center shadow-2xl shadow-black/60">
        <div className="mx-auto mb-3 flex h-11 w-11 items-center justify-center rounded-xl bg-amber-500/15 text-amber-300">
          <EyeOff size={21} />
        </div>
        <div id="capture-shield-title" className="text-[16px] font-semibold">
          Đã ẩn nội dung
        </div>
        <p className="mt-2 text-[13px]">
          Phát hiện chụp / quay màn hình: <span className="font-medium text-amber-200">{detections.join(", ")}</span>
        </p>
        <p className="mt-2 text-[12.5px] leading-relaxed text-muted">
          Cửa sổ DevHub cũng được loại khỏi ảnh chụp, bản ghi và chia sẻ màn hình.{" "}
          {onlyKey ? "Nội dung tự hiện lại sau vài giây." : "Nội dung tự hiện lại khi công cụ này đóng."}
        </p>
        <div className="mt-5 flex justify-center gap-2">
          <Button
            variant="ghost"
            onClick={() => {
              reveal(detections);
              setView({ kind: "settings" });
            }}
          >
            Tắt trong Cài đặt
          </Button>
          <Button ref={showRef} variant="primary" onClick={() => reveal(detections)}>
            Hiện nội dung
          </Button>
        </div>
      </div>
    </div>
  );
}
