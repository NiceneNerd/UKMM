use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use uk_content::prelude::Endian;
use uk_mod::{Manifest, Meta, ModPlatform, OptionGroup, pack::ModPacker};
use uk_reader::ResourceReader;

pub mod switch;

pub struct FakeDump {
    content: PathBuf,
    update:  Option<PathBuf>,
    aoc:     Option<PathBuf>,
    endian:  Endian,
}

impl FakeDump {
    pub fn content_dir(&self) -> &Path {
        &self.content
    }

    pub fn reader(&self) -> Arc<ResourceReader> {
        Arc::new(
            ResourceReader::from_unpacked_dirs(
                Some(&self.content),
                self.update.as_ref(),
                self.aoc.as_ref(),
                self.endian,
            )
            .expect("create the fake dump reader"),
        )
    }
}

pub struct DumpBuilder {
    root:    PathBuf,
    endian:  Endian,
    content: Vec<(PathBuf, Vec<u8>)>,
    update:  Vec<(PathBuf, Vec<u8>)>,
    aoc:     Vec<(PathBuf, Vec<u8>)>,
}

impl DumpBuilder {
    pub fn new(root: impl AsRef<Path>, endian: Endian) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            endian,
            content: vec![],
            update: vec![],
            aoc: vec![],
        }
    }

    pub fn with_base_file(mut self, path: impl AsRef<Path>, data: impl Into<Vec<u8>>) -> Self {
        self.content
            .push((path.as_ref().to_path_buf(), data.into()));
        self
    }

    pub fn with_update_file(mut self, path: impl AsRef<Path>, data: impl Into<Vec<u8>>) -> Self {
        self.update.push((path.as_ref().to_path_buf(), data.into()));
        self
    }

    pub fn with_aoc_file(mut self, path: impl AsRef<Path>, data: impl Into<Vec<u8>>) -> Self {
        self.aoc.push((path.as_ref().to_path_buf(), data.into()));
        self
    }

    pub fn build(self) -> FakeDump {
        let content = self.root.join("content");
        write_file(&content, "Map/MainField/A-1/A-1.00_Clustering.sblwp", b"");
        for (path, data) in self.content {
            write_file(&content, path, &data);
        }

        let update = (!self.update.is_empty()).then(|| {
            let update = self.root.join("update");
            write_file(&update, "Actor/Pack/Enemy_Lynel_Dark.sbactorpack", b"");
            for (path, data) in self.update {
                write_file(&update, path, &data);
            }
            update
        });

        let aoc = (!self.aoc.is_empty()).then(|| {
            let aoc = self.root.join("aoc/0010");
            write_file(&aoc, "Pack/AocMainField.pack", b"");
            for (path, data) in self.aoc {
                write_file(&aoc, path, &data);
            }
            aoc
        });

        FakeDump {
            content,
            update,
            aoc,
            endian: self.endian,
        }
    }
}

pub struct ModBuilder {
    source: PathBuf,
    meta:   Meta,
}

impl ModBuilder {
    pub fn new(source: impl AsRef<Path>, name: &str, endian: Endian) -> Self {
        let mut meta = Meta::blank(ModPlatform::Specific(endian));
        meta.name = name.into();
        Self {
            source: source.as_ref().to_path_buf(),
            meta,
        }
    }

    pub fn with_meta(mut self, meta: Meta) -> Self {
        self.meta = meta;
        self
    }

    pub fn with_option_group(mut self, group: OptionGroup) -> Self {
        self.meta.options.push(group);
        self
    }

    pub fn with_file(self, path: impl AsRef<Path>, data: impl Into<Vec<u8>>) -> Self {
        write_file(&self.source, path, &data.into());
        self
    }

    pub fn pack(self, output: impl AsRef<Path>, dump: &FakeDump) -> PathBuf {
        ModPacker::new(&self.source, output.as_ref(), Some(self.meta), vec![
            dump.reader(),
        ])
        .expect("create the mod packer")
        .pack()
        .expect("pack the test mod")
    }
}

pub fn fake_dump(root: &Path) -> PathBuf {
    DumpBuilder::new(root, Endian::Big)
        .build()
        .content_dir()
        .to_path_buf()
}

pub fn mod_zip_named(dir: &Path, file_name: &str, mod_name: &str) -> PathBuf {
    let mut meta = Meta::blank(ModPlatform::Universal);
    meta.name = mod_name.into();
    let path = dir.join(file_name);
    let mut zip =
        zip::ZipWriter::new(std::fs::File::create(&path).expect("create the empty mod zip"));
    let options = zip::write::SimpleFileOptions::default();
    for (entry, body) in [
        ("meta.yml", uk_util::yaml::to_string(&meta).unwrap()),
        (
            "manifest.yml",
            uk_util::yaml::to_string(&Manifest::default()).unwrap(),
        ),
    ] {
        zip.start_file(entry, options).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    path
}

fn write_file(root: &Path, path: impl AsRef<Path>, data: &[u8]) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().expect("the fixture file has a parent"))
        .expect("create the fixture directory");
    std::fs::write(path, data).expect("write the fixture file");
}
