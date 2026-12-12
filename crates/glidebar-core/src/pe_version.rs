//! Pure-Rust Windows PE `VS_VERSION_INFO` parser.
//!
//! Reads `VS_FIXEDFILEINFO` (`FileVersion`) and `StringFileInfo` (`ProductName`,
//! `InternalName`) directly from a Windows PE executable without requiring OS
//! shell APIs, allowing full cross-platform unit testing of update verification.

use crate::distribution::SemVer;

/// Parsed identity and version metadata from a PE `RT_VERSION` resource.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeVersionInfo {
    pub file_version: SemVer,
    pub product_version: SemVer,
    pub product_name: Option<String>,
    pub internal_name: Option<String>,
}

const RT_VERSION: u32 = 16;
const VS_FFI_SIGNATURE: u32 = 0xFEEF_04BD;

#[derive(Clone, Copy)]
struct Section {
    virtual_address: u32,
    virtual_size: u32,
    raw_offset: u32,
    raw_size: u32,
}

impl Section {
    fn rva_to_offset(&self, rva: u32) -> Option<usize> {
        let span = self.virtual_size.max(self.raw_size);
        if rva >= self.virtual_address && rva < self.virtual_address.checked_add(span)? {
            let delta = rva - self.virtual_address;
            if delta < self.raw_size {
                return self.raw_offset.checked_add(delta).map(|v| v as usize);
            }
        }
        None
    }
}

fn read_u16(data: &[u8], off: usize) -> Option<u16> {
    let bytes: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
    Some(u16::from_le_bytes(bytes))
}

fn read_u32(data: &[u8], off: usize) -> Option<u32> {
    let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn rva_to_offset(sections: &[Section], rva: u32) -> Option<usize> {
    sections.iter().find_map(|s| s.rva_to_offset(rva))
}

/// Parses the `RT_VERSION` (`VS_VERSION_INFO`) resource of a Windows PE binary.
pub fn read_pe_version_info(pe: &[u8]) -> Result<PeVersionInfo, String> {
    if pe.len() < 64 || &pe[0..2] != b"MZ" {
        return Err("无效的 Windows 可执行文件。".to_string());
    }
    let pe_off = read_u32(pe, 0x3C).ok_or("无效的 PE 头偏移。")? as usize;
    if pe.get(pe_off..pe_off + 4) != Some(b"PE\0\0") {
        return Err("无效的 PE 签名。".to_string());
    }
    let coff_off = pe_off + 4;
    let num_sections = read_u16(pe, coff_off + 2).ok_or("无法读取 PE 节数。")? as usize;
    let opt_size = read_u16(pe, coff_off + 16).ok_or("无法读取 PE 可选头大小。")? as usize;
    let opt_off = coff_off + 20;
    let magic = read_u16(pe, opt_off).ok_or("无法读取 PE 格式标识。")?;

    let data_dir_off = match magic {
        0x10B => opt_off + 96,  // PE32
        0x20B => opt_off + 112, // PE32+
        _ => return Err("不支持的 PE 格式。".to_string()),
    };
    let num_rva_sizes = match magic {
        0x10B => read_u32(pe, opt_off + 92),
        0x20B => read_u32(pe, opt_off + 108),
        _ => None,
    }
    .ok_or("无法读取数据目录数量。")?;
    if num_rva_sizes <= 2 {
        return Err("程序缺少版本资源目录。".to_string());
    }

    // Resource table is DataDirectory[2]
    let rsrc_rva = read_u32(pe, data_dir_off + 2 * 8).ok_or("无法读取资源目录 RVA。")?;
    let rsrc_size = read_u32(pe, data_dir_off + 2 * 8 + 4).ok_or("无法读取资源目录大小。")?;
    if rsrc_rva == 0 || rsrc_size == 0 {
        return Err("程序缺少版本资源。".to_string());
    }

    let sec_table_off = opt_off
        .checked_add(opt_size)
        .ok_or("PE 节表偏移溢出。")?;
    let mut sections = Vec::with_capacity(num_sections.min(128));
    for i in 0..num_sections {
        let base = sec_table_off + i * 40;
        let virtual_size = read_u32(pe, base + 8).ok_or("PE 节表截断。")?;
        let virtual_address = read_u32(pe, base + 12).ok_or("PE 节表截断。")?;
        let raw_size = read_u32(pe, base + 16).ok_or("PE 节表截断。")?;
        let raw_offset = read_u32(pe, base + 20).ok_or("PE 节表截断。")?;
        sections.push(Section {
            virtual_address,
            virtual_size,
            raw_offset,
            raw_size,
        });
    }

    let rsrc_file_off =
        rva_to_offset(&sections, rsrc_rva).ok_or("无法定位资源节偏移。")?;
    let rsrc = pe
        .get(rsrc_file_off..rsrc_file_off.saturating_add(rsrc_size as usize).min(pe.len()))
        .ok_or("资源节超出文件范围。")?;

    // Level 1: find RT_VERSION (ID == 16)
    let type_dir = find_resource_dir_entry(rsrc, 0, Some(RT_VERSION))
        .ok_or("程序缺少 RT_VERSION 资源。")?;
    // Level 2: first resource name/ID entry
    let id_dir = find_resource_dir_entry(rsrc, type_dir, None)
        .ok_or("版本资源条目为空。")?;
    // Level 3: first language entry -> data entry
    let data_entry_off = find_resource_data_entry(rsrc, id_dir)
        .ok_or("版本资源数据条目为空。")?;

    let data_rva = read_u32(rsrc, data_entry_off).ok_or("无法读取版本数据 RVA。")?;
    let data_len = read_u32(rsrc, data_entry_off + 4).ok_or("无法读取版本数据长度。")? as usize;
    let data_off = rva_to_offset(&sections, data_rva).ok_or("无法定位版本数据偏移。")?;
    let ver_bytes = pe
        .get(data_off..data_off.checked_add(data_len).ok_or("版本数据溢出。")?)
        .ok_or("版本资源超出文件范围。")?;

    parse_vs_version_info(ver_bytes)
}

fn find_resource_dir_entry(rsrc: &[u8], dir_off: usize, match_id: Option<u32>) -> Option<usize> {
    let named = read_u16(rsrc, dir_off + 12)? as usize;
    let id_count = read_u16(rsrc, dir_off + 14)? as usize;
    let total = named.checked_add(id_count)?;
    for i in 0..total {
        let entry_off = dir_off + 16 + i * 8;
        let name_or_id = read_u32(rsrc, entry_off)?;
        let offset_to_data = read_u32(rsrc, entry_off + 4)?;
        if let Some(wanted) = match_id {
            if (name_or_id & 0x8000_0000) != 0 || name_or_id != wanted {
                continue;
            }
        }
        if (offset_to_data & 0x8000_0000) != 0 {
            return Some((offset_to_data & 0x7FFF_FFFF) as usize);
        }
    }
    None
}

fn find_resource_data_entry(rsrc: &[u8], dir_off: usize) -> Option<usize> {
    let named = read_u16(rsrc, dir_off + 12)? as usize;
    let id_count = read_u16(rsrc, dir_off + 14)? as usize;
    let total = named.checked_add(id_count)?;
    for i in 0..total {
        let entry_off = dir_off + 16 + i * 8;
        let offset_to_data = read_u32(rsrc, entry_off + 4)?;
        if (offset_to_data & 0x8000_0000) == 0 {
            return Some(offset_to_data as usize);
        }
    }
    None
}

fn align4(off: usize) -> usize {
    (off + 3) & !3
}

/// Reads a NUL-terminated UTF-16LE string starting at `off`, returning `(string, next_offset)`.
fn read_utf16z(data: &[u8], off: usize, limit: usize) -> Option<(String, usize)> {
    let mut units = Vec::new();
    let mut pos = off;
    while pos + 2 <= limit {
        let unit = read_u16(data, pos)?;
        pos += 2;
        if unit == 0 {
            return Some((String::from_utf16_lossy(&units), pos));
        }
        units.push(unit);
    }
    None
}

/// Parses a raw `VS_VERSION_INFO` block.
pub fn parse_vs_version_info(block: &[u8]) -> Result<PeVersionInfo, String> {
    let root_len = read_u16(block, 0).ok_or("版本块截断。")? as usize;
    let val_len = read_u16(block, 2).ok_or("版本块截断。")? as usize;
    let root_end = root_len.min(block.len());
    let (key, after_key) =
        read_utf16z(block, 6, root_end).ok_or("无法读取 VS_VERSION_INFO 键名。")?;
    if key != "VS_VERSION_INFO" {
        return Err("无效的 VS_VERSION_INFO 结构。".to_string());
    }
    let val_off = align4(after_key);
    if val_len < 52 || val_off + 52 > root_end {
        return Err("缺少 VS_FIXEDFILEINFO。".to_string());
    }
    let sig = read_u32(block, val_off).ok_or("无法读取版本签名。")?;
    if sig != VS_FFI_SIGNATURE {
        return Err("无效的 VS_FIXEDFILEINFO 签名。".to_string());
    }
    let fv_ms = read_u32(block, val_off + 8).ok_or("无法读取文件主版本。")?;
    let fv_ls = read_u32(block, val_off + 12).ok_or("无法读取文件次版本。")?;
    let pv_ms = read_u32(block, val_off + 16).ok_or("无法读取产品主版本。")?;
    let pv_ls = read_u32(block, val_off + 20).ok_or("无法读取产品次版本。")?;

    let file_version = SemVer::new(
        (fv_ms >> 16) as u16,
        (fv_ms & 0xFFFF) as u16,
        (fv_ls >> 16) as u16,
    );
    let product_version = SemVer::new(
        (pv_ms >> 16) as u16,
        (pv_ms & 0xFFFF) as u16,
        (pv_ls >> 16) as u16,
    );

    let mut product_name = None;
    let mut internal_name = None;

    // Walk child blocks (StringFileInfo / VarFileInfo)
    let mut pos = align4(val_off + val_len);
    while pos + 6 <= root_end {
        let child_len = read_u16(block, pos).unwrap_or(0) as usize;
        if child_len < 6 {
            break;
        }
        let child_end = (pos + child_len).min(root_end);
        if let Some((child_key, after_child_key)) = read_utf16z(block, pos + 6, child_end) {
            if child_key == "StringFileInfo" {
                let mut tbl_pos = align4(after_child_key);
                while tbl_pos + 6 <= child_end {
                    let tbl_len = read_u16(block, tbl_pos).unwrap_or(0) as usize;
                    if tbl_len < 6 {
                        break;
                    }
                    let tbl_end = (tbl_pos + tbl_len).min(child_end);
                    if let Some((_, after_tbl_key)) = read_utf16z(block, tbl_pos + 6, tbl_end) {
                        let mut str_pos = align4(after_tbl_key);
                        while str_pos + 6 <= tbl_end {
                            let str_len = read_u16(block, str_pos).unwrap_or(0) as usize;
                            let str_val_words = read_u16(block, str_pos + 2).unwrap_or(0) as usize;
                            let str_type = read_u16(block, str_pos + 4).unwrap_or(0);
                            if str_len < 6 {
                                break;
                            }
                            let str_end = (str_pos + str_len).min(tbl_end);
                            if let Some((entry_key, after_entry_key)) =
                                read_utf16z(block, str_pos + 6, str_end)
                            {
                                if str_type == 1 && str_val_words > 0 {
                                    let entry_val_off = align4(after_entry_key);
                                    if let Some((val, _)) =
                                        read_utf16z(block, entry_val_off, str_end)
                                    {
                                        if entry_key == "ProductName" && product_name.is_none() {
                                            product_name = Some(val);
                                        } else if entry_key == "InternalName"
                                            && internal_name.is_none()
                                        {
                                            internal_name = Some(val);
                                        }
                                    }
                                }
                            }
                            str_pos = align4(str_end);
                        }
                    }
                    tbl_pos = align4(tbl_end);
                }
            }
        }
        pos = align4(child_end);
    }

    Ok(PeVersionInfo {
        file_version,
        product_version,
        product_name,
        internal_name,
    })
}

/// Helper used by tests to synthesize a minimal valid PE32+ binary containing a
/// `VS_VERSION_INFO` resource with the given product name and version.
#[cfg(test)]
pub fn build_synthetic_pe(product_name: &str, version: SemVer) -> Vec<u8> {
    fn push_utf16z(buf: &mut Vec<u8>, s: &str) {
        for u in s.encode_utf16() {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.extend_from_slice(&0u16.to_le_bytes());
    }
    fn pad4(buf: &mut Vec<u8>) {
        while buf.len() % 4 != 0 {
            buf.push(0);
        }
    }
    fn make_string_entry(key: &str, val: &str) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&0u16.to_le_bytes()); // len placeholder
        let val_words = (val.encode_utf16().count() + 1) as u16;
        b.extend_from_slice(&val_words.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // type = text
        push_utf16z(&mut b, key);
        pad4(&mut b);
        push_utf16z(&mut b, val);
        let len = b.len() as u16;
        b[0..2].copy_from_slice(&len.to_le_bytes());
        b
    }

    // StringTable ("040904b0")
    let mut str_table = Vec::new();
    str_table.extend_from_slice(&[0, 0, 0, 0, 1, 0]);
    push_utf16z(&mut str_table, "040904b0");
    pad4(&mut str_table);
    str_table.extend_from_slice(&make_string_entry("ProductName", product_name));
    pad4(&mut str_table);
    str_table.extend_from_slice(&make_string_entry("InternalName", product_name));
    let tbl_len = str_table.len() as u16;
    str_table[0..2].copy_from_slice(&tbl_len.to_le_bytes());

    // StringFileInfo
    let mut sfi = Vec::new();
    sfi.extend_from_slice(&[0, 0, 0, 0, 1, 0]);
    push_utf16z(&mut sfi, "StringFileInfo");
    pad4(&mut sfi);
    sfi.extend_from_slice(&str_table);
    let sfi_len = sfi.len() as u16;
    sfi[0..2].copy_from_slice(&sfi_len.to_le_bytes());

    // VS_VERSION_INFO root
    let mut vs = Vec::new();
    vs.extend_from_slice(&0u16.to_le_bytes());
    vs.extend_from_slice(&52u16.to_le_bytes());
    vs.extend_from_slice(&0u16.to_le_bytes());
    push_utf16z(&mut vs, "VS_VERSION_INFO");
    pad4(&mut vs);
    // VS_FIXEDFILEINFO (52 bytes)
    let ms = ((version.major as u32) << 16) | (version.minor as u32);
    let ls = (version.patch as u32) << 16;
    vs.extend_from_slice(&VS_FFI_SIGNATURE.to_le_bytes());
    vs.extend_from_slice(&0x0001_0000u32.to_le_bytes());
    vs.extend_from_slice(&ms.to_le_bytes());
    vs.extend_from_slice(&ls.to_le_bytes());
    vs.extend_from_slice(&ms.to_le_bytes());
    vs.extend_from_slice(&ls.to_le_bytes());
    for _ in 0..7 {
        vs.extend_from_slice(&0u32.to_le_bytes());
    }
    pad4(&mut vs);
    vs.extend_from_slice(&sfi);
    let vs_len = vs.len() as u16;
    vs[0..2].copy_from_slice(&vs_len.to_le_bytes());

    // Build minimal .rsrc section containing 3 directory levels + data entry + vs bytes
    // Offsets inside .rsrc:
    //   0x00: Level 1 dir (16 + 8 = 24 bytes) -> entry ID=16 -> Level 2 at 0x18
    //   0x18: Level 2 dir (16 + 8 = 24 bytes) -> entry ID=1  -> Level 3 at 0x30
    //   0x30: Level 3 dir (16 + 8 = 24 bytes) -> entry ID=0x0409 -> DataEntry at 0x48
    //   0x48: DataEntry (16 bytes) -> RVA = 0x1000 + 0x58, size = vs.len()
    //   0x58: vs bytes
    let mut rsrc = Vec::new();
    let push_dir = |buf: &mut Vec<u8>, id: u32, target: u32| {
        buf.extend_from_slice(&[0u8; 12]);
        buf.extend_from_slice(&0u16.to_le_bytes()); // named
        buf.extend_from_slice(&1u16.to_le_bytes()); // id
        buf.extend_from_slice(&id.to_le_bytes());
        buf.extend_from_slice(&target.to_le_bytes());
    };
    push_dir(&mut rsrc, RT_VERSION, 0x8000_0018);
    push_dir(&mut rsrc, 1, 0x8000_0030);
    push_dir(&mut rsrc, 0x0409, 0x0000_0048);
    // DataEntry
    rsrc.extend_from_slice(&(0x1000u32 + 0x58).to_le_bytes());
    rsrc.extend_from_slice(&(vs.len() as u32).to_le_bytes());
    rsrc.extend_from_slice(&0u32.to_le_bytes());
    rsrc.extend_from_slice(&0u32.to_le_bytes());
    rsrc.extend_from_slice(&vs);

    // Build minimal PE32+ headers (file offset 0x200 for .rsrc)
    let mut pe = vec![0u8; 0x200];
    pe[0..2].copy_from_slice(b"MZ");
    pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    pe[0x80..0x84].copy_from_slice(b"PE\0\0");
    // COFF header at 0x84
    pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes()); // AMD64
    pe[0x86..0x88].copy_from_slice(&1u16.to_le_bytes()); // 1 section
    pe[0x94..0x96].copy_from_slice(&240u16.to_le_bytes()); // OptionalHeader size (PE32+)
    // OptionalHeader at 0x98
    pe[0x98..0x9A].copy_from_slice(&0x20Bu16.to_le_bytes()); // PE32+
    pe[0x98 + 108..0x98 + 112].copy_from_slice(&16u32.to_le_bytes()); // NumberOfRvaAndSizes
    // DataDirectory[2] at 0x98 + 112 + 16
    let dd2 = 0x98 + 112 + 16;
    pe[dd2..dd2 + 4].copy_from_slice(&0x1000u32.to_le_bytes());
    pe[dd2 + 4..dd2 + 8].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
    // Section header at 0x98 + 240 = 0x188
    let sh = 0x98 + 240;
    pe[sh..sh + 5].copy_from_slice(b".rsrc");
    pe[sh + 8..sh + 12].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
    pe[sh + 12..sh + 16].copy_from_slice(&0x1000u32.to_le_bytes());
    pe[sh + 16..sh + 20].copy_from_slice(&(rsrc.len() as u32).to_le_bytes());
    pe[sh + 20..sh + 24].copy_from_slice(&0x200u32.to_le_bytes());

    pe.extend_from_slice(&rsrc);
    pe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_pe_version_info() {
        let pe = build_synthetic_pe("GlideBar", SemVer::new(1, 2, 3));
        let info = read_pe_version_info(&pe).unwrap();
        assert_eq!(info.file_version, SemVer::new(1, 2, 3));
        assert_eq!(info.product_version, SemVer::new(1, 2, 3));
        assert_eq!(info.product_name.as_deref(), Some("GlideBar"));
        assert_eq!(info.internal_name.as_deref(), Some("GlideBar"));

        if let Ok(real_pe_path) = std::env::var("GLIDEBAR_REAL_PE_PATH") {
            let bytes = std::fs::read(&real_pe_path).expect("failed to read real GlideBar.exe");
            let real = read_pe_version_info(&bytes).expect("failed to parse real PE VS_VERSION_INFO");
            assert_eq!(real.file_version, crate::distribution::CURRENT_VERSION);
            assert_eq!(real.product_version, crate::distribution::CURRENT_VERSION);
            assert_eq!(real.product_name.as_deref(), Some("GlideBar"));
            assert_eq!(real.internal_name.as_deref(), Some("GlideBar"));
        }
    }
}
