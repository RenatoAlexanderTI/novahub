// El anillo de foco de NOVA: una sola capa para toda la ventana.
//
// Ningún componente dibuja su propio foco. Esta capa sigue al elemento enfocado (`[data-nav]`) y
// toma su forma real: su rectángulo (con la elevación y la escala que ya tenga), su radio y el
// tipo de elemento (`data-nav-kind`), que en `styles/focus.css` decide la separación del anillo,
// el destello de las portadas y la etiqueta de los botones de solo icono. Ventajas frente a un
// contorno por componente:
//
// - Es idéntico en toda la app y no depende de estilos del navegador (outline, :focus-visible).
// - No lo recorta el contenedor del elemento (un carrusel con overflow), pero sí respeta el área
//   visible de la pantalla (no se pinta encima de la barra superior al desplazarse).
// - No ocupa espacio: no altera el layout ni desplaza a los vecinos.
//
// Se actualiza por ráfagas de requestAnimationFrame mientras algo se mueve (cambio de foco,
// desplazamiento, transiciones, cambio de tamaño) y se detiene cuando el elemento está quieto.
// Solo escribe propiedades personalizadas; el movimiento es `transform` y `opacity`.

import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";

import { motionAllowed } from "../lib/prefs";
import { scrollParents } from "./engine";

const STABLE_FRAMES = 8;
const CLIP_ALLOWANCE = 14; // el halo puede asomar un poco fuera del área visible

export function FocusRing() {
  const outer = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const tip = useRef<HTMLSpanElement>(null);

  useEffect(() => {
    const ring = outer.current!;
    const inner = box.current!;
    const label = tip.current!;
    let target: HTMLElement | null = null;
    let raf = 0;
    let stable = 0;
    let prev = "";

    const pick = (): HTMLElement | null => {
      const a = document.activeElement as HTMLElement | null;
      return a && a !== document.body && a.matches("[data-nav]") ? a : null;
    };

    const shapeOf = (el: HTMLElement) => {
      const sel = el.dataset.navRing;
      if (!sel) return el;
      // «^.search»: el anillo rodea a un ancestro (un campo dentro de su cápsula).
      return (sel.startsWith("^") ? el.closest<HTMLElement>(sel.slice(1)) : el.querySelector<HTMLElement>(sel)) || el;
    };

    const update = () => {
      raf = 0;
      if (!target || !target.isConnected) {
        ring.dataset.on = "false";
        return;
      }
      const shape = shapeOf(target);
      const r = shape.getBoundingClientRect();
      const radius = parseFloat(getComputedStyle(shape).borderTopLeftRadius) || 0;
      // Área visible: intersección de los contenedores con desplazamiento del elemento.
      let top = 0;
      let left = 0;
      let bottom = innerHeight;
      let right = innerWidth;
      for (const sc of scrollParents(target)) {
        const c = sc.getBoundingClientRect();
        top = Math.max(top, c.top - CLIP_ALLOWANCE);
        left = Math.max(left, c.left - CLIP_ALLOWANCE);
        bottom = Math.min(bottom, c.bottom + CLIP_ALLOWANCE);
        right = Math.min(right, c.right + CLIP_ALLOWANCE);
      }
      const sig = `${r.left}|${r.top}|${r.width}|${r.height}|${radius}|${top}|${left}|${bottom}|${right}`;
      if (sig !== prev) {
        prev = sig;
        stable = 0;
        ring.style.setProperty("--x", String(r.left));
        ring.style.setProperty("--y", String(r.top));
        ring.style.setProperty("--w", String(r.width));
        ring.style.setProperty("--h", String(r.height));
        ring.style.setProperty("--r", String(radius));
        ring.style.clipPath = `inset(${Math.max(0, top)}px ${Math.max(0, innerWidth - right)}px ${Math.max(0, innerHeight - bottom)}px ${Math.max(0, left)}px)`;
      } else stable++;
      if (stable < STABLE_FRAMES) raf = requestAnimationFrame(update);
    };

    const burst = () => {
      stable = 0;
      if (!raf) raf = requestAnimationFrame(update);
    };

    const settle = () => {
      if (!motionAllowed()) return;
      inner.getAnimations().forEach((a) => a.cancel());
      inner.animate(
        [
          { opacity: 0.35, transform: "scale(1.06)" },
          { opacity: 1, transform: "scale(1)" },
        ],
        { duration: 220, easing: "cubic-bezier(0.16, 1, 0.3, 1)" },
      );
    };

    const attach = () => {
      const next = pick();
      if (next === target) return burst();
      target = next;
      if (!target) {
        ring.dataset.on = "false";
        return;
      }
      ring.dataset.on = "true";
      ring.dataset.kind = target.dataset.navKind ?? "button";
      // Etiqueta: solo para botones sin texto visible (icono) o con `tip` explícito.
      const text = target.dataset.navTip ?? (target.textContent?.trim() ? "" : target.getAttribute("aria-label") ?? "");
      label.textContent = text;
      ring.dataset.tip = text ? "true" : "false";
      prev = "";
      update();
      settle();
      burst();
    };

    const onFocusOut = () => requestAnimationFrame(attach);
    const onPress = () => {
      if (!target || !motionAllowed()) return;
      inner.animate([{ transform: "scale(0.97)" }, { transform: "scale(1)" }], { duration: 160, easing: "cubic-bezier(0.16, 1, 0.3, 1)" });
    };
    const onMotion = (e: Event) => {
      const t = e.target as Node | null;
      if (target && t && (t === target || (t as Node).contains?.(target) || target.contains(t))) burst();
    };
    const mo = new MutationObserver(burst); // modalidad de entrada (data-input) y cambios de tema
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-input", "data-density", "data-motion"] });
    const ro = new ResizeObserver(burst);
    ro.observe(document.documentElement);

    document.addEventListener("focusin", attach);
    document.addEventListener("focusout", onFocusOut);
    window.addEventListener("scroll", burst, { capture: true, passive: true });
    window.addEventListener("resize", burst);
    window.addEventListener("nova-press", onPress);
    window.addEventListener("pointerdown", onPress, true);
    document.addEventListener("transitionrun", onMotion, true);
    document.addEventListener("animationstart", onMotion, true);
    attach();
    return () => {
      cancelAnimationFrame(raf);
      mo.disconnect();
      ro.disconnect();
      document.removeEventListener("focusin", attach);
      document.removeEventListener("focusout", onFocusOut);
      window.removeEventListener("scroll", burst, { capture: true });
      window.removeEventListener("resize", burst);
      window.removeEventListener("nova-press", onPress);
      window.removeEventListener("pointerdown", onPress, true);
      document.removeEventListener("transitionrun", onMotion, true);
      document.removeEventListener("animationstart", onMotion, true);
    };
  }, []);

  // En <body>, fuera de cualquier contexto de apilamiento: siempre por encima de menús y modales.
  return createPortal(
    <div ref={outer} className="focus-ring" data-on="false" aria-hidden>
      <div className="focus-ring__frame">
        <div ref={box} className="focus-ring__box">
          <svg className="focus-ring__flare" viewBox="0 0 24 24" aria-hidden>
            <path d="M12 0C12.6 7.2 16.8 11.4 24 12C16.8 12.6 12.6 16.8 12 24C11.4 16.8 7.2 12.6 0 12C7.2 11.4 11.4 7.2 12 0Z" />
          </svg>
        </div>
        <span ref={tip} className="focus-ring__tip" />
      </div>
    </div>,
    document.body,
  );
}
