"""Genera una ROM de NES propia y mínima (mapper 0) para la POC.

No contiene software de terceros. Al arrancar escribe la marca "NOVA" en la RAM
($0200-$0203) y un contador de 24 bits ($0204-$0206) que la interrupción NMI
incrementa en cada fotograma. Leyendo ese contador dentro de un save state se puede
comprobar que una sesión restaurada continúa desde el mismo punto.
"""
import sys

ORG = 0xC000
code = bytearray()
def emit(*b): code.extend(b)

# reset
emit(0x78, 0xD8, 0xA2, 0xFF, 0x9A)                 # SEI; CLD; LDX #$FF; TXS
for i, ch in enumerate(b"NOVA"):
    emit(0xA9, ch, 0x8D, i, 0x02)                   # LDA #c; STA $020i
emit(0xA9, 0x00)                                    # LDA #0
for a in (4, 5, 6):
    emit(0x8D, a, 0x02)                             # STA $0204..$0206
emit(0xA9, 0x80, 0x8D, 0x00, 0x20)                  # LDA #$80; STA $2000 (NMI on)
loop = ORG + len(code)
emit(0x4C, loop & 0xFF, loop >> 8)                  # JMP loop
# nmi
nmi = ORG + len(code)
emit(0xEE, 0x04, 0x02)                              # INC $0204
emit(0xD0, 0x08)                                    # BNE done (+8)
emit(0xEE, 0x05, 0x02)                              # INC $0205
emit(0xD0, 0x03)                                    # BNE done (+3)
emit(0xEE, 0x06, 0x02)                              # INC $0206
emit(0x40)                                          # done: RTI
irq = ORG + len(code) - 1                           # reuse RTI

prg = bytearray(16384)
prg[: len(code)] = code
for off, v in ((0x3FFA, nmi), (0x3FFC, ORG), (0x3FFE, irq)):
    prg[off] = v & 0xFF
    prg[off + 1] = v >> 8
header = b"NES\x1a" + bytes([1, 1, 0, 0]) + bytes(8)
open(sys.argv[1], "wb").write(header + prg + bytes(8192))
