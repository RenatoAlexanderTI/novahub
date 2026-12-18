#!/usr/bin/env python3
"""PCSX2 simulado para las pruebas del motor (solo Linux).

Habla PINE por el mismo socket Unix que PCSX2 ($XDG_RUNTIME_DIR/pcsx2.sock[.<ranura>]), lee su
configuración portable (inis/PCSX2.ini junto al ejecutable) y guarda estados como PCSX2: responde
al encolar y escribe el ZIP después, por partes. Con `-statefile` arranca «en marcha» solo si el
archivo existe, es un ZIP completo y es de este juego; si no, la máquina virtual queda apagada
(como PCSX2 cuando no puede cargar el estado al arrancar). Anota lo que hace en fake.log.
"""
import os
import signal
import socket
import struct
import sys
import threading
import time

ROOT = os.path.dirname(os.path.abspath(__file__))
SERIAL, CRC = "SLUS-20312", "abcd1234"


def log(msg):
    with open(os.path.join(ROOT, "fake.log"), "a") as f:
        f.write(msg + "\n")


def ini():
    out, section = {}, ""
    with open(os.path.join(ROOT, "inis", "PCSX2.ini")) as f:
        for line in f:
            line = line.strip()
            if line.startswith("[") and line.endswith("]"):
                section = line[1:-1]
            elif "=" in line:
                k, v = line.split("=", 1)
                out[(section, k.strip())] = v.strip()
    return out


cfg = ini()
slot = int(cfg.get(("EmuCore", "PINESlot"), "28011"))
sstates = os.path.join(ROOT, cfg.get(("Folders", "Savestates"), "sstates"))
runtime = os.environ.get("XDG_RUNTIME_DIR") or "/tmp"
sock_path = os.path.join(runtime, "pcsx2.sock" + ("" if slot == 28011 else ".%d" % slot))

args = sys.argv[1:]
status = 0  # 0 en marcha, 1 en pausa, 2 apagada
if "-statefile" in args:
    path = args[args.index("-statefile") + 1]
    ok = False
    try:
        with open(path, "rb") as f:
            data = f.read()
        ok = b"PK\x05\x06" in data[-65557:] and CRC.lower() in os.path.basename(path).lower()
    except OSError:
        pass
    status = 0 if ok else 2
    log("statefile %s %s" % (path, "loaded" if ok else "failed"))
else:
    log("boot %s" % " ".join(args))


def pine_str(s):
    b = s.encode() + b"\0"
    return struct.pack("<I", len(b)) + b


def write_state(n):
    path = os.path.join(sstates, "%s (%s).%02d.p2s" % (SERIAL, CRC.upper(), n))
    with open(path, "wb") as f:
        f.write(b"PK\x03\x04")
        for _ in range(3):
            f.write(os.urandom(4096))
            f.flush()
            time.sleep(0.1)
        f.write(b"PK\x05\x06" + b"\0" * 18)
    log("saved slot %d" % n)


def handle(conn):
    head = conn.recv(4, socket.MSG_WAITALL)
    if len(head) < 4:
        return
    size = struct.unpack("<I", head)[0]
    body = conn.recv(size - 4, socket.MSG_WAITALL)
    op, running = body[0], status != 2
    if op == 0x08:
        data = pine_str("PCSX2 v2.2.0 (simulado)")
    elif op == 0x0F:
        data = struct.pack("<I", status)
    elif op == 0x0C and running:
        data = pine_str(SERIAL)
    elif op == 0x0D and running:
        data = pine_str(CRC)
    elif op == 0x09 and running and len(body) == 2:
        threading.Thread(target=write_state, args=(body[1],)).start()
        data = b""
    else:
        conn.sendall(struct.pack("<IB", 5, 0xFF))
        return
    conn.sendall(struct.pack("<IB", 5 + len(data), 0) + data)


def stop(*_):
    log("closed")
    try:
        os.unlink(sock_path)
    except OSError:
        pass
    os._exit(0)


signal.signal(signal.SIGTERM, stop)
try:
    os.unlink(sock_path)
except OSError:
    pass
server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
server.bind(sock_path)
server.listen(8)
while True:
    c, _ = server.accept()
    try:
        handle(c)
    finally:
        c.close()
