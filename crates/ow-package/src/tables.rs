//! Owner: lane W1-PKG. The name, import and export tables of a version 832 / licensee 46 package. Entry layouts,
//! minimum entry sizes (12, 28, 68 bytes) and checks are the C++ `Package::load` (`src/package.cpp`), which
//! recovered and verified them against the installed packages (`tools/verify_packages.py`); nothing is re-derived.

use std::fmt;

use crate::reader::{ReadError, Reader};

/// The smallest name-table entry: an FString of length 0 (4 bytes) and 8 flag bytes.
pub const NAME_ENTRY_MIN: usize = 12;
/// An import entry: class package, class name (FNames), outer reference, object name (FName).
pub const IMPORT_ENTRY_SIZE: usize = 28;
/// The smallest export entry (no net objects).
pub const EXPORT_ENTRY_MIN: usize = 68;
/// `ObjectFlags` bit 9 (`0x200`): class default object (`RF_ClassDefaultObject`; NATIVE_IS_TEMPLATE_FLAGS.md,
/// UNVERIFIED in the running game; confirmed across 102,676 cooked UPK exports).
pub const RF_CLASS_DEFAULT_OBJECT: u64 = 1 << 9;
/// `ObjectFlags` bit 10 (`0x400`): archetype object (`RF_ArchetypeObject`; NATIVE_IS_TEMPLATE_FLAGS.md, UNVERIFIED in
/// the running game).
pub const RF_ARCHETYPE_OBJECT: u64 = 1 << 10;
/// Default `UObject::IsTemplate` mask (`RF_ClassDefaultObject | RF_ArchetypeObject`, `0x600`; UNVERIFIED in game).
pub const RF_TEMPLATE_MASK: u64 = RF_CLASS_DEFAULT_OBJECT | RF_ARCHETYPE_OBJECT;

/// One import or export (C++ `Object`). References are package-relative: negative for imports (`-1` is the first),
/// positive for exports (`1` is the first), 0 for none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObjectEntry {
    /// Export: the class reference (0: the export is a class). Imports leave it 0.
    pub class: i32,
    /// Export: the super-struct reference. Imports leave it 0.
    pub super_: i32,
    pub outer: i32,
    /// Export: the archetype reference. Imports leave it 0.
    pub archetype: i32,
    /// Export: 64-bit little-endian `ObjectFlags` from the export table (NATIVE_IS_TEMPLATE_FLAGS.md). Imports leave
    /// it 0.
    pub object_flags: u64,
    /// The name with its number, as `Name_N-1` when the number is nonzero.
    pub name: String,
    /// Export: the serial size. Imports leave it 0.
    pub size: i32,
    /// Export: the serial offset in the decoded data. Imports leave it 0.
    pub offset: i32,
    /// Import: the class's package name. Exports leave it empty.
    pub class_package: String,
    /// Import: the class name. Exports leave it empty.
    pub class_name: String,
}

/// Why a table could not be read. `Display` gives the C++ exception text.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableError {
    Read(ReadError),
    /// "invalid export payload bounds": a negative size or offset, or a payload past the data's end.
    PayloadBounds,
    /// "invalid net object count": negative or more than a quarter of the data length.
    NetObjectCount,
}

impl fmt::Display for TableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TableError::Read(e) => e.fmt(f),
            TableError::PayloadBounds => f.write_str("invalid export payload bounds"),
            TableError::NetObjectCount => f.write_str("invalid net object count"),
        }
    }
}

impl std::error::Error for TableError {}

impl From<ReadError> for TableError {
    fn from(e: ReadError) -> Self {
        TableError::Read(e)
    }
}

/// The text of name `index` with `number`: the name itself for number 0, else `name_<number - 1>` (C++
/// `Package::name`). The caller has checked `index` and `number` (`Reader::name`).
pub fn name_text(names: &[String], index: i32, number: i32) -> Result<String, ReadError> {
    let base = usize::try_from(index)
        .ok()
        .and_then(|i| names.get(i))
        .ok_or(ReadError::InvalidName)?;
    if number == 0 {
        Ok(base.clone())
    } else {
        Ok(format!("{base}_{}", number - 1))
    }
}

/// Reads an FName at the cursor and returns its text (C++ `Package::name(Reader&)`).
pub fn read_name(r: &mut Reader<'_>, names: &[String]) -> Result<String, ReadError> {
    let count = i32::try_from(names.len()).map_err(|_| ReadError::InvalidName)?;
    let (index, number) = r.name(count)?;
    name_text(names, index, number)
}

/// The name table: `count` entries at `offset`, each an FString and 8 flag bytes.
pub fn read_names(r: &mut Reader<'_>, count: i32, offset: i32) -> Result<Vec<String>, ReadError> {
    r.table(count, offset, NAME_ENTRY_MIN)?;
    let mut names = Vec::with_capacity(count as usize);
    for _ in 0..count {
        names.push(r.string()?);
        r.skip(8)?;
    }
    Ok(names)
}

/// The import table: `imports` entries at `offset`. Outer references are checked against the header's import and
/// export counts, as the C++ does (the export count is not checked yet at this point, there either).
pub fn read_imports(
    r: &mut Reader<'_>,
    names: &[String],
    imports: i32,
    offset: i32,
    exports: i32,
) -> Result<Vec<ObjectEntry>, ReadError> {
    r.table(imports, offset, IMPORT_ENTRY_SIZE)?;
    let mut table = Vec::with_capacity(imports as usize);
    for _ in 0..imports {
        let class_package = read_name(r, names)?;
        let class_name = read_name(r, names)?;
        let outer = r.reference(imports, exports)?;
        let name = read_name(r, names)?;
        table.push(ObjectEntry {
            outer,
            name,
            class_package,
            class_name,
            ..ObjectEntry::default()
        });
    }
    Ok(table)
}

/// The export table: `exports` entries at `offset`: class, super and outer references, name, archetype reference,
/// 8 flag bytes, serial size and offset (checked against the data), 4 bytes, the net object count (checked) and its
/// 4-byte entries, then 20 bytes.
pub fn read_exports(
    r: &mut Reader<'_>,
    names: &[String],
    imports: i32,
    exports: i32,
    offset: i32,
) -> Result<Vec<ObjectEntry>, TableError> {
    let data_len = r.bytes().len();
    r.table(exports, offset, EXPORT_ENTRY_MIN)?;
    let mut table = Vec::with_capacity(exports as usize);
    for _ in 0..exports {
        let class = r.reference(imports, exports)?;
        let super_ = r.reference(imports, exports)?;
        let outer = r.reference(imports, exports)?;
        let name = read_name(r, names)?;
        let archetype = r.reference(imports, exports)?;
        let flag_bytes = r.take(8)?;
        let object_flags = u64::from_le_bytes([
            flag_bytes[0],
            flag_bytes[1],
            flag_bytes[2],
            flag_bytes[3],
            flag_bytes[4],
            flag_bytes[5],
            flag_bytes[6],
            flag_bytes[7],
        ]);
        let size = r.i32()?;
        let payload_offset = r.i32()?;
        if size < 0
            || payload_offset < 0
            || payload_offset as usize > data_len
            || size as usize > data_len - payload_offset as usize
        {
            return Err(TableError::PayloadBounds);
        }
        r.skip(4)?;
        let net = r.i32()?;
        if net < 0 || net as usize > data_len / 4 {
            return Err(TableError::NetObjectCount);
        }
        r.skip(net as usize * 4)?;
        r.skip(20)?;
        table.push(ObjectEntry {
            class,
            super_,
            outer,
            archetype,
            object_flags,
            name,
            size,
            offset: payload_offset,
            ..ObjectEntry::default()
        });
    }
    Ok(table)
}

/// Walks the strict package-local `outer` ancestors of export `index` (1-based) in `exports`:
/// - `Some(true)` if any ancestor export carries [`RF_TEMPLATE_MASK`] (`RF_ClassDefaultObject | RF_ArchetypeObject`);
/// - `Some(false)` if the outer chain reaches package root (`0`) with no template bit set;
/// - `None` if `index` is not a valid export (`<= 0` or out of range), or the chain reaches an import (`< 0`), an
///   out-of-range export, a cycle, or exceeds [`crate::package::MAX_OUTER_DEPTH`].
pub fn export_outer_template(exports: &[ObjectEntry], index: i32) -> Option<bool> {
    let mut cur = usize::try_from(index)
        .ok()
        .and_then(|i| i.checked_sub(1))
        .and_then(|i| exports.get(i))?
        .outer;
    let mut seen = vec![index];
    while cur != 0 {
        if cur < 0 || seen.len() >= crate::package::MAX_OUTER_DEPTH || seen.contains(&cur) {
            return None;
        }
        seen.push(cur);
        let entry = usize::try_from(cur)
            .ok()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| exports.get(i))?;
        if (entry.object_flags & RF_TEMPLATE_MASK) != 0 {
            return Some(true);
        }
        cur = entry.outer;
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn names() -> Vec<String> {
        vec!["None".into(), "Thing".into()]
    }

    #[test]
    fn name_numbers_print_one_less() {
        let n = names();
        assert_eq!(name_text(&n, 1, 0).unwrap(), "Thing");
        assert_eq!(name_text(&n, 1, 1).unwrap(), "Thing_0");
        assert_eq!(name_text(&n, 1, 12).unwrap(), "Thing_11");
        assert_eq!(name_text(&n, 2, 0), Err(ReadError::InvalidName));
        let data = le(&[1, 3, 2, 0]);
        let mut r = Reader::new(&data);
        assert_eq!(read_name(&mut r, &n).unwrap(), "Thing_2");
        assert_eq!(read_name(&mut r, &n), Err(ReadError::InvalidName));
    }

    #[test]
    fn name_table_reads_strings_and_skips_flags() {
        let mut data = vec![0u8; 4];
        for s in ["None", "Thing"] {
            data.extend_from_slice(&le(&[s.len() as i32 + 1]));
            data.extend_from_slice(s.as_bytes());
            data.push(0);
            data.extend_from_slice(&[0xaa; 8]);
        }
        let mut r = Reader::new(&data);
        assert_eq!(read_names(&mut r, 2, 4).unwrap(), names());
        assert_eq!(r.pos(), data.len());
        // A count the data cannot hold at 12 bytes an entry is refused before any read.
        assert_eq!(
            read_names(&mut Reader::new(&data), 4, 4),
            Err(ReadError::InvalidTableBounds)
        );
    }

    #[test]
    fn imports_carry_class_package_and_name() {
        let data = le(&[1, 0, 0, 1, -1, 1, 2]);
        let mut r = Reader::new(&data);
        let imports = read_imports(&mut r, &names(), 1, 0, 0).unwrap();
        assert_eq!(
            imports,
            vec![ObjectEntry {
                outer: -1,
                name: "Thing_1".into(),
                class_package: "Thing".into(),
                class_name: "None_0".into(),
                ..ObjectEntry::default()
            }]
        );
        // An outer past the import count is refused.
        let data = le(&[1, 0, 0, 1, -2, 1, 2]);
        assert_eq!(
            read_imports(&mut Reader::new(&data), &names(), 1, 0, 0),
            Err(ReadError::InvalidReference)
        );
    }

    fn export(size: i32, offset: i32, net: i32) -> Vec<i32> {
        let mut e = vec![0, 0, 0, 1, 0, 0, 0, 0, size, offset, 0, net];
        e.extend(std::iter::repeat_n(7, net as usize));
        e.extend([0; 5]);
        e
    }

    #[test]
    fn exports_check_payload_bounds_and_net_counts() {
        let data = le(&export(4, 0, 2));
        assert_eq!(data.len(), EXPORT_ENTRY_MIN + 8);
        let exports = read_exports(&mut Reader::new(&data), &names(), 0, 1, 0).unwrap();
        assert_eq!(exports[0].name, "Thing");
        assert_eq!((exports[0].size, exports[0].offset), (4, 0));

        let len = le(&export(0, 0, 0)).len() as i32;
        for (size, offset) in [(-1, 0), (0, -1), (1, len), (0, len + 1), (len + 1, 0)] {
            let data = le(&export(size, offset, 0));
            assert_eq!(
                read_exports(&mut Reader::new(&data), &names(), 0, 1, 0),
                Err(TableError::PayloadBounds),
                "{size} {offset}"
            );
        }
        let data = le(&export(0, len, 0));
        assert!(read_exports(&mut Reader::new(&data), &names(), 0, 1, 0).is_ok());
        let mut bad_net = export(0, 0, 0);
        bad_net[11] = -1;
        assert_eq!(
            read_exports(&mut Reader::new(&le(&bad_net)), &names(), 0, 1, 0),
            Err(TableError::NetObjectCount)
        );
        bad_net[11] = 1000;
        assert_eq!(
            read_exports(&mut Reader::new(&le(&bad_net)), &names(), 0, 1, 0),
            Err(TableError::NetObjectCount)
        );
        bad_net[11] = 3;
        assert_eq!(
            read_exports(&mut Reader::new(&le(&bad_net)), &names(), 0, 1, 0),
            Err(TableError::Read(ReadError::Truncated))
        );
    }

    #[test]
    fn exports_decode_object_flags_le_u64_and_imports_leave_zero() {
        let cases: [u64; 6] = [
            0,
            RF_CLASS_DEFAULT_OBJECT,
            RF_ARCHETYPE_OBJECT,
            RF_TEMPLATE_MASK,
            0x0008_0000_0000_0400,
            0x1234_5678_9abc_def0,
        ];
        for flags in cases {
            let mut row = export(0, 0, 0);
            row[6] = flags as u32 as i32;
            row[7] = (flags >> 32) as u32 as i32;
            let data = le(&row);
            let exports = read_exports(&mut Reader::new(&data), &names(), 0, 1, 0).unwrap();
            assert_eq!(exports[0].object_flags, flags, "flags {flags:#x}");
        }
        let import_data = le(&[1, 0, 0, 1, 0, 1, 0]);
        let imports = read_imports(&mut Reader::new(&import_data), &names(), 1, 0, 0).unwrap();
        assert_eq!(imports[0].object_flags, 0);
    }

    #[test]
    fn export_outer_template_walks_ancestors_and_guards_imports_and_cycles() {
        let entry = |outer: i32, object_flags: u64| ObjectEntry {
            outer,
            object_flags,
            ..ObjectEntry::default()
        };
        let exports = vec![
            entry(0, 0),                        // 1: root live
            entry(1, 0),                        // 2: child of live
            entry(0, RF_CLASS_DEFAULT_OBJECT),  // 3: CDO
            entry(3, 0),                        // 4: child of CDO
            entry(0, RF_ARCHETYPE_OBJECT),      // 5: archetype
            entry(5, 0),                        // 6: child of archetype
            entry(6, 0),                        // 7: grandchild of archetype
            entry(-1, 0),                       // 8: import outer (unresolved from table alone)
            entry(9, 0),                        // 9: self-cycle
            entry(11, 0),                       // 10: 2-node cycle
            entry(10, 0),                       // 11: 2-node cycle
            entry(99, 0),                       // 12: out-of-range outer
        ];
        assert_eq!(export_outer_template(&exports, 1), Some(false));
        assert_eq!(export_outer_template(&exports, 2), Some(false));
        assert_eq!(export_outer_template(&exports, 3), Some(false)); // strict ancestors only
        assert_eq!(export_outer_template(&exports, 4), Some(true));
        assert_eq!(export_outer_template(&exports, 5), Some(false));
        assert_eq!(export_outer_template(&exports, 6), Some(true));
        assert_eq!(export_outer_template(&exports, 7), Some(true));
        assert_eq!(export_outer_template(&exports, 8), None);
        assert_eq!(export_outer_template(&exports, 9), None);
        assert_eq!(export_outer_template(&exports, 10), None);
        assert_eq!(export_outer_template(&exports, 12), None);
        assert_eq!(export_outer_template(&exports, 0), None);
        assert_eq!(export_outer_template(&exports, -1), None);
        assert_eq!(export_outer_template(&exports, 13), None);
    }

    #[test]
    fn export_outer_template_matches_max_outer_depth_bound() {
        let make_chain = |len: usize, root_flags: u64| -> Vec<ObjectEntry> {
            (1..=len)
                .map(|i| ObjectEntry {
                    outer: if i == len { 0 } else { (i + 1) as i32 },
                    object_flags: if i == len { root_flags } else { 0 },
                    ..ObjectEntry::default()
                })
                .collect()
        };
        let exact = crate::package::MAX_OUTER_DEPTH;
        // A 256-entry chain (self + 255 ancestors) is accepted, matching `Package::path_of`.
        assert_eq!(export_outer_template(&make_chain(exact, 0), 1), Some(false));
        assert_eq!(
            export_outer_template(&make_chain(exact, RF_ARCHETYPE_OBJECT), 1),
            Some(true)
        );
        // A 257-entry chain exceeds `MAX_OUTER_DEPTH` and returns `None`, matching `Package::path_of`.
        assert_eq!(export_outer_template(&make_chain(exact + 1, 0), 1), None);
        assert_eq!(
            export_outer_template(&make_chain(exact + 1, RF_ARCHETYPE_OBJECT), 1),
            None
        );
    }
}
