//! Makes bundles, for the command line tool and tests.

use perigee_types::pack::{
    BundleManifest, BundleMember, Candidate, CandidatePack, FileEntry, PackManifest,
};

use crate::hash;

pub struct PackSource {
    /// Its list of files is filled in here.
    pub manifest: PackManifest,
    pub files: Vec<(String, Vec<u8>)>,
}

/// The same sources give the same bytes, whatever order they come in.
pub fn bundle(entry: &str, sources: Vec<PackSource>) -> Candidate {
    let mut packs: Vec<_> = sources.into_iter().map(PackSource::seal).collect();
    packs.sort_by(|(a, _), (b, _)| a.id.cmp(&b.id));
    let (members, packs) = packs.into_iter().unzip();
    let manifest = BundleManifest {
        entry: entry.to_owned(),
        packs: members,
    };
    Candidate {
        manifest: manifest.encode(),
        packs,
    }
}

impl PackSource {
    fn seal(mut self) -> (BundleMember, CandidatePack) {
        self.files.sort();
        let entry = |(path, bytes): &(String, Vec<u8>)| FileEntry {
            path: path.clone(),
            hash: hash(bytes),
            size: bytes.len() as u32,
        };
        self.manifest.files = self.files.iter().map(entry).collect();
        let manifest = self.manifest.encode();
        let member = BundleMember {
            id: self.manifest.id,
            hash: hash(&manifest),
        };
        let files = self.files;
        (member, CandidatePack { manifest, files })
    }
}
