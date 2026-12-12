"""NOVA Sound — genera los efectos de sonido originales de NOVA HUB.

Todo se sintetiza aquí (senos, FM, ruido filtrado y una reverberación sencilla): no hay
muestras de terceros ni sonidos descargados. Identidad: «planetario» — timbres de cristal y
campana, ataques suaves, colas aireadas y un estéreo moderado. Nada estridente: los agudos se
recortan por encima de ~9 kHz y los volúmenes de navegación son muy bajos.

Uso (desde la raíz del repositorio):
    python3 scripts/sound/make_nova_sounds.py
Escribe WAV PCM 16 bits, 44,1 kHz, estéreo en apps/nova-ui/public/sounds/.
Requiere numpy y scipy. Es determinista (semilla fija).
"""

from pathlib import Path

import numpy as np
from scipy.io import wavfile
from scipy.signal import butter, sosfilt

SR = 44100
OUT = Path(__file__).resolve().parents[2] / "apps" / "nova-ui" / "public" / "sounds"
rng = np.random.default_rng(20261203)


def t(sec):
    return np.arange(int(SR * sec)) / SR


def env(n, attack=0.004, decay=0.1, curve=6.0):
    """Ataque lineal corto y caída exponencial."""
    x = np.arange(n) / SR
    a = np.clip(x / max(attack, 1e-4), 0, 1)
    d = np.exp(-curve * np.maximum(x - attack, 0) / max(decay, 1e-4))
    return a * d


def bell(freq, sec, decay=0.25, ratio=2.76, index=1.2, gain=1.0, attack=0.003):
    """Campana FM: portadora + moduladora inarmónica; el índice cae con el tiempo."""
    x = t(sec)
    e = env(len(x), attack, decay)
    mod = np.sin(2 * np.pi * freq * ratio * x) * index * e
    return gain * e * np.sin(2 * np.pi * freq * x + mod)


def glass(freq, sec, decay=0.2, gain=1.0, attack=0.002):
    """Tono de cristal: fundamental + parciales ligeramente inarmónicos."""
    x = t(sec)
    e = env(len(x), attack, decay)
    parts = [(1.0, 1.0), (2.0, 0.32), (3.01, 0.12), (4.2, 0.05)]
    y = sum(a * np.sin(2 * np.pi * freq * m * x) * np.exp(-m * 1.2 * x / max(decay, 1e-3)) for m, a in parts)
    return gain * e * y


def glide(f0, f1, sec, decay=0.2, gain=1.0, attack=0.004):
    x = t(sec)
    f = f0 * (f1 / f0) ** (x / sec)
    ph = 2 * np.pi * np.cumsum(f) / SR
    return gain * env(len(x), attack, decay) * (np.sin(ph) + 0.18 * np.sin(2 * ph))


def noise(sec, lo, hi, attack=0.01, decay=0.15, gain=1.0):
    n = rng.standard_normal(int(SR * sec))
    sos = butter(4, [lo, hi], btype="band", fs=SR, output="sos")
    return gain * env(len(n), attack, decay) * sosfilt(sos, n)


def sweep_noise(sec, f0, f1, q=6.0, gain=1.0, attack=0.04, decay=0.2):
    """Ruido con un filtro paso banda que se desplaza (un «aire» que sube o baja)."""
    n = rng.standard_normal(int(SR * sec))
    out = np.zeros_like(n)
    block = 512
    for i in range(0, len(n), block):
        frac = i / len(n)
        fc = f0 * (f1 / f0) ** frac
        bw = fc / q
        sos = butter(2, [max(fc - bw, 40), min(fc + bw, SR / 2 - 100)], btype="band", fs=SR, output="sos")
        out[i : i + block] = sosfilt(sos, n[max(0, i - 2048) : i + block])[-len(n[i : i + block]) :]
    return gain * env(len(n), attack, decay) * out


def add(*parts):
    """Suma señales de distinta duración (se rellenan con silencio)."""
    n = max(len(p) for p in parts)
    out = np.zeros(n)
    for p in parts:
        out[: len(p)] += p
    return out


def place(dst, src, at):
    i = int(at * SR)
    end = min(len(dst), i + len(src))
    dst[i:end] += src[: end - i]
    return dst


def reverb(mono, mix=0.18, room=0.6, width=0.012):
    """Reverberación de Schroeder (4 peines + 2 pasa-todo) con salida estéreo decorrelada."""
    def comb(x, d, g):
        y = np.copy(x)
        for i in range(d, len(x)):
            y[i] += g * y[i - d]
        return y

    def allpass(x, d, g):
        y = np.zeros_like(x)
        buf = np.zeros(d)
        for i in range(len(x)):
            b = buf[i % d]
            y[i] = -g * x[i] + b
            buf[i % d] = x[i] + g * b
        return y

    tail = int(SR * 0.6 * room)
    x = np.concatenate([mono, np.zeros(tail)])
    outs = []
    for offs in (0, int(SR * width)):
        w = sum(comb(x, d + offs, 0.72 * room + 0.1) for d in (1116, 1188, 1277, 1356)) / 4
        for d in (556, 441):
            w = allpass(w, d, 0.5)
        outs.append(w)
    dry = np.stack([x, x], axis=1)
    wet = np.stack(outs, axis=1)
    return dry * (1 - mix) + wet * mix


def finish(y, peak_db, name, mix=0.15, room=0.5, pan=0.0):
    """Recorta agudos, añade espacio, normaliza y escribe el WAV."""
    sos = butter(2, 9000, btype="low", fs=SR, output="sos")
    y = sosfilt(sos, y)
    hp = butter(2, 70, btype="high", fs=SR, output="sos")
    y = sosfilt(hp, y)
    st = reverb(y, mix=mix, room=room)
    if pan:
        st[:, 0] *= 1 - max(pan, 0)
        st[:, 1] *= 1 + min(pan, 0)
    # Fundido final para evitar clics y silencio sobrante.
    fade = int(SR * 0.02)
    st[-fade:] *= np.linspace(1, 0, fade)[:, None]
    energy = np.abs(st).max(axis=1)
    last = np.nonzero(energy > 10 ** (-70 / 20) * energy.max())[0]
    if len(last):
        st = st[: min(len(st), last[-1] + fade)]
        st[-fade:] *= np.linspace(1, 0, fade)[:, None]
    st = st / (np.abs(st).max() + 1e-9) * 10 ** (peak_db / 20)
    OUT.mkdir(parents=True, exist_ok=True)
    wavfile.write(OUT / f"{name}.wav", SR, (st * 32767).astype(np.int16))
    print(f"{name}.wav  {len(st) / SR * 1000:.0f} ms  pico {peak_db} dBFS")


def silence(sec):
    return np.zeros(int(SR * sec))


# ---------------------------------------------------------------- navegación (muy discreta)

# Movimiento: tres variantes ligeramente desafinadas para que no suene siempre igual.
for i, f in enumerate((2093.0, 2160.0, 2032.0)):
    y = add(glass(f, 0.06, decay=0.025, gain=0.9), noise(0.03, 5000, 8500, attack=0.001, decay=0.008, gain=0.08))
    finish(y, -20, f"nav-move-{i + 1}", mix=0.04, room=0.25)

# Cambio de tarjeta en una fila: algo más grave y redondo.
y = glass(1567.98, 0.09, decay=0.04, gain=1.0)
finish(y, -19, "nav-card", mix=0.05, room=0.3)

# Cambio de sección (LB/RB): un aire breve que cruza el estéreo y dos notas.
y = silence(0.32)
place(y, sweep_noise(0.26, 1800, 5200, gain=0.5, attack=0.03, decay=0.12), 0)
place(y, glass(1318.5, 0.18, decay=0.07, gain=0.55), 0.04)
place(y, glass(1975.5, 0.2, decay=0.08, gain=0.45), 0.09)
finish(y, -16, "nav-section", mix=0.2, room=0.5)

# Pestaña: doble toque ligero.
y = silence(0.16)
place(y, glass(1760, 0.07, decay=0.025, gain=0.8), 0)
place(y, glass(2349.3, 0.08, decay=0.03, gain=0.6), 0.05)
finish(y, -19, "nav-tab", mix=0.12, room=0.35)

# Seleccionar (A sobre una tarjeta): campana corta.
y = add(bell(880, 0.32, decay=0.12, ratio=2.0, index=0.9), 0.4 * glass(1760, 0.2, decay=0.06))
finish(y, -14, "select", mix=0.18, room=0.5)

# Confirmar: quinta ascendente, satisfactoria y redonda.
y = silence(0.55)
place(y, bell(880, 0.4, decay=0.14, ratio=2.0, index=0.8), 0)
place(y, bell(1318.5, 0.45, decay=0.2, ratio=2.0, index=0.7, gain=0.9), 0.07)
place(y, glass(2637, 0.3, decay=0.1, gain=0.25), 0.07)
finish(y, -12, "confirm", mix=0.22, room=0.6)

# Volver: descendente, más suave.
y = silence(0.3)
place(y, glass(1318.5, 0.18, decay=0.06, gain=0.7), 0)
place(y, glass(987.77, 0.22, decay=0.08, gain=0.6), 0.05)
finish(y, -19, "back", mix=0.15, room=0.4)

# Abrir menú: brillo que sube (arpegio rápido sobre aire).
y = silence(0.45)
place(y, sweep_noise(0.3, 2500, 7000, gain=0.25, attack=0.05, decay=0.15), 0)
for k, f in enumerate((1046.5, 1318.5, 1568.0, 2093.0)):
    place(y, glass(f, 0.22, decay=0.08, gain=0.5 - k * 0.06), k * 0.035)
finish(y, -16, "menu-open", mix=0.25, room=0.55)

# Cerrar menú: el mismo gesto, hacia abajo y más corto.
y = silence(0.35)
for k, f in enumerate((2093.0, 1568.0, 1046.5)):
    place(y, glass(f, 0.18, decay=0.06, gain=0.45), k * 0.03)
finish(y, -18, "menu-close", mix=0.2, room=0.45)

# Desplegar panel: una floración grave y suave.
y = add(glide(330, 440, 0.32, decay=0.16, gain=0.8, attack=0.03), 0.3 * glass(880, 0.3, decay=0.12, attack=0.02))
finish(y, -17, "panel", mix=0.25, room=0.55)

# ---------------------------------------------------------------- Quick Resume

# Inicio de la suspensión: una estrella que se atenúa (cristal que baja).
y = add(glide(1568, 784, 0.42, decay=0.22, gain=0.7, attack=0.01), sweep_noise(0.35, 5000, 1500, gain=0.18, attack=0.02, decay=0.18))
finish(y, -15, "qr-suspend", mix=0.25, room=0.6)

# Suspensión completada: acorde congelado, grave y tranquilo.
y = silence(0.9)
place(y, bell(392, 0.8, decay=0.4, ratio=3.01, index=0.5, gain=0.6), 0)
place(y, bell(587.33, 0.8, decay=0.38, ratio=3.01, index=0.4, gain=0.45), 0.02)
finish(y, -15, "qr-suspended", mix=0.3, room=0.7)

# Inicio de la reanudación: aliento que sube.
y = add(sweep_noise(0.32, 900, 4200, gain=0.6, attack=0.08, decay=0.14), glide(523.25, 784, 0.3, decay=0.16, gain=0.35, attack=0.05))
finish(y, -16, "qr-resume", mix=0.22, room=0.55)

# Juego recuperado (el sonido más cuidado): la «nova» — arpegio mayor que estalla en brillo.
y = silence(1.25)
notes = (1046.5, 1318.5, 1568.0, 2093.0)
for k, f in enumerate(notes):
    place(y, bell(f, 0.9, decay=0.42 - k * 0.05, ratio=2.0, index=0.6, gain=0.55), k * 0.055)
place(y, sweep_noise(0.7, 4000, 8000, gain=0.12, attack=0.12, decay=0.35), 0.15)
place(y, glass(4186, 0.5, decay=0.18, gain=0.12), 0.24)
finish(y, -11, "qr-resumed", mix=0.32, room=0.75)

# Error de recuperación: dos tonos graves en segunda menor, sin estridencias.
y = silence(0.45)
place(y, bell(311.13, 0.3, decay=0.12, ratio=1.0, index=0.3, gain=0.7), 0)
place(y, bell(293.66, 0.35, decay=0.15, ratio=1.0, index=0.3, gain=0.7), 0.12)
finish(y, -14, "qr-error", mix=0.15, room=0.4)

# Sesión cerrada: campana grave descendente.
y = add(glide(659.25, 440, 0.55, decay=0.28, gain=0.6, attack=0.006), 0.35 * bell(440, 0.55, decay=0.25, ratio=2.0, index=0.4))
finish(y, -16, "qr-closed", mix=0.25, room=0.6)

# Memoria insuficiente: aviso suave de dos pulsos.
y = silence(0.5)
for k in range(2):
    place(y, glass(659.25, 0.16, decay=0.06, gain=0.7), k * 0.17)
finish(y, -16, "qr-memory", mix=0.12, room=0.35)

# ---------------------------------------------------------------- inicio de NOVA

# «Ignición»: un grave que crece, y la estrella que se enciende (acorde abierto con brillo).
y = silence(2.0)
x = t(0.9)
swell = np.sin(2 * np.pi * 55 * x) * np.clip(x / 0.9, 0, 1) ** 2 * 0.5
place(y, swell, 0)
place(y, sweep_noise(0.95, 200, 3000, gain=0.25, attack=0.7, decay=0.2), 0)
chord = (440.0, 554.37, 659.25, 987.77, 1318.5)
for k, f in enumerate(chord):
    place(y, bell(f, 1.1, decay=0.55, ratio=2.0, index=0.5, gain=0.42, attack=0.008), 0.82 + k * 0.022)
place(y, sweep_noise(0.9, 3500, 8000, gain=0.1, attack=0.05, decay=0.4), 0.84)
finish(y, -10, "startup", mix=0.35, room=0.8)

# ---------------------------------------------------------------- transiciones (Console Experience 2.0)

# Entrar a un juego: la portada se expande — un aire que sube hacia una quinta abierta, sin cerrar
# (el «juego iniciado» la resuelve).
y = silence(1.0)
place(y, sweep_noise(0.7, 300, 5200, gain=0.42, attack=0.45, decay=0.22), 0)
x = t(0.6)
place(y, np.sin(2 * np.pi * 73.42 * x) * np.clip(x / 0.6, 0, 1) ** 1.5 * 0.35, 0)
place(y, glide(392.0, 587.33, 0.5, decay=0.3, gain=0.35, attack=0.25), 0.1)
place(y, bell(587.33, 0.5, decay=0.3, ratio=2.0, index=0.5, gain=0.4, attack=0.01), 0.52)
place(y, bell(880.0, 0.5, decay=0.28, ratio=2.0, index=0.4, gain=0.3, attack=0.01), 0.56)
finish(y, -12, "game-enter", mix=0.3, room=0.7)

# Juego iniciado: la resolución — tónica y octava, breve y cálida.
y = silence(0.9)
place(y, bell(783.99, 0.7, decay=0.32, ratio=2.0, index=0.55, gain=0.55), 0)
place(y, bell(1174.66, 0.7, decay=0.3, ratio=2.0, index=0.5, gain=0.42), 0.04)
place(y, bell(1567.98, 0.7, decay=0.26, ratio=2.0, index=0.45, gain=0.3), 0.08)
place(y, sweep_noise(0.5, 3000, 7500, gain=0.08, attack=0.06, decay=0.3), 0.06)
finish(y, -13, "game-start", mix=0.3, room=0.7)

# Abrir el Switcher: una cortina de luz que baja sobre el juego (barrido descendente + dos notas).
y = silence(0.5)
place(y, sweep_noise(0.32, 6500, 2200, gain=0.35, attack=0.04, decay=0.18), 0)
place(y, glass(1567.98, 0.25, decay=0.09, gain=0.42), 0.05)
place(y, glass(2349.32, 0.25, decay=0.1, gain=0.3), 0.1)
finish(y, -16, "sw-open", mix=0.24, room=0.55)

# Cerrar el Switcher: el gesto inverso, más corto.
y = silence(0.38)
place(y, sweep_noise(0.24, 2200, 6000, gain=0.28, attack=0.02, decay=0.12), 0)
place(y, glass(2349.32, 0.18, decay=0.06, gain=0.32), 0.0)
place(y, glass(1567.98, 0.2, decay=0.07, gain=0.36), 0.05)
finish(y, -18, "sw-close", mix=0.18, room=0.45)

# Cambiar de juego: deslizamiento lateral (paneo de izquierda a derecha) y llegada.
y = silence(0.7)
x = t(0.42)
sw = sweep_noise(0.42, 1200, 4800, gain=0.4, attack=0.12, decay=0.16)
place(y, sw, 0)
place(y, glide(659.25, 987.77, 0.36, decay=0.2, gain=0.32, attack=0.06), 0.04)
place(y, bell(1318.51, 0.45, decay=0.22, ratio=2.0, index=0.5, gain=0.38), 0.34)
finish(y, -14, "game-switch", mix=0.26, room=0.6, pan=0.15)

# Volver a Inicio: un descenso cálido que se posa en la tónica (la casa).
y = silence(0.85)
place(y, sweep_noise(0.4, 4800, 900, gain=0.22, attack=0.05, decay=0.22), 0)
place(y, glide(987.77, 659.25, 0.4, decay=0.22, gain=0.35, attack=0.02), 0.02)
place(y, bell(440.0, 0.6, decay=0.3, ratio=2.0, index=0.45, gain=0.5), 0.3)
place(y, bell(659.25, 0.6, decay=0.28, ratio=2.0, index=0.4, gain=0.32), 0.33)
finish(y, -14, "home-return", mix=0.3, room=0.65)

# Error de transición: dos pulsos graves apagados (no alarmantes).
y = silence(0.5)
place(y, bell(261.63, 0.3, decay=0.12, ratio=1.0, index=0.25, gain=0.7), 0)
place(y, bell(246.94, 0.36, decay=0.15, ratio=1.0, index=0.25, gain=0.7), 0.14)
place(y, noise(0.12, 200, 900, attack=0.005, decay=0.06, gain=0.08), 0)
finish(y, -15, "transition-error", mix=0.14, room=0.4)

(OUT / "PROVENANCE.md").write_text(
    "# NOVA Sound\n\n"
    "Efectos originales de NOVA HUB, sintetizados por `scripts/sound/make_nova_sounds.py` "
    "(senos, FM, ruido filtrado y reverberación de Schroeder). No contienen muestras de terceros. "
    "Para regenerarlos: `python3 scripts/sound/make_nova_sounds.py`.\n",
    encoding="utf-8",
)
