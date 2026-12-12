import { usePadStyle, type PadStyle } from "../../lib/padStyle";

/**
 * Glifo de un botón del mando (A, B, X, Y, LB, RB, View, Menu, LS, RS…). Forma propia de NOVA:
 * círculos para los botones frontales, cápsulas para gatillos, bumpers y sticks. Sin colores de
 * marca de consola. Con un mando de PlayStation, los frontales se dibujan como cruz, círculo,
 * cuadrado y triángulo (en SVG) y los demás con su nombre (L1, R1, Create, Options…).
 *
 * Alineación: el glifo es una caja flexible centrada cuyo texto se recorta a la altura de las
 * mayúsculas (`text-box: trim-both cap alphabetic`). Así el centro óptico de la letra coincide con
 * el centro del círculo y con el de la etiqueta de al lado, sin desplazamientos a mano.
 */
const ROUND = new Set(["A", "B", "X", "Y"]);

const PS_NAME: Record<string, string> = { LB: "L1", RB: "R1", LT: "L2", RT: "R2", View: "Create", Menu: "Options", LS: "L3", RS: "R3" };

function PsShape({ b }: { b: string }) {
  // Trazos geométricos propios, en currentColor, centrados en una caja de 10×10.
  const common = { fill: "none", stroke: "currentColor", strokeWidth: 1.6, strokeLinecap: "round" as const, strokeLinejoin: "round" as const };
  return (
    <svg className="glyph__shape" viewBox="0 0 10 10" aria-hidden>
      {b === "A" && <path d="M2.2 2.2 7.8 7.8M7.8 2.2 2.2 7.8" {...common} />}
      {b === "B" && <circle cx="5" cy="5" r="3.2" {...common} />}
      {b === "X" && <rect x="2" y="2" width="6" height="6" rx="0.6" {...common} />}
      {b === "Y" && <path d="M5 1.8 8.4 7.9H1.6Z" {...common} />}
    </svg>
  );
}

export function glyphLabel(b: string, style: PadStyle): string {
  if (style === "playstation") return ({ A: "Cruz", B: "Círculo", X: "Cuadrado", Y: "Triángulo" } as Record<string, string>)[b] ?? PS_NAME[b] ?? b;
  return b;
}

export function PadGlyph({ b, size = "md" }: { b: string; size?: "sm" | "md" | "lg" }) {
  const style = usePadStyle();
  const round = ROUND.has(b);
  const ps = style === "playstation";
  return (
    <kbd className={`glyph glyph--${size}${round ? " glyph--round" : ""}`} data-b={b.toLowerCase()} aria-label={glyphLabel(b, style)}>
      {ps && round ? <PsShape b={b} /> : <span className="glyph__t">{ps ? (PS_NAME[b] ?? b) : b}</span>}
    </kbd>
  );
}

/**
 * Indicación «glifo + acción» (A Jugar, B Volver…). Componente único para todas las barras de
 * ayuda: la alineación vive aquí y en `.padhint`, no en cada pantalla. Con `k` muestra la tecla
 * equivalente cuando se usa teclado o ratón.
 */
export function PadHint({ b, label, k, size = "sm" }: { b: string; label: React.ReactNode; k?: string; size?: "sm" | "md" }) {
  return (
    <span className="padhint">
      {k ? (
        <>
          <kbd className={`glyph glyph--${size} glyph--key only-kbd`}>
            <span className="glyph__t">{k}</span>
          </kbd>
          <span className="only-pad padhint__pad">
            <PadGlyph b={b} size={size} />
          </span>
        </>
      ) : (
        <PadGlyph b={b} size={size} />
      )}
      <span className="padhint__label">{label}</span>
    </span>
  );
}

/** Una combinación «LS + RS» como glifos. */
export function PadCombo({ label, size = "lg" }: { label: string; size?: "sm" | "md" | "lg" }) {
  const parts = label.split("+").map((p) => p.trim()).filter(Boolean);
  return (
    <span className="padcombo" aria-label={label}>
      {parts.map((p, i) => (
        <span key={p} className="padcombo__part">
          {i > 0 && <span className="padcombo__plus" aria-hidden>+</span>}
          <PadGlyph b={p} size={size} />
        </span>
      ))}
    </span>
  );
}
