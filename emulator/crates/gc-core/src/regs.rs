//! SM8521 on-chip register addresses (zero page 0x10-0x7F) and their names.

pub const IE0: u16 = 0x10;
pub const IE1: u16 = 0x11;
pub const IR0: u16 = 0x12;
pub const IR1: u16 = 0x13;
pub const P0: u16 = 0x14;
pub const P1: u16 = 0x15;
pub const P2: u16 = 0x16;
pub const P3: u16 = 0x17;
pub const SYS: u16 = 0x19;
pub const CKC: u16 = 0x1A;
pub const SPH: u16 = 0x1C;
pub const SPL: u16 = 0x1D;
pub const PS0: u16 = 0x1E;
pub const PS1: u16 = 0x1F;
pub const P0C: u16 = 0x20;
pub const P1C: u16 = 0x21;
pub const P2C: u16 = 0x22;
pub const P3C: u16 = 0x23;
pub const MMU0: u16 = 0x24;
pub const MMU1: u16 = 0x25;
pub const MMU2: u16 = 0x26;
pub const MMU3: u16 = 0x27;
pub const MMU4: u16 = 0x28;
pub const URTT: u16 = 0x2B;
pub const URTR: u16 = 0x2C;
pub const URTS: u16 = 0x2D;
pub const URTC: u16 = 0x2E;
pub const LCDC: u16 = 0x30;
pub const LCH: u16 = 0x31;
pub const LCV: u16 = 0x32;
pub const DMC: u16 = 0x34;
pub const DMX1: u16 = 0x35;
pub const DMY1: u16 = 0x36;
pub const DMDX: u16 = 0x37;
pub const DMDY: u16 = 0x38;
pub const DMX2: u16 = 0x39;
pub const DMY2: u16 = 0x3A;
pub const DMPL: u16 = 0x3B;
pub const DMBR: u16 = 0x3C;
pub const DMVP: u16 = 0x3D;
pub const SGC: u16 = 0x40;
pub const SG0L: u16 = 0x42;
pub const SG1L: u16 = 0x44;
pub const SG0TH: u16 = 0x46;
pub const SG0TL: u16 = 0x47;
pub const SG1TH: u16 = 0x48;
pub const SG1TL: u16 = 0x49;
pub const SG2L: u16 = 0x4A;
pub const SG2TH: u16 = 0x4C;
pub const SG2TL: u16 = 0x4D;
pub const SGDA: u16 = 0x4E;
pub const TM0C: u16 = 0x50;
pub const TM0D: u16 = 0x51;
pub const TM1C: u16 = 0x52;
pub const TM1D: u16 = 0x53;
pub const CLKT: u16 = 0x54;
pub const WDT: u16 = 0x5E;
pub const WDTC: u16 = 0x5F;
pub const SG0W0: u16 = 0x60;
pub const SG1W0: u16 = 0x70;

/// Returns the symbolic name of an on-chip register, if any.
pub fn name(addr: u16) -> Option<&'static str> {
    const NAMES: [&str; 0x70] = [
        // 0x10
        "IE0", "IE1", "IR0", "IR1", "P0", "P1", "P2", "P3", "", "SYS", "CKC", "", "SPH", "SPL",
        "PS0", "PS1", // 0x20
        "P0C", "P1C", "P2C", "P3C", "MMU0", "MMU1", "MMU2", "MMU3", "MMU4", "", "", "URTT", "URTR",
        "URTS", "URTC", "", // 0x30
        "LCDC", "LCH", "LCV", "", "DMC", "DMX1", "DMY1", "DMDX", "DMDY", "DMX2", "DMY2", "DMPL",
        "DMBR", "DMVP", "", "", // 0x40
        "SGC", "", "SG0L", "", "SG1L", "", "SG0TH", "SG0TL", "SG1TH", "SG1TL", "SG2L", "", "SG2TH",
        "SG2TL", "SGDA", "", // 0x50
        "TM0C", "TM0D", "TM1C", "TM1D", "CLKT", "", "", "", "", "", "", "", "", "", "WDT", "WDTC",
        // 0x60
        "SG0W0", "SG0W1", "SG0W2", "SG0W3", "SG0W4", "SG0W5", "SG0W6", "SG0W7", "SG0W8", "SG0W9",
        "SG0W10", "SG0W11", "SG0W12", "SG0W13", "SG0W14", "SG0W15", // 0x70
        "SG1W0", "SG1W1", "SG1W2", "SG1W3", "SG1W4", "SG1W5", "SG1W6", "SG1W7", "SG1W8", "SG1W9",
        "SG1W10", "SG1W11", "SG1W12", "SG1W13", "SG1W14", "SG1W15",
    ];
    if !(0x10..0x80).contains(&addr) {
        return None;
    }
    let n = NAMES[(addr - 0x10) as usize];
    (!n.is_empty()).then_some(n)
}
