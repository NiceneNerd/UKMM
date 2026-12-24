//! Small, entirely synthetic Switch package fixtures. All keys are fake.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use libhac::{
    RightsId,
    crypto::{CtrKey, aes_ecb_encrypt, aes_xts_encrypt},
    pfs0::Pfs0Builder,
    ticket::Ticket,
};
use roead::sarc::SarcWriter;
use sha2::{Digest, Sha256};

const BASE_ID: u64 = 0x01007EF00011E000;
const UPDATE_ID: u64 = 0x01007EF00011E800;
const DLC_ID: u64 = 0x01007EF00011F001;
const HEADER_KEY: [u8; 32] = [0x11; 32];
const KEY_AREA_KEY: [u8; 16] = [0x22; 16];
const TITLEKEK: [u8; 16] = [0x33; 16];
const TITLE_KEY: [u8; 16] = [0x44; 16];
const SECTION_KEY: [u8; 16] = [0x55; 16];
const RIGHTS_ID: [u8; 16] = [0x66; 16];
const UPPER: u64 = 1;

pub const CONTENT_TEST: &str = "Map/MainField/A-1/A-1.00_Clustering.sblwp";
pub const UPDATE_TEST: &str = "Actor/Pack/Enemy_Lynel_Dark.sbactorpack";
pub const AOC_TEST: &str = "Pack/AocMainField.pack";
pub const PACK_TEST: &str = "Pack/Bootup_USen.pack";
pub const UPDATED_PACK: &[u8] = b"updated-pack";
pub const OLD_PACK: &[u8] = b"old-pack";
pub const DLC_PACK: &[u8] = b"dlc-main";
pub const DROP_TABLE: &[u8] = b"drop-table";
pub const ACTOR_INFO: &[u8] = include_bytes!("../../uk-content/test/Actor/ActorInfo.product.sbyml");

fn actor_pack() -> Vec<u8> {
    let mut pack = SarcWriter::new(roead::Endian::Little);
    pack.files.insert(
        "Actor/DropTable/Enemy_Lynel_Dark.bdrop".into(),
        DROP_TABLE.to_vec(),
    );
    pack.to_binary()
}

pub struct SwitchPackages {
    pub base_nsp: PathBuf,
    pub base_xci: PathBuf,
    pub updated_nsp: PathBuf,
    pub update_nsp: PathBuf,
    pub old_update_nsp: PathBuf,
    pub dlc_nsp: PathBuf,
    pub public_dlc_nsp: PathBuf,
    pub keys: PathBuf,
}

#[derive(Default)]
struct DirNode {
    name:   String,
    parent: u32,
    dirs:   Vec<usize>,
    files:  Vec<usize>,
}

fn name_field(out: &mut Vec<u8>, name: &str) {
    out.extend_from_slice(&(name.len() as u32).to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.resize(out.len().next_multiple_of(4), 0);
}

/// Build a RomFS and return each file's absolute data offset in the image.
fn romfs(files: &[(&str, &[u8])]) -> (Vec<u8>, HashMap<String, (u64, u64)>) {
    let mut dirs = vec![DirNode::default()];
    for (index, (path, _)) in files.iter().enumerate() {
        let parts: Vec<_> = path.split('/').collect();
        let mut current = 0;
        for part in &parts[..parts.len() - 1] {
            let child = dirs[current]
                .dirs
                .iter()
                .find(|&&dir| dirs[dir].name == *part)
                .copied();
            current = match child {
                Some(child) => child,
                None => {
                    let index = dirs.len();
                    dirs.push(DirNode {
                        name: (*part).into(),
                        parent: current as u32,
                        ..Default::default()
                    });
                    dirs[current].dirs.push(index);
                    index
                }
            };
        }
        dirs[current].files.push(index);
    }

    let name_size = |name: &str| (name.len() + 4).next_multiple_of(4);
    let mut dir_offsets = Vec::new();
    let mut next_offset = 0u32;
    for node in &dirs {
        dir_offsets.push(next_offset);
        next_offset += 0x14 + name_size(&node.name) as u32;
    }
    let mut file_offsets = Vec::new();
    let mut next_offset = 0u32;
    for (path, _) in files {
        file_offsets.push(next_offset);
        next_offset += 0x1C + name_size(parts_file_name(path)) as u32;
    }

    let mut dir_table = Vec::new();
    for (index, node) in dirs.iter().enumerate() {
        let parent = &dirs[node.parent as usize];
        let sibling = parent
            .dirs
            .iter()
            .position(|&child| child == index)
            .and_then(|position| parent.dirs.get(position + 1))
            .map_or(u32::MAX, |&child| dir_offsets[child]);
        dir_table.extend_from_slice(&dir_offsets[node.parent as usize].to_le_bytes());
        dir_table.extend_from_slice(&sibling.to_le_bytes());
        dir_table.extend_from_slice(
            &node
                .dirs
                .first()
                .map_or(u32::MAX, |&child| dir_offsets[child])
                .to_le_bytes(),
        );
        dir_table.extend_from_slice(
            &node
                .files
                .first()
                .map_or(u32::MAX, |&child| file_offsets[child])
                .to_le_bytes(),
        );
        dir_table.extend_from_slice(&u32::MAX.to_le_bytes());
        name_field(&mut dir_table, &node.name);
    }

    let mut file_table = Vec::new();
    let mut data = Vec::new();
    for (index, (path, body)) in files.iter().enumerate() {
        let parent = dirs
            .iter()
            .position(|node| node.files.contains(&index))
            .expect("file parent");
        let parent_files = &dirs[parent].files;
        let sibling = parent_files
            .iter()
            .position(|&child| child == index)
            .and_then(|position| parent_files.get(position + 1))
            .map_or(u32::MAX, |&child| file_offsets[child]);
        file_table.extend_from_slice(&dir_offsets[parent].to_le_bytes());
        file_table.extend_from_slice(&sibling.to_le_bytes());
        file_table.extend_from_slice(&(data.len() as u64).to_le_bytes());
        file_table.extend_from_slice(&(body.len() as u64).to_le_bytes());
        file_table.extend_from_slice(&u32::MAX.to_le_bytes());
        name_field(&mut file_table, parts_file_name(path));
        data.extend_from_slice(body);
    }

    let dir_offset = 0x50u64;
    let file_offset = dir_offset + dir_table.len() as u64;
    let data_start = (file_offset + file_table.len() as u64).next_multiple_of(0x10);
    let mut image = vec![0u8; 0x50];
    for (offset, value) in [
        (0x00, 0x50),
        (0x18, dir_offset),
        (0x20, dir_table.len() as u64),
        (0x38, file_offset),
        (0x40, file_table.len() as u64),
        (0x48, data_start),
    ] {
        image[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    image.extend_from_slice(&dir_table);
    image.extend_from_slice(&file_table);
    image.resize(data_start as usize, 0);
    image.extend_from_slice(&data);

    let mut ranges = HashMap::new();
    let mut offset = data_start;
    for (path, body) in files {
        ranges.insert((*path).to_owned(), (offset, body.len() as u64));
        offset += body.len() as u64;
    }
    (image, ranges)
}

fn parts_file_name(path: &str) -> &str {
    path.rsplit('/').next().expect("file name")
}

struct Section {
    plaintext: Vec<u8>,
    encrypted: Vec<u8>,
    header:    [u8; 0x200],
    hash_size: u64,
}

fn ivfc_section(data: &[u8], encryption: u8, pfs0: bool) -> Section {
    let block_size = 0x200usize;
    let hash = |bytes: &[u8]| {
        let mut padded = bytes.to_vec();
        padded.resize(block_size, 0);
        Sha256::digest(&padded)
    };
    let mut table: Vec<u8> = if pfs0 {
        data.chunks(block_size).flat_map(Sha256::digest).collect()
    } else {
        data.chunks(block_size).flat_map(hash).collect()
    };
    let table_size = table.len() as u64;
    let master = hash(&table);
    let mut header = [0u8; 0x200];
    header[2] = u8::from(pfs0);
    header[3] = if pfs0 { 2 } else { 3 };
    header[4] = encryption;
    if pfs0 {
        header[0x08..0x28].copy_from_slice(&Sha256::digest(&table));
        header[0x28..0x2C].copy_from_slice(&(block_size as u32).to_le_bytes());
        header[0x2C..0x30].copy_from_slice(&2u32.to_le_bytes());
        for (level, (offset, size)) in [(0, table_size), (table_size, data.len() as u64)]
            .into_iter()
            .enumerate()
        {
            let at = 0x30 + level * 0x10;
            header[at..at + 8].copy_from_slice(&offset.to_le_bytes());
            header[at + 8..at + 16].copy_from_slice(&size.to_le_bytes());
        }
    } else {
        header[0x08..0x0C].copy_from_slice(b"IVFC");
        header[0x14..0x18].copy_from_slice(&3u32.to_le_bytes());
        header[0xC8..0xE8].copy_from_slice(&master);
        for (level, (offset, size)) in [(0, table_size), (table_size, data.len() as u64)]
            .into_iter()
            .enumerate()
        {
            let at = 0x18 + level * 0x18;
            header[at..at + 8].copy_from_slice(&offset.to_le_bytes());
            header[at + 8..at + 16].copy_from_slice(&size.to_le_bytes());
            header[at + 0x10..at + 0x14].copy_from_slice(&9u32.to_le_bytes());
        }
    }
    header[0x140..0x148].copy_from_slice(&UPPER.to_le_bytes());
    table.extend_from_slice(data);
    let plaintext = table;
    let mut encrypted = plaintext.clone();
    CtrKey::new(&SECTION_KEY, UPPER.to_be_bytes()).apply(0xC00, &mut encrypted);
    Section {
        plaintext,
        encrypted,
        header,
        hash_size: table_size,
    }
}

fn nca(
    content_type: u8,
    title_id: u64,
    rights_id: [u8; 16],
    section: usize,
    body: Section,
) -> Vec<u8> {
    let mut header = vec![0u8; 0xC00];
    header[0x200..0x204].copy_from_slice(b"NCA3");
    header[0x204] = 0;
    header[0x205] = content_type;
    header[0x206] = 1;
    header[0x207] = 0;
    header[0x210..0x218].copy_from_slice(&title_id.to_le_bytes());
    header[0x220] = 1;
    header[0x230..0x240].copy_from_slice(&rights_id);
    let start = 0xC00u32 / 0x200;
    let end = start + (body.encrypted.len() as u32).div_ceil(0x200);
    let at = 0x240 + section * 0x10;
    header[at..at + 4].copy_from_slice(&start.to_le_bytes());
    header[at + 4..at + 8].copy_from_slice(&end.to_le_bytes());
    let hash_at = 0x280 + section * 0x20;
    header[hash_at..hash_at + 0x20].copy_from_slice(&Sha256::digest(body.header));
    let fs_at = 0x400 + section * 0x200;
    header[fs_at..fs_at + 0x200].copy_from_slice(&body.header);
    let mut encrypted_key = SECTION_KEY;
    aes_ecb_encrypt(&KEY_AREA_KEY, &mut encrypted_key);
    header[0x320..0x330].copy_from_slice(&encrypted_key);
    aes_xts_encrypt(&HEADER_KEY, &mut header, 0x200, 0);
    let mut out = header;
    out.extend_from_slice(&body.encrypted);
    out.resize(out.len().next_multiple_of(0x200), 0);
    out
}

fn meta_nca(title_id: u64, meta_type: u8, version: u32, application_id: u64) -> Vec<u8> {
    let mut cnmt = vec![0u8; 0x30];
    cnmt[..8].copy_from_slice(&title_id.to_le_bytes());
    cnmt[8..12].copy_from_slice(&version.to_le_bytes());
    cnmt[0x0C] = meta_type;
    cnmt[0x0E..0x10].copy_from_slice(&0x10u16.to_le_bytes());
    cnmt[0x20..0x28].copy_from_slice(&application_id.to_le_bytes());
    let mut pfs = Pfs0Builder::new()
        .add_file("meta.cnmt", cnmt.len() as u64)
        .to_bytes();
    pfs.extend_from_slice(&cnmt);
    nca(1, title_id, [0; 16], 0, ivfc_section(&pfs, 3, true))
}

fn program_nca(files: &[(&str, &[u8])]) -> (Vec<u8>, Section, HashMap<String, (u64, u64)>) {
    let (image, ranges) = romfs(files);
    let section = ivfc_section(&image, 3, false);
    let nca = nca(0, BASE_ID, [0; 16], 1, Section {
        plaintext: section.plaintext.clone(),
        encrypted: section.encrypted.clone(),
        header:    section.header,
        hash_size: section.hash_size,
    });
    (nca, section, ranges)
}

fn data_nca(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (image, _) = romfs(files);
    nca(4, DLC_ID, [0; 16], 0, ivfc_section(&image, 3, false))
}

fn bktr(entries: &[Vec<u8>], total_size: u64) -> Vec<u8> {
    let mut out = vec![0u8; 0x8000];
    out[4..8].copy_from_slice(&1u32.to_le_bytes());
    out[8..0x10].copy_from_slice(&total_size.to_le_bytes());
    out[0x4004..0x4008].copy_from_slice(&(entries.len() as u32).to_le_bytes());
    out[0x4008..0x4010].copy_from_slice(&total_size.to_le_bytes());
    for (index, entry) in entries.iter().enumerate() {
        let at = 0x4010 + index * entry.len();
        out[at..at + entry.len()].copy_from_slice(entry);
    }
    out
}

fn indirect_entry(virt: u64, phys: u64, index: i32) -> Vec<u8> {
    let mut entry = Vec::new();
    entry.extend_from_slice(&virt.to_le_bytes());
    entry.extend_from_slice(&phys.to_le_bytes());
    entry.extend_from_slice(&index.to_le_bytes());
    entry
}

fn aes_entry(offset: u64, generation: u32) -> Vec<u8> {
    let mut entry = Vec::new();
    entry.extend_from_slice(&offset.to_le_bytes());
    entry.extend_from_slice(&0u32.to_le_bytes());
    entry.extend_from_slice(&generation.to_le_bytes());
    entry
}

fn update_nca(
    base: &Section,
    base_ranges: &HashMap<String, (u64, u64)>,
    files: &[(&str, &[u8])],
) -> Vec<u8> {
    let (image, ranges) = romfs(files);
    let updated = ivfc_section(&image, 4, false);
    let (base_file_offset, base_file_size) = base_ranges[CONTENT_TEST];
    let (updated_file_offset, _) = ranges[CONTENT_TEST];
    let base_start = base.hash_size + base_file_offset;
    let updated_start = updated.hash_size + updated_file_offset;
    let updated_end = updated_start + base_file_size;

    let indirect_offset = updated.plaintext.len().next_multiple_of(0x200) as u64;
    let entries = vec![
        indirect_entry(0, 0, 1),
        indirect_entry(updated_start, base_start, 0),
        indirect_entry(updated_end, updated_end, 1),
    ];
    let indirect = bktr(&entries, updated.plaintext.len() as u64);
    let aes_offset = indirect_offset + indirect.len() as u64;
    let aes = bktr(&[aes_entry(0, 1)], indirect_offset);

    let mut patch_data = updated.plaintext.clone();
    patch_data[updated_start as usize..updated_end as usize].fill(0);
    patch_data.resize(indirect_offset as usize, 0);
    let mut upper = UPPER.to_be_bytes();
    upper[4..].copy_from_slice(&1u32.to_be_bytes());
    CtrKey::new(&TITLE_KEY, upper).apply(0xC00, &mut patch_data);
    let mut tables = [indirect, aes].concat();
    CtrKey::new(&TITLE_KEY, UPPER.to_be_bytes()).apply(0xC00 + indirect_offset, &mut tables);

    let mut header = updated.header;
    header[0x100..0x108].copy_from_slice(&indirect_offset.to_le_bytes());
    header[0x108..0x110].copy_from_slice(&(0x8000u64).to_le_bytes());
    header[0x110..0x114].copy_from_slice(b"BKTR");
    header[0x114..0x118].copy_from_slice(&1u32.to_le_bytes());
    header[0x118..0x11C].copy_from_slice(&3u32.to_le_bytes());
    header[0x120..0x128].copy_from_slice(&aes_offset.to_le_bytes());
    header[0x128..0x130].copy_from_slice(&(0x8000u64).to_le_bytes());
    header[0x130..0x134].copy_from_slice(b"BKTR");
    header[0x134..0x138].copy_from_slice(&1u32.to_le_bytes());
    header[0x138..0x13C].copy_from_slice(&1u32.to_le_bytes());
    let plaintext = [patch_data, tables].concat();
    nca(0, UPDATE_ID, RIGHTS_ID, 1, Section {
        encrypted: plaintext.clone(),
        plaintext,
        header,
        hash_size: updated.hash_size,
    })
}

fn nsp(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut builder = Pfs0Builder::new();
    for (name, data) in files {
        builder.add_file(*name, data.len() as u64);
    }
    let mut out = builder.to_bytes();
    for (_, data) in files {
        out.extend_from_slice(data);
    }
    out
}

fn hfs0(files: &[(&str, Vec<u8>)]) -> (Vec<u8>, usize) {
    let mut strings = Vec::new();
    for (name, _) in files {
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
    }
    let strings_size = strings.len().next_multiple_of(0x20);
    let header_size = 0x10 + files.len() * 0x40 + strings_size;
    strings.resize(strings_size, 0);
    let mut out = vec![0u8; header_size];
    out[..4].copy_from_slice(b"HFS0");
    out[4..8].copy_from_slice(&(files.len() as u32).to_le_bytes());
    out[8..12].copy_from_slice(&(strings.len() as u32).to_le_bytes());
    let string_start = 0x10 + files.len() * 0x40;
    out[string_start..string_start + strings.len()].copy_from_slice(&strings);
    let mut name_offset = 0u32;
    for (index, (name, data)) in files.iter().enumerate() {
        if index > 0 {
            out.resize(out.len().next_multiple_of(0x200), 0);
        }
        let relative = (out.len() - header_size) as u64;
        let entry = &mut out[0x10 + index * 0x40..0x10 + (index + 1) * 0x40];
        entry[..8].copy_from_slice(&relative.to_le_bytes());
        entry[8..16].copy_from_slice(&(data.len() as u64).to_le_bytes());
        entry[16..20].copy_from_slice(&name_offset.to_le_bytes());
        let hashed = data.len().min(0x200);
        entry[20..24].copy_from_slice(&(hashed as u32).to_le_bytes());
        entry[0x20..0x40].copy_from_slice(&Sha256::digest(&data[..hashed]));
        name_offset += name.len() as u32 + 1;
        out.extend_from_slice(data);
    }
    (out, header_size)
}

fn xci(program: Vec<u8>, meta: Vec<u8>) -> Vec<u8> {
    let (secure, _) = hfs0(&[("program.nca", program), ("meta.cnmt.nca", meta)]);
    let (root, root_header_size) = hfs0(&[("secure", secure)]);
    let mut out = vec![0u8; 0x200];
    out[0x100..0x104].copy_from_slice(b"HEAD");
    out[0x130..0x138].copy_from_slice(&0x200u64.to_le_bytes());
    out[0x138..0x13C].copy_from_slice(&(root_header_size as u32).to_le_bytes());
    out[0x140..0x160].copy_from_slice(&Sha256::digest(&root[..root_header_size]));
    out.extend_from_slice(&root);
    out
}

fn write(path: &Path, data: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture parent");
    }
    fs::write(path, data).expect("write Switch fixture");
}

pub fn switch_packages(root: &Path) -> SwitchPackages {
    let base_files: &[(&str, &[u8])] = &[
        (CONTENT_TEST, b"base-map"),
        (PACK_TEST, b"base-pack"),
        ("Actor/Info/ActorInfo.product.sbyml", ACTOR_INFO),
    ];
    let actor_pack = actor_pack();
    let updated_files: &[(&str, &[u8])] = &[
        (CONTENT_TEST, b"base-map"),
        (PACK_TEST, UPDATED_PACK),
        (UPDATE_TEST, actor_pack.as_slice()),
        ("Actor/Info/ActorInfo.product.sbyml", ACTOR_INFO),
    ];
    let old_files: &[(&str, &[u8])] = &[
        (CONTENT_TEST, b"base-map"),
        (PACK_TEST, OLD_PACK),
        (UPDATE_TEST, actor_pack.as_slice()),
        ("Actor/Info/ActorInfo.product.sbyml", ACTOR_INFO),
    ];
    let dlc_files: &[(&str, &[u8])] = &[(AOC_TEST, DLC_PACK)];

    let (base_program, base_section, base_ranges) = program_nca(base_files);
    let base_meta = meta_nca(BASE_ID, 0x80, 0, UPDATE_ID);
    let base_nsp = root.join("base.nsp");
    write(
        &base_nsp,
        &nsp(&[
            ("program.nca", base_program.clone()),
            ("meta.cnmt.nca", base_meta.clone()),
        ]),
    );
    let base_xci = root.join("base.xci");
    write(&base_xci, &xci(base_program, base_meta.clone()));

    let (updated_program, ..) = program_nca(updated_files);
    let updated_nsp = root.join("updated.nsp");
    write(
        &updated_nsp,
        &nsp(&[
            ("program.nca", updated_program),
            ("meta.cnmt.nca", base_meta),
        ]),
    );

    let update_nsp = root.join("update.nsp");
    let old_update_nsp = root.join("old-update.nsp");
    for (path, files, version) in [
        (&update_nsp, updated_files, 393216),
        (&old_update_nsp, old_files, 196608),
    ] {
        let update = update_nca(&base_section, &base_ranges, files);
        let meta = meta_nca(UPDATE_ID, 0x81, version, BASE_ID);
        let mut encrypted_title_key = TITLE_KEY;
        aes_ecb_encrypt(&TITLEKEK, &mut encrypted_title_key);
        let ticket = Ticket::create(0, RightsId(RIGHTS_ID), &encrypted_title_key, vec![0; 0x100]);
        write(
            path,
            &nsp(&[
                ("program.nca", update),
                ("meta.cnmt.nca", meta),
                ("ticket.tik", ticket.to_bytes()),
            ]),
        );
    }

    let dlc_nsp = root.join("dlc.nsp");
    write(
        &dlc_nsp,
        &nsp(&[
            ("data.nca", data_nca(dlc_files)),
            ("meta.cnmt.nca", meta_nca(DLC_ID, 0x82, 0, BASE_ID)),
        ]),
    );
    let public_dlc_nsp = root.join("public-dlc.nsp");
    let (image, _) = romfs(dlc_files);
    write(
        &public_dlc_nsp,
        &nsp(&[
            (
                "data.nca",
                nca(5, DLC_ID, [0; 16], 0, ivfc_section(&image, 3, false)),
            ),
            ("meta.cnmt.nca", meta_nca(DLC_ID, 0x82, 0, BASE_ID)),
        ]),
    );

    let keys = root.join("prod.keys");
    write(
        &keys,
        format!(
            "header_key = {}\nkey_area_key_application_00 = {}\ntitlekek_00 = {}\n",
            hex::encode(HEADER_KEY),
            hex::encode(KEY_AREA_KEY),
            hex::encode(TITLEKEK),
        )
        .as_bytes(),
    );

    SwitchPackages {
        base_nsp,
        base_xci,
        updated_nsp,
        update_nsp,
        old_update_nsp,
        dlc_nsp,
        public_dlc_nsp,
        keys,
    }
}

#[cfg(test)]
mod tests {
    use libhac::romfs::RomFs;

    use super::*;

    #[test]
    fn romfs_layout_is_readable() {
        let (image, _) = romfs(&[
            (CONTENT_TEST, b"base-map"),
            (PACK_TEST, b"base-pack"),
            (UPDATE_TEST, b"lynel"),
        ]);
        let fs = RomFs::open(&image).expect("open synthetic RomFS");
        let files = fs.files().expect("walk synthetic RomFS");
        assert_eq!(files.len(), 3);
        for path in [CONTENT_TEST, PACK_TEST, UPDATE_TEST] {
            assert!(
                fs.find(path).expect("find file").is_some(),
                "missing {path}"
            );
        }
    }
}
