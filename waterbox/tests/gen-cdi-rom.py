#!/usr/bin/env python3
"""Generates a 100% original 512 KiB synthetic Motorola 68000 CD-i test ROM
and optional minimal Mode 2 CD-i .iso discs for OpenCDi's test scripts.

No Philips code or copyrighted data is used.

What the synthetic 68000 ROM does:
  - Copies MCD-212 ICA at Plane A RAM 0x000400 (sets backdrop color, STOP)
    and enables display + ICA via DCR1 (0x4FFFF2 = 0x8200).
  - Copies the 8 MK48T08 RTC bytes (0x323FF1..0x323FFF) to 0x000100..0x000107.
  - Copies 4 user NVRAM bytes (0x320001..0x320007) to 0x000108..0x00010B and
    writes marker bytes 0xC0, 0xDE, 0x5A, 0xA5 to NVRAM bytes 4..7.
  - Each frame (synchronized on CSR1R bit 7 display-active edge at 0x4FFFF1):
      * Increments frame counter at 0x000110 (u32 big-endian).
      * Polls Slave MCU channel 0 (0x310000); when a 4-byte pointer packet is
        available, stores it at 0x000114..0x000117 and increments the packet
        counter at 0x000118 (u32 big-endian).
      * Polls Slave MCU channel 3 (0x310006); when a 4-byte disc status packet
        is available, stores it at 0x00011C..0x00011F and increments the disc
        event counter at 0x000120 (u32 big-endian).
      * Updates the ICA backdrop color at 0x000400 from frame counter ^ button
        byte so video visibly changes every frame and reacts to input.

Usage:
  gen-cdi-rom.py --rom <out.rom> [--disc <out.iso> --label <LABEL>]
"""
import argparse
import struct
import sys


class M68kAsm:
    def __init__(self, base: int):
        self.base = base
        self.words: list[int] = []
        self.labels: dict[str, int] = {}
        self.fixups: list[tuple[int, str, int]] = []  # (word_index, label, pc_after_op_word)

    def pc(self) -> int:
        return self.base + len(self.words) * 2

    def label(self, name: str):
        self.labels[name] = self.pc()

    def w(self, *ws: int):
        for x in ws:
            self.words.append(x & 0xFFFF)

    def l(self, val: int):
        self.w((val >> 16) & 0xFFFF, val & 0xFFFF)

    def move_l_imm_abs(self, imm: int, addr: int):
        # MOVE.L #imm, (addr).L  -> opcode 0x23FC
        self.w(0x23FC)
        self.l(imm)
        self.l(addr)

    def move_w_imm_abs(self, imm: int, addr: int):
        # MOVE.W #imm, (addr).L -> opcode 0x33FC
        self.w(0x33FC, imm)
        self.l(addr)

    def move_b_imm_abs(self, imm: int, addr: int):
        # MOVE.B #imm, (addr).L -> opcode 0x13FC
        self.w(0x13FC, imm & 0xFF)
        self.l(addr)

    def move_b_abs_abs(self, src: int, dst: int):
        # MOVE.B (src).L, (dst).L -> opcode 0x13F9
        self.w(0x13F9)
        self.l(src)
        self.l(dst)

    def move_w_abs_dn(self, src: int, dn: int):
        # MOVE.W (src).L, Dn -> 0x3039 | (dn << 9)
        self.w(0x3039 | ((dn & 7) << 9))
        self.l(src)

    def move_b_abs_dn(self, src: int, dn: int):
        # MOVE.B (src).L, Dn -> 0x1039 | (dn << 9)
        self.w(0x1039 | ((dn & 7) << 9))
        self.l(src)

    def move_b_dn_abs(self, dn: int, dst: int):
        # MOVE.B Dn, (dst).L -> 0x13C0 | dn
        self.w(0x13C0 | (dn & 7))
        self.l(dst)

    def move_l_dn_abs(self, dn: int, dst: int):
        # MOVE.L Dn, (dst).L -> 0x23C0 | dn
        self.w(0x23C0 | (dn & 7))
        self.l(dst)

    def moveq(self, imm8: int, dn: int):
        # MOVEQ #imm8, Dn -> 0x7000 | (dn << 9) | (imm8 & 0xFF)
        self.w(0x7000 | ((dn & 7) << 9) | (imm8 & 0xFF))

    def addq_l(self, imm: int, dn: int):
        # ADDQ.L #imm, Dn -> 0x5080 | ((imm&7)<<9) | dn
        self.w(0x5080 | ((imm & 7) << 9) | (dn & 7))

    def addq_l_abs(self, imm: int, addr: int):
        # ADDQ.L #imm, (addr).L -> 0x50B9 | ((imm&7)<<9)
        self.w(0x50B9 | ((imm & 7) << 9))
        self.l(addr)

    def cmp_b_imm_dn(self, imm: int, dn: int):
        # CMPI.B #imm, Dn -> 0x0C00 | dn, imm
        self.w(0x0C00 | (dn & 7), imm & 0xFF)

    def btst_imm_dn(self, bit: int, dn: int):
        # BTST #bit, Dn -> 0x0800 | dn, bit
        self.w(0x0800 | (dn & 7), bit & 0xFF)

    def andi_l(self, imm: int, dn: int):
        # ANDI.L #imm, Dn -> 0x0280 | dn
        self.w(0x0280 | (dn & 7))
        self.l(imm)

    def ori_l(self, imm: int, dn: int):
        # ORI.L #imm, Dn -> 0x0080 | dn
        self.w(0x0080 | (dn & 7))
        self.l(imm)

    def eor_l(self, src_dn: int, dst_dn: int):
        # EOR.L Dsrc, Ddst -> 0xB180 | (src << 9) | dst
        self.w(0xB180 | ((src_dn & 7) << 9) | (dst_dn & 7))

    def move_l_dn_dn(self, src: int, dst: int):
        # MOVE.L Dsrc, Ddst -> 0x2000 | (dst << 9) | src
        self.w(0x2000 | ((dst & 7) << 9) | (src & 7))

    def bcc16(self, cond_op: int, target: str):
        # 16-bit displacement branch (cond_op e.g. 0x6700 BEQ, 0x6600 BNE, 0x6000 BRA)
        self.w(cond_op)
        disp_pc = self.pc()
        self.fixups.append((len(self.words), target, disp_pc))
        self.w(0x0000)

    def beq(self, target: str):
        self.bcc16(0x6700, target)

    def bne(self, target: str):
        self.bcc16(0x6600, target)

    def bra(self, target: str):
        self.bcc16(0x6000, target)

    def rte(self):
        self.w(0x4E73)

    def finish(self) -> bytes:
        for idx, name, disp_pc in self.fixups:
            if name not in self.labels:
                raise KeyError(f"undefined label {name}")
            delta = self.labels[name] - disp_pc
            if not (-32768 <= delta <= 32767):
                raise ValueError(f"branch out of range: {delta}")
            self.words[idx] = delta & 0xFFFF
        return b"".join(struct.pack(">H", x) for x in self.words)


def build_rom() -> bytes:
    rom = bytearray(512 * 1024)
    # Vector table at ROM 0x000000 (0..7 copied into Plane A RAM on reset)
    struct.pack_into(">II", rom, 0, 0x0007F000, 0x00400100)
    for vec in range(2, 64):
        struct.pack_into(">I", rom, vec * 4, 0x004000F0)
    # Tiny RTE handler at 0x004000F0 (offset 0x00F0)
    struct.pack_into(">H", rom, 0x00F0, 0x4E73)

    a = M68kAsm(0x00400100)

    # Mask interrupts (SR = 0x2700) so we poll deterministically
    a.w(0x46FC, 0x2700)  # MOVE #0x2700, SR

    # Initialize MCD-212 ICA at Plane A RAM 0x000400: backdrop bright blue (9), STOP
    a.move_l_imm_abs(0xD8000009, 0x00000400)
    a.move_l_imm_abs(0x00000000, 0x00000404)
    # Enable Display + ICA on Path 0: DCR1 (0x4FFFF2) = 0x8200
    a.move_w_imm_abs(0x8200, 0x004FFFF2)

    # Copy 8 MK48T08 RTC bytes (0x323FF0..0x323FFE, even addresses on D15..D8) -> 0x000100..0x000107
    for k in range(8):
        a.move_b_abs_abs(0x00323FF0 + k * 2, 0x00000100 + k)

    # Copy 4 user NVRAM bytes (0x320000..0x320006, even addresses) -> 0x000108..0x00010B
    for k in range(4):
        a.move_b_abs_abs(0x00320000 + k * 2, 0x00000108 + k)

    # Write marker bytes 0xC0, 0xDE, 0x5A, 0xA5 into NVRAM bytes 4..7 (even addresses 0x320008..0x32000E)
    for k, val in enumerate((0xC0, 0xDE, 0x5A, 0xA5)):
        a.move_b_imm_abs(val, 0x00320008 + k * 2)

    # Zero status counters in Plane A RAM
    a.move_l_imm_abs(0, 0x00000110)  # frame count
    a.move_l_imm_abs(0, 0x00000114)  # last pointer packet (b0..b3)
    a.move_l_imm_abs(0, 0x00000118)  # pointer packet count
    a.move_l_imm_abs(0, 0x0000011C)  # last disc packet (c0..c3)
    a.move_l_imm_abs(0, 0x00000120)  # disc packet count
    a.moveq(0, 7)                    # D7 = frame counter
    a.moveq(0, 6)                    # D6 = last pointer b0 (buttons + X hi)

    a.label("frame_loop")
    # Wait for Display Active (CSR1R bit 7 == 1)
    a.label("wait_da_hi")
    a.move_b_abs_dn(0x004FFFF1, 0)
    a.btst_imm_dn(7, 0)
    a.beq("wait_da_hi")

    # Increment frame counter and store at 0x000110
    a.addq_l(1, 7)
    a.move_l_dn_abs(7, 0x00000110)

    # Poll Slave channel 0 (pointer/gamepad): read word from 0x310000
    a.move_w_abs_dn(0x00310000, 0)
    a.cmp_b_imm_dn(0xFF, 0)
    a.beq("no_ptr_pkt")
    a.move_b_dn_abs(0, 0x00000114)
    a.move_l_dn_dn(0, 6)
    a.move_w_abs_dn(0x00310000, 1)
    a.move_b_dn_abs(1, 0x00000115)
    a.move_w_abs_dn(0x00310000, 1)
    a.move_b_dn_abs(1, 0x00000116)
    a.move_w_abs_dn(0x00310000, 1)
    a.move_b_dn_abs(1, 0x00000117)
    a.addq_l_abs(1, 0x00000118)
    a.label("no_ptr_pkt")

    # Poll Slave channel 3 (disc status): read word from 0x310006
    a.move_w_abs_dn(0x00310006, 0)
    a.cmp_b_imm_dn(0xFF, 0)
    a.beq("no_disc_pkt")
    a.move_b_dn_abs(0, 0x0000011C)
    a.move_w_abs_dn(0x00310006, 1)
    a.move_b_dn_abs(1, 0x0000011D)
    a.move_w_abs_dn(0x00310006, 1)
    a.move_b_dn_abs(1, 0x0000011E)
    a.move_w_abs_dn(0x00310006, 1)
    a.move_b_dn_abs(1, 0x0000011F)
    a.addq_l_abs(1, 0x00000120)
    a.label("no_disc_pkt")

    # Update backdrop color: 0xD8000008 | ((D7 ^ D6) & 7)
    a.move_l_dn_dn(7, 2)
    a.eor_l(6, 2)
    a.andi_l(7, 2)
    a.ori_l(0xD8000008, 2)
    a.move_l_dn_abs(2, 0x00000400)

    # Wait for VBLANK (CSR1R bit 7 == 0)
    a.label("wait_da_lo")
    a.move_b_abs_dn(0x004FFFF1, 0)
    a.btst_imm_dn(7, 0)
    a.bne("wait_da_lo")
    a.bra("frame_loop")

    code = a.finish()
    rom[0x0100:0x0100 + len(code)] = code
    return bytes(rom)


def build_minimal_cdi_iso(label: str) -> bytes:
    """Builds a minimal 32-sector (64 KiB) 2048-byte/sector CD-i ISO with a
    valid Primary Volume Descriptor ('\\x01CD-I ') at LBA 16."""
    sectors = bytearray(32 * 2048)
    pvd = 16 * 2048
    sectors[pvd:pvd + 6] = b"\x01CD-I "
    sectors[pvd + 6] = 1
    lbl = label.encode("ascii", "replace")[:32].ljust(32, b" ")
    sectors[pvd + 40:pvd + 72] = lbl
    # Volume space size (32 sectors, both-endian)
    struct.pack_into("<I", sectors, pvd + 80, 32)
    struct.pack_into(">I", sectors, pvd + 84, 32)
    # Terminator descriptor at LBA 17
    term = 17 * 2048
    sectors[term:term + 6] = b"\xffCD-I "
    sectors[term + 6] = 1
    return bytes(sectors)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rom", help="Output path for 512 KiB synthetic CD-i test ROM")
    ap.add_argument("--disc", help="Output path for synthetic minimal CD-i ISO disc")
    ap.add_argument("--label", default="CHIMERA_TEST_DISC", help="Volume label for --disc")
    args = ap.parse_args()
    if not args.rom and not args.disc:
        ap.error("specify --rom and/or --disc")
    if args.rom:
        data = build_rom()
        with open(args.rom, "wb") as f:
            f.write(data)
    if args.disc:
        iso = build_minimal_cdi_iso(args.label)
        with open(args.disc, "wb") as f:
            f.write(iso)


if __name__ == "__main__":
    main()
