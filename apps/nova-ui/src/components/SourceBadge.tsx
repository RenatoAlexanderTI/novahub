import { SOURCE_META } from "../lib/format";
import type { SourceKind } from "../lib/types";

export function SourceBadge({ source, size = "sm" }: { source: SourceKind; size?: "sm" | "md" }) {
  const meta = SOURCE_META[source];
  return (
    <span className={`source source--${size}`} style={{ "--hue": meta.hue } as React.CSSProperties}>
      <span className="source__dot" aria-hidden />
      {meta.label}
    </span>
  );
}
