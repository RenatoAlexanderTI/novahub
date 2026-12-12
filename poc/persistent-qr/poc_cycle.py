"""POC aislada: Quick Resume persistente con RetroArch frente a suspensión nativa.

No forma parte de NOVA ni la modifica. Ciclo por iteración:

  RUNNING -> (muestra de suspensión nativa: SIGSTOP/SIGCONT, solo medición)
          -> CHECKPOINTING -> CHECKPOINT_VALIDATING -> TERMINATING_ORIGINAL
          -> CHECKPOINTED -> RESTORING -> RESTORE_VALIDATING -> RUNNING

Reglas que aplica:
- El proceso original solo se cierra si el checkpoint está validado (hash, tamaño,
  marca de la ROM y contador >= al anterior) y su copia en el almacén coincide.
- Cada checkpoint va a un directorio nuevo; el anterior no se toca si algo falla.
- La continuidad se comprueba con el contador de fotogramas que la ROM de prueba
  (gen_rom.py) guarda en su RAM, leído dentro del save state.

Uso (Linux, con RetroArch y el núcleo Nestopia instalados):
  python3 -I poc_cycle.py <retroarch> <nucleo.so> <rom.nes> <carpeta_salida> [ciclos]
Solo Linux: las métricas salen de /proc.
"""
import hashlib
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import time

PORT = 55355
MARK = b"NOVA"


def cmd(c, reply=False, timeout=0.5):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.settimeout(timeout)
    try:
        s.sendto(c.encode(), ("127.0.0.1", PORT))
        return s.recv(65535).decode(errors="replace").strip() if reply else None
    except OSError:
        return None
    finally:
        s.close()


def meminfo():
    out = {}
    with open("/proc/meminfo") as f:
        for line in f:
            k, v = line.split(":", 1)
            out[k] = int(v.split()[0]) * 1024
    return {"mem_available": out["MemAvailable"], "committed_as": out["Committed_AS"]}


def proc_status(pid):
    vals = {}
    try:
        with open(f"/proc/{pid}/status") as f:
            for line in f:
                k, v = line.split(":", 1)
                if k in ("VmRSS", "VmData", "VmStk", "RssAnon", "State"):
                    vals[k] = v.strip()
    except FileNotFoundError:
        return None
    kb = lambda k: int(vals[k].split()[0]) * 1024 if k in vals else 0
    return {"rss": kb("VmRSS"), "rss_anon": kb("RssAnon"), "private_commit": kb("VmData") + kb("VmStk"),
            "state": vals.get("State", "")}


def cpu_ticks(pid):
    try:
        with open(f"/proc/{pid}/stat") as f:
            parts = f.read().rsplit(")", 1)[1].split()
        return int(parts[11]) + int(parts[12])
    except FileNotFoundError:
        return None


def cpu_percent(pid, secs=1.0):
    a = cpu_ticks(pid)
    time.sleep(secs)
    b = cpu_ticks(pid)
    if a is None or b is None:
        return None
    return round(100.0 * (b - a) / os.sysconf("SC_CLK_TCK") / secs, 1)


def sample(pid):
    s = {"system": meminfo(), "process": proc_status(pid) if pid else None}
    s["cpu_percent"] = cpu_percent(pid) if pid else 0.0
    return s


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def counter_in(path):
    d = open(path, "rb").read()
    i = d.find(MARK)
    if i < 0:
        return None
    return int.from_bytes(d[i + 4:i + 7], "little")


class Fail(Exception):
    pass


class Session:
    def __init__(self, ra, core, rom, out):
        self.ra, self.core, self.rom, self.out = ra, core, rom, out
        self.state_dir = os.path.join(out, "ra-states")
        self.store = os.path.join(out, "checkpoints")
        self.cfg = os.path.join(out, "poc.cfg")
        self.log = os.path.join(out, "retroarch.log")
        os.makedirs(self.state_dir, exist_ok=True)
        os.makedirs(self.store, exist_ok=True)
        with open(self.cfg, "w") as f:
            f.write("\n".join([
                'network_cmd_enable = "true"', f'network_cmd_port = "{PORT}"',
                f'savestate_directory = "{self.state_dir}"', 'state_slot = "0"',
                'savestate_file_compression = "false"', 'savestate_thumbnail_enable = "false"',
                'config_save_on_exit = "false"', 'log_to_file = "true"', 'log_verbosity = "true"',
                f'log_dir = "{out}"', 'log_to_file_timestamp = "false"', ""]))
        self.proc = None
        self.current = None  # manifiesto válido más reciente

    def ra_state_path(self):
        core_name = "Nestopia"
        base = os.path.splitext(os.path.basename(self.rom))[0]
        return os.path.join(self.state_dir, core_name, base + ".state")

    def log_text(self):
        try:
            return open(self.log, errors="replace").read()
        except FileNotFoundError:
            return ""

    def launch(self):
        t0 = time.monotonic()
        self.proc = subprocess.Popen([self.ra, "--appendconfig", self.cfg, "-L", self.core, self.rom],
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(120):
            r = cmd("GET_STATUS", reply=True)
            if r and "PLAYING" in r:
                return time.monotonic() - t0
            if self.proc.poll() is not None:
                raise Fail("RetroArch terminó al arrancar")
            time.sleep(0.1)
        raise Fail("RetroArch no confirmó PLAYING")

    def native_suspend_sample(self):
        pid = self.proc.pid
        os.kill(pid, signal.SIGSTOP)
        time.sleep(0.3)
        s = sample(pid)
        t0 = time.monotonic()
        os.kill(pid, signal.SIGCONT)
        for _ in range(100):
            if cmd("GET_STATUS", reply=True, timeout=0.1):
                break
        s["resume_ms"] = round((time.monotonic() - t0) * 1000, 1)
        return s

    def checkpoint(self, k, prev_counter):
        p = self.ra_state_path()
        old_mtime = os.path.getmtime(p) if os.path.exists(p) else None
        log_before = len(self.log_text())
        t0 = time.monotonic()
        cmd("SAVE_STATE")
        ok = False
        for _ in range(200):
            time.sleep(0.05)
            if os.path.exists(p) and os.path.getmtime(p) != old_mtime and "Saving state" in self.log_text()[log_before:]:
                s1 = os.path.getsize(p)
                time.sleep(0.1)
                if os.path.getsize(p) == s1 and s1 > 0:
                    ok = True
                    break
        save_ms = round((time.monotonic() - t0) * 1000, 1)
        if not ok:
            raise Fail("CHECKPOINTING: RetroArch no escribió el estado")
        # CHECKPOINT_VALIDATING
        c = counter_in(p)
        if c is None:
            raise Fail("CHECKPOINT_VALIDATING: no aparece la marca de la ROM en el estado")
        if prev_counter is not None and c < prev_counter:
            raise Fail(f"CHECKPOINT_VALIDATING: contador {c} < anterior {prev_counter}")
        h = sha256(p)
        dest_dir = os.path.join(self.store, f"cp-{k:03d}")
        tmp = dest_dir + ".tmp"
        shutil.rmtree(tmp, ignore_errors=True)
        os.makedirs(tmp)
        shutil.copy2(p, os.path.join(tmp, "state.bin"))
        if sha256(os.path.join(tmp, "state.bin")) != h:
            raise Fail("CHECKPOINT_VALIDATING: la copia no coincide")
        manifest = {
            "format_version": 1, "session_id": "poc-retroarch", "checkpoint": k,
            "emulator": "RetroArch", "emulator_version": (cmd("VERSION", reply=True) or "?").split()[-1],
            "core": os.path.basename(self.core), "game": os.path.basename(self.rom),
            "game_sha256": sha256(self.rom), "executable": self.ra,
            "state_file": "state.bin", "state_bytes": os.path.getsize(p), "state_sha256": h,
            "created_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"), "boot_id": open("/proc/sys/kernel/random/boot_id").read().strip(),
            "hardware": {"kernel": os.uname().release, "machine": os.uname().machine},
            "compatibility": "validated", "frame_counter": c,
        }
        with open(os.path.join(tmp, "manifest.json"), "w") as f:
            json.dump(manifest, f, indent=2)
        os.replace(tmp, dest_dir)
        self.current = (dest_dir, manifest)
        return save_ms, manifest

    def terminate(self):
        pid = self.proc.pid
        t0 = time.monotonic()
        cmd("QUIT")
        time.sleep(0.2)
        cmd("QUIT")  # RetroArch pide confirmar el cierre
        try:
            self.proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            raise Fail("TERMINATING_ORIGINAL: RetroArch no se cerró (el checkpoint sigue válido)")
        gone = not os.path.exists(f"/proc/{pid}")
        return round((time.monotonic() - t0) * 1000, 1), gone, pid

    def restore(self):
        d, m = self.current
        src = os.path.join(d, m["state_file"])
        if sha256(src) != m["state_sha256"]:
            raise Fail("RESTORING: el checkpoint no supera la comprobación de integridad")
        if sha256(self.rom) != m["game_sha256"]:
            raise Fail("RESTORING: el juego no es el del checkpoint")
        dst = self.ra_state_path()
        os.makedirs(os.path.dirname(dst), exist_ok=True)
        shutil.copy2(src, dst)
        t0 = time.monotonic()
        self.launch()
        log_before = len(self.log_text())
        cmd("LOAD_STATE")
        for _ in range(200):
            time.sleep(0.05)
            if "Loading state" in self.log_text()[log_before:]:
                return round((time.monotonic() - t0) * 1000, 1), self.proc.pid
        raise Fail("RESTORE_VALIDATING: RetroArch no confirmó la carga")


def main():
    ra, core, rom, out = sys.argv[1:5]
    cycles = int(sys.argv[5]) if len(sys.argv) > 5 else 5
    os.makedirs(out, exist_ok=True)
    s = Session(ra, core, rom, out)
    results = {"cycles": [], "errors": []}
    prev = None
    try:
        s.launch()
        time.sleep(2)
        for k in range(cycles):
            c = {"cycle": k}
            time.sleep(1)
            c["running"] = sample(s.proc.pid)
            c["native_suspended"] = s.native_suspend_sample()
            c["save_ms"], man = s.checkpoint(k, prev)
            c["state_bytes"], c["counter_saved"] = man["state_bytes"], man["frame_counter"]
            c["terminate_ms"], c["process_gone"], c["old_pid"] = s.terminate()
            time.sleep(1)
            c["after_terminate"] = sample(None)
            c["restore_ms"], c["new_pid"] = s.restore()
            time.sleep(1)
            # RESTORE_VALIDATING: el contador sigue desde el guardado
            p = s.ra_state_path()
            old = os.path.getmtime(p)
            cmd("SAVE_STATE")
            for _ in range(100):
                time.sleep(0.05)
                if os.path.getmtime(p) != old:
                    time.sleep(0.1)
                    break
            after = counter_in(p)
            c["counter_after_restore"] = after
            c["continues"] = after is not None and after >= man["frame_counter"]
            if not c["continues"]:
                raise Fail(f"RESTORE_VALIDATING: contador {after} < guardado {man['frame_counter']}")
            prev = after
            results["cycles"].append(c)
            print(f"ciclo {k}: guardado {c['save_ms']} ms, cierre {c['terminate_ms']} ms, "
                  f"restauración {c['restore_ms']} ms, contador {man['frame_counter']} -> {after}", flush=True)
        # control: un arranque en frío del mismo juego, sin cargar estado
        s.terminate()
        s.launch()
        time.sleep(1)
        p = s.ra_state_path()
        old = os.path.getmtime(p)
        cmd("SAVE_STATE")
        for _ in range(100):
            time.sleep(0.05)
            if os.path.getmtime(p) != old:
                time.sleep(0.1)
                break
        results["control_fresh_boot_counter"] = counter_in(p)
        s.terminate()
    except Fail as e:
        results["errors"].append(str(e))
        print("ERROR:", e, flush=True)
        if s.proc and s.proc.poll() is None:
            print("El proceso sigue abierto; no se cierra sin checkpoint válido.", flush=True)
    with open(os.path.join(out, "results.json"), "w") as f:
        json.dump(results, f, indent=2)
    print(json.dumps({"ok": not results["errors"], "cycles": len(results["cycles"])}))


if __name__ == "__main__":
    main()
