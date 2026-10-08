//! The Windows exe carries the app icon as a resource (#9).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

const RT_GROUP_ICON: u32 = 14;

fn u16_at(b: &[u8], o: usize) -> Option<u32> {
    let s = b.get(o..o.checked_add(2)?)?;
    Some(u32::from(u16::from_le_bytes([s[0], s[1]])))
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    let s = b.get(o..o.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn find_group_icon(pe: &[u8]) -> Option<bool> {
    if pe.get(..2)? != b"MZ" {
        return None;
    }
    let sig = u32_at(pe, 0x3C)? as usize;
    if pe.get(sig..sig.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let sections = u16_at(pe, sig + 6)? as usize;
    let opt_size = u16_at(pe, sig + 20)? as usize;
    let opt = sig + 24;
    let dirs = match u16_at(pe, opt)? {
        0x10B => opt + 96,
        0x20B => opt + 112,
        _ => return None,
    };
    // Data directory 2 is the resource table.
    let rva = u32_at(pe, dirs + 2 * 8)?;
    let size = u32_at(pe, dirs + 2 * 8 + 4)?;
    if rva == 0 || size == 0 {
        return None;
    }
    let table = opt.checked_add(opt_size)?;
    let mut offset = None;
    for i in 0..sections {
        let s = table.checked_add(i.checked_mul(40)?)?;
        let vsize = u32_at(pe, s + 8)?;
        let va = u32_at(pe, s + 12)?;
        let raw_size = u32_at(pe, s + 16)?;
        let raw = u32_at(pe, s + 20)?;
        let span = vsize.max(raw_size);
        if rva >= va && rva - va < span {
            offset = Some((rva - va).checked_add(raw)? as usize);
            break;
        }
    }
    let dir = offset?;
    let named = u16_at(pe, dir + 12)? as usize;
    let ids = u16_at(pe, dir + 14)? as usize;
    for i in 0..ids {
        let e = dir
            .checked_add(16)?
            .checked_add(named.checked_add(i)?.checked_mul(8)?)?;
        let name = u32_at(pe, e)?;
        if name & 0x8000_0000 == 0 && name == RT_GROUP_ICON {
            return Some(true);
        }
    }
    Some(false)
}

/// True when the PE image has an `RT_GROUP_ICON` resource. Never panics.
fn has_group_icon(pe: &[u8]) -> bool {
    find_group_icon(pe).unwrap_or(false)
}

fn minimal_pe(resource_id: u32) -> Vec<u8> {
    let mut b = vec![0u8; 0x600];
    b[..2].copy_from_slice(b"MZ");
    b[0x3C..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    b[0x40..0x44].copy_from_slice(b"PE\0\0");
    b[0x46..0x48].copy_from_slice(&1u16.to_le_bytes()); // sections
    b[0x54..0x56].copy_from_slice(&240u16.to_le_bytes()); // optional header size
    let opt = 0x58;
    b[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
    let dir2 = opt + 112 + 2 * 8;
    b[dir2..dir2 + 4].copy_from_slice(&0x1000u32.to_le_bytes());
    b[dir2 + 4..dir2 + 8].copy_from_slice(&0x100u32.to_le_bytes());
    let sec = opt + 240;
    b[sec..sec + 5].copy_from_slice(b".rsrc");
    b[sec + 8..sec + 12].copy_from_slice(&0x100u32.to_le_bytes()); // virtual size
    b[sec + 12..sec + 16].copy_from_slice(&0x1000u32.to_le_bytes()); // VA
    b[sec + 16..sec + 20].copy_from_slice(&0x200u32.to_le_bytes()); // raw size
    b[sec + 20..sec + 24].copy_from_slice(&0x400u32.to_le_bytes()); // raw offset
    b[0x400 + 14..0x400 + 16].copy_from_slice(&1u16.to_le_bytes()); // one id entry
    b[0x410..0x414].copy_from_slice(&resource_id.to_le_bytes());
    b
}

#[test]
fn a_minimal_pe_with_an_icon_group_is_recognised() {
    assert!(has_group_icon(&minimal_pe(14)));
    assert!(!has_group_icon(&minimal_pe(3)));
}

#[test]
fn garbage_is_not_an_exe() {
    assert!(!has_group_icon(&[]));
    assert!(!has_group_icon(b"MZ"));
    assert!(!has_group_icon(&[0xFF; 300]));
    let mut cut = minimal_pe(14);
    cut.truncate(0x405);
    assert!(!has_group_icon(&cut));
}

#[cfg(windows)]
#[test]
fn the_windows_exe_carries_the_app_icon() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_clipforge")).expect("read clipforge.exe");
    assert!(has_group_icon(&exe));
}
