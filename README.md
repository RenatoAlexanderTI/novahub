# NOVA HUB

Un solo lugar para todos tus juegos en Windows, y una forma de volver a ellos sin perder el hilo.

NOVA HUB es una app de escritorio que junta tu biblioteca de Steam, Epic, Xbox, GOG y más en una sola vista, e intenta traer la idea de **Quick Resume** de Xbox al PC.

> **Estado:** en desarrollo activo. Algunas piezas están en fase de diseño o experimentales; abajo se indica cuáles.

<img width="1910" height="1079" alt="quick-resume" src="https://github.com/user-attachments/assets/9544b120-f1be-4457-bc72-6ffe716e5314" />
<img width="1919" height="1079" alt="biblioteca" src="https://github.com/user-attachments/assets/f6622e42-8aeb-4769-a88a-fae948eaa633" />

---

## Qué hace

### Biblioteca
Todos tus juegos en un solo lugar, sin importar dónde los compraste. Es independiente de Quick Resume a propósito: la biblioteca muestra lo que tienes, no lo que tienes en pausa.

- Importa juegos desde distintas tiendas (Steam, Epic, Xbox, GOG, entre otras)
- Portadas locales por defecto
- Servicio opcional de portadas usando tu propia API key

### Quick Resume
Una vista aparte con las sesiones que puedes retomar.

- **Juegos nativos:** suspensión del proceso en memoria. Es rápida, pero **se pierde al reiniciar el PC**. Máximo 1 sesión nativa a la vez.
- **Emuladores:** save states persistentes, que sobreviven a reinicios.
- Atajo para abrir el Switcher: `Ctrl + Alt + Space` (configurable)

**Ojo con las expectativas:** suspender un juego no es mágico. Libera CPU, pero no promete liberar VRAM, y la memoria comprometida sigue ocupada. La suspensión nativa es **experimental** y no hay fallback automático a otros métodos en juegos reales.

---

## Cómo está armado

| Pieza | Rol |
|---|---|
| **NOVA HUB** (app) | Interfaz y lógica principal |
| **NOVA Agent** | Proceso separado, sin permisos de administrador, que controla las sesiones |
| **ProcessController** | Capa que encapsula la suspensión de procesos |

**Stack:** Rust · Tauri · React · TypeScript

---

## Instalación y desarrollo

Requisitos: Windows 10/11, [Rust](https://rustup.rs), [Node.js](https://nodejs.org) y las [dependencias de Tauri para Windows](https://tauri.app/start/prerequisites/).

```bash
git clone https://github.com/RenatoAlexanderTI/novahub.git
cd novahub
npm install
npm run tauri dev
```

Para generar el instalador:

```bash
npm run tauri build
```

---

## Roadmap

- [x] Arquitectura y separación Biblioteca / Quick Resume
- [ ] Biblioteca unificada multi-tienda
- [x] NOVA Agent y control de procesos
- [x] Quick Resume para juegos nativos (experimental)
- [x] Save states para emuladores
- [x] Switcher con atajo global

---

## Autor

**Renato Torres** — Ingeniería Civil en Informática, Santiago de Chile.
[GitHub](https://github.com/RenatoAlexanderTI) · [Welp](https://welp-pi.vercel.app)

## Contribuir
 
NOVA HUB es de código abierto y toda ayuda es bienvenida: reportar bugs, proponer ideas, mejorar la documentación o mandar un PR.
 
1. Haz un fork del repo
2. Crea una rama (`git checkout -b feature/mi-cambio`)
3. Haz tus cambios y commitea
4. Abre un Pull Request explicando qué cambia y por qué
 
Si vas a tocar algo grande (por ejemplo, el control de procesos), abre primero un *issue* para conversarlo.
 
## Licencia
 
Distribuido bajo licencia [MIT](LICENSE).
