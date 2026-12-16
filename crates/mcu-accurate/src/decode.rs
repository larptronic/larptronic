//! AVR instruction decoder (AVR Instruction Set Manual, AVRe+ as on the ATmega328P).
//! Flash is decoded once into [`Op`]s; 32-bit instructions carry their second word.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ptr {
    X = 26,
    Y = 28,
    Z = 30,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    /// `Ptr + q` (plain `LD`/`ST` is `Disp(0)`).
    Disp(u8),
    PostInc,
    PreDec,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Nop,
    Movw(u8, u8),
    Mul(u8, u8),
    Muls(u8, u8),
    Mulsu(u8, u8),
    Fmul(u8, u8),
    Fmuls(u8, u8),
    Fmulsu(u8, u8),
    Cpc(u8, u8),
    Sbc(u8, u8),
    Add(u8, u8),
    Cpse(u8, u8),
    Cp(u8, u8),
    Sub(u8, u8),
    Adc(u8, u8),
    And(u8, u8),
    Eor(u8, u8),
    Or(u8, u8),
    Mov(u8, u8),
    Cpi(u8, u8),
    Sbci(u8, u8),
    Subi(u8, u8),
    Ori(u8, u8),
    Andi(u8, u8),
    Ldi(u8, u8),
    Ld(u8, Ptr, Mode),
    St(Ptr, Mode, u8),
    Lds(u8, u16),
    Sts(u16, u8),
    Lpm(u8, bool),
    Pop(u8),
    Push(u8),
    Com(u8),
    Neg(u8),
    Swap(u8),
    Inc(u8),
    Asr(u8),
    Lsr(u8),
    Ror(u8),
    Dec(u8),
    Bset(u8),
    Bclr(u8),
    Ret,
    Reti,
    Sleep,
    Ijmp,
    Icall,
    Jmp(u32),
    Call(u32),
    Adiw(u8, u8),
    Sbiw(u8, u8),
    Cbi(u8, u8),
    Sbic(u8, u8),
    Sbi(u8, u8),
    Sbis(u8, u8),
    In(u8, u8),
    Out(u8, u8),
    Rjmp(i16),
    Rcall(i16),
    Brbs(u8, i8),
    Brbc(u8, i8),
    Bld(u8, u8),
    Bst(u8, u8),
    Sbrc(u8, u8),
    Sbrs(u8, u8),
    /// No ATmega328P instruction (ELPM, EIJMP, XMEGA-only, reserved encodings).
    Illegal(u16),
}

impl Op {
    pub fn words(self) -> u32 {
        match self {
            Op::Lds(..) | Op::Sts(..) | Op::Jmp(_) | Op::Call(_) => 2,
            _ => 1,
        }
    }
}

/// Decodes `w`; `next` is the following flash word (operand of 32-bit instructions).
pub fn decode(w: u16, next: u16) -> Op {
    let d5 = ((w >> 4) & 0x1f) as u8;
    let r5 = ((w & 0x0f) | ((w >> 5) & 0x10)) as u8;
    let d4 = 16 + ((w >> 4) & 0x0f) as u8;
    let k8 = ((w & 0x0f) | ((w >> 4) & 0xf0)) as u8;
    let io5 = ((w >> 3) & 0x1f) as u8;
    let b3 = (w & 7) as u8;
    match w >> 12 {
        0x0 => match (w >> 10) & 3 {
            0 => match w >> 8 {
                0x00 if w == 0 => Op::Nop,
                0x01 => Op::Movw(((w >> 4) & 0xf) as u8 * 2, (w & 0xf) as u8 * 2),
                0x02 => Op::Muls(d4, 16 + (w & 0xf) as u8),
                0x03 => {
                    let (d, r) = (16 + ((w >> 4) & 7) as u8, 16 + (w & 7) as u8);
                    match (w >> 7 & 1, w >> 3 & 1) {
                        (0, 0) => Op::Mulsu(d, r),
                        (0, _) => Op::Fmul(d, r),
                        (_, 0) => Op::Fmuls(d, r),
                        _ => Op::Fmulsu(d, r),
                    }
                }
                _ => Op::Illegal(w),
            },
            1 => Op::Cpc(d5, r5),
            2 => Op::Sbc(d5, r5),
            _ => Op::Add(d5, r5),
        },
        0x1 => match (w >> 10) & 3 {
            0 => Op::Cpse(d5, r5),
            1 => Op::Cp(d5, r5),
            2 => Op::Sub(d5, r5),
            _ => Op::Adc(d5, r5),
        },
        0x2 => match (w >> 10) & 3 {
            0 => Op::And(d5, r5),
            1 => Op::Eor(d5, r5),
            2 => Op::Or(d5, r5),
            _ => Op::Mov(d5, r5),
        },
        0x3 => Op::Cpi(d4, k8),
        0x4 => Op::Sbci(d4, k8),
        0x5 => Op::Subi(d4, k8),
        0x6 => Op::Ori(d4, k8),
        0x7 => Op::Andi(d4, k8),
        0x8 | 0xa => {
            let q = ((w & 7) | ((w >> 7) & 0x18) | ((w >> 8) & 0x20)) as u8;
            let p = if w & 8 != 0 { Ptr::Y } else { Ptr::Z };
            if w & 0x200 != 0 {
                Op::St(p, Mode::Disp(q), d5)
            } else {
                Op::Ld(d5, p, Mode::Disp(q))
            }
        }
        0x9 if w >> 10 == 0b10_0110 => match (w >> 8) & 3 {
            0 => Op::Cbi(io5, b3),
            1 => Op::Sbic(io5, b3),
            2 => Op::Sbi(io5, b3),
            _ => Op::Sbis(io5, b3),
        },
        0x9 => decode_9(w, next, d5),
        0xb => {
            let a = ((w & 0xf) | ((w >> 5) & 0x30)) as u8;
            if w & 0x800 != 0 {
                Op::Out(a, d5)
            } else {
                Op::In(d5, a)
            }
        }
        0xc => Op::Rjmp(((w << 4) as i16) >> 4),
        0xd => Op::Rcall(((w << 4) as i16) >> 4),
        0xe => Op::Ldi(d4, k8),
        _ => match (w >> 9) & 7 {
            0 | 1 => Op::Brbs(b3, sext7(w)),
            2 | 3 => Op::Brbc(b3, sext7(w)),
            _ if w & 8 != 0 => Op::Illegal(w),
            4 => Op::Bld(d5, b3),
            5 => Op::Bst(d5, b3),
            6 => Op::Sbrc(d5, b3),
            _ => Op::Sbrs(d5, b3),
        },
    }
}

fn sext7(w: u16) -> i8 {
    ((((w >> 3) & 0x7f) as u8) << 1) as i8 >> 1
}

fn decode_9(w: u16, next: u16, d: u8) -> Op {
    match (w >> 9) & 7 {
        0 => match w & 0xf {
            0x0 => Op::Lds(d, next),
            0x1 => Op::Ld(d, Ptr::Z, Mode::PostInc),
            0x2 => Op::Ld(d, Ptr::Z, Mode::PreDec),
            0x4 => Op::Lpm(d, false),
            0x5 => Op::Lpm(d, true),
            0x9 => Op::Ld(d, Ptr::Y, Mode::PostInc),
            0xa => Op::Ld(d, Ptr::Y, Mode::PreDec),
            0xc => Op::Ld(d, Ptr::X, Mode::Disp(0)),
            0xd => Op::Ld(d, Ptr::X, Mode::PostInc),
            0xe => Op::Ld(d, Ptr::X, Mode::PreDec),
            0xf => Op::Pop(d),
            _ => Op::Illegal(w),
        },
        1 => match w & 0xf {
            0x0 => Op::Sts(next, d),
            0x1 => Op::St(Ptr::Z, Mode::PostInc, d),
            0x2 => Op::St(Ptr::Z, Mode::PreDec, d),
            0x9 => Op::St(Ptr::Y, Mode::PostInc, d),
            0xa => Op::St(Ptr::Y, Mode::PreDec, d),
            0xc => Op::St(Ptr::X, Mode::Disp(0), d),
            0xd => Op::St(Ptr::X, Mode::PostInc, d),
            0xe => Op::St(Ptr::X, Mode::PreDec, d),
            0xf => Op::Push(d),
            _ => Op::Illegal(w),
        },
        2 => match w & 0xf {
            0x0 => Op::Com(d),
            0x1 => Op::Neg(d),
            0x2 => Op::Swap(d),
            0x3 => Op::Inc(d),
            0x5 => Op::Asr(d),
            0x6 => Op::Lsr(d),
            0x7 => Op::Ror(d),
            0xa => Op::Dec(d),
            0xc | 0xd => Op::Jmp(((((w >> 3) & 0x3e) | (w & 1)) as u32) << 16 | next as u32),
            0xe | 0xf => Op::Call(((((w >> 3) & 0x3e) | (w & 1)) as u32) << 16 | next as u32),
            0x8 => match w {
                0x9508 => Op::Ret,
                0x9518 => Op::Reti,
                0x9588 => Op::Sleep,
                0x9598 | 0x95a8 | 0x95e8 => Op::Nop, // BREAK, WDR, SPM: no debugger, watchdog or self-programming
                0x95c8 => Op::Lpm(0, false),
                _ if w & 0xff8f == 0x9408 => Op::Bset(((w >> 4) & 7) as u8),
                _ if w & 0xff8f == 0x9488 => Op::Bclr(((w >> 4) & 7) as u8),
                _ => Op::Illegal(w),
            },
            0x9 => match w {
                0x9409 => Op::Ijmp,
                0x9509 => Op::Icall,
                _ => Op::Illegal(w),
            },
            _ => Op::Illegal(w),
        },
        3 => {
            let (k, p) = (
                (((w >> 2) & 0x30) | (w & 0xf)) as u8,
                24 + ((w >> 4) & 3) as u8 * 2,
            );
            if w & 0x100 != 0 {
                Op::Sbiw(p, k)
            } else {
                Op::Adiw(p, k)
            }
        }
        4 | 5 => unreachable!("SBI/CBI/SBIC/SBIS are decoded by the caller"),
        _ => {
            let r = ((w & 0x0f) | ((w >> 5) & 0x10)) as u8;
            Op::Mul(d, r)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_reference_encodings() {
        assert_eq!(decode(0x0000, 0), Op::Nop);
        assert_eq!(decode(0x0c01, 0), Op::Add(0, 1));
        assert_eq!(decode(0x0f01, 0), Op::Add(16, 17));
        assert_eq!(decode(0xe0a0, 0), Op::Ldi(26, 0));
        assert_eq!(decode(0x940c, 0x0034), Op::Jmp(0x34));
        assert_eq!(decode(0x940e, 0x1234), Op::Call(0x1234));
        assert_eq!(decode(0x9a25, 0), Op::Sbi(4, 5));
        assert_eq!(decode(0x9b4a, 0), Op::Sbis(9, 2));
        assert_eq!(decode(0xb98a, 0), Op::Out(0x0a, 24));
        assert_eq!(decode(0xb189, 0), Op::In(24, 0x09));
        assert_eq!(decode(0xcfff, 0), Op::Rjmp(-1));
        assert_eq!(decode(0xf7f1, 0), Op::Brbc(1, -2)); // brne .-4
        assert_eq!(decode(0xf011, 0), Op::Brbs(1, 2));
        assert_eq!(decode(0x9701, 0), Op::Sbiw(24, 1));
        assert_eq!(decode(0x9611, 0), Op::Adiw(26, 1));
        assert_eq!(decode(0x8189, 0), Op::Ld(24, Ptr::Y, Mode::Disp(1)));
        assert_eq!(decode(0xa38f, 0), Op::St(Ptr::Y, Mode::Disp(0x27), 24));
        assert_eq!(decode(0x91ed, 0), Op::Ld(30, Ptr::X, Mode::PostInc));
        assert_eq!(decode(0x920f, 0), Op::Push(0));
        assert_eq!(decode(0x900f, 0), Op::Pop(0));
        assert_eq!(decode(0x9478, 0), Op::Bset(7)); // sei
        assert_eq!(decode(0x94f8, 0), Op::Bclr(7)); // cli
        assert_eq!(decode(0x9f12, 0), Op::Mul(17, 18));
        assert_eq!(decode(0x0390, 0), Op::Fmuls(17, 16));
        assert_eq!(decode(0x0398, 0), Op::Fmulsu(17, 16));
        assert_eq!(decode(0x0101, 0), Op::Movw(0, 2));
        assert_eq!(decode(0x95c8, 0), Op::Lpm(0, false));
        assert_eq!(decode(0x9005, 0), Op::Lpm(0, true));
        assert_eq!(decode(0xfd87, 0), Op::Sbrc(24, 7));
        assert_eq!(decode(0x9200, 0x0100), Op::Sts(0x100, 0));
        assert_eq!(decode(0x95d8, 0), Op::Illegal(0x95d8)); // ELPM: not on the ATmega328P
    }
}
