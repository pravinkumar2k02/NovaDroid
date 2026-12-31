use serde::{Deserialize, Serialize};

use crate::config::{self, ConfigFile};
use crate::paths::PortableLayout;
use crate::{Error, Result};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuntimePackage {
    pub id: String,
    /// Android version of a system image, for example "11" or "12L". Empty for tools.
    pub version: String,
    pub name: String,
    pub description: String,
    pub revision: String,
    pub url: String,
    pub size: i64,
    pub sha1: String,
    pub license_id: String,
    pub license_index: String,
    pub extract_to: String,
    pub installed_marker: String,
}

impl RuntimePackage {
    pub fn is_installed(&self, layout: &PortableLayout) -> bool {
        layout.root().join(&self.installed_marker).is_file()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RuntimeManifest {
    pub repository_base: String,
    pub components: Vec<RuntimePackage>,
    pub images: Vec<RuntimePackage>,
}

macro_rules! package_names {
    ($($extra:literal),*) => {
        &[
            "id", "version", "name", "description", "revision", "url", "size", "sha1", "licenseId", "licenseIndex",
            "extractTo", "installedMarker", $($extra),*
        ]
    };
}

impl ConfigFile for RuntimeManifest {
    const NAMES: &'static [&'static str] = package_names!("repositoryBase", "components", "images");
}

impl ConfigFile for Vec<RuntimePackage> {
    const NAMES: &'static [&'static str] = package_names!();
}

/// A version number such as 37.3.10; parts that are not given compare below zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub i64, pub i64, pub i64, pub i64);

impl Version {
    /// Two to four numbers separated by dots.
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split('.').collect();
        if !(2..=4).contains(&parts.len()) {
            return None;
        }
        let mut numbers = [-1i64; 4];
        for (slot, part) in numbers.iter_mut().zip(&parts) {
            *slot = i64::from(part.trim().parse::<u32>().ok()?);
        }
        Some(Self(numbers[0], numbers[1], numbers[2], numbers[3]))
    }
}

impl RuntimeManifest {
    /// Adds images Google has published since this release of NovaDroid.
    pub fn add(&mut self, published: &[RuntimePackage]) {
        self.images = super::merge(&self.images, published);
    }

    /// Version of the emulator engine this release installs.
    pub fn engine_version(&self) -> Version {
        self.components
            .iter()
            .find(|c| c.id == "emulator")
            .and_then(|c| Version::parse(&c.revision))
            .unwrap_or(Version(0, 0, -1, -1))
    }

    pub fn load(layout: &PortableLayout) -> Result<Self> {
        match config::load::<Self>(&layout.runtime_manifest()) {
            Some(manifest)
                if !manifest.components.is_empty()
                    && !manifest.images.is_empty()
                    && !manifest.repository_base.is_empty() =>
            {
                Ok(manifest)
            }
            _ => Err(Error::advise(
                "assets\\runtime-manifest.json is missing or damaged.",
                "Unzip the NovaDroid download again so the assets folder is complete.",
            )),
        }
    }

    /// Packages still to be fetched before the given image can run.
    pub fn missing(&self, layout: &PortableLayout, image_id: &str) -> Vec<RuntimePackage> {
        self.components
            .iter()
            .chain(self.images.iter().find(|i| i.id == image_id))
            .filter(|p| !p.is_installed(layout))
            .cloned()
            .collect()
    }
}
