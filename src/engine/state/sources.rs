//! The download addresses, list hosts and larp repository the person added, kept apart from the
//! signed list.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::engine::list;

/// A part of the list whose addresses the person may add to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourcePart {
    Larp,
    Proton,
    Umu,
    Runtime,
    Sdl3,
    D3dCompiler,
}

/// Why a source setting was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    #[error("the address \"{0}\" is not a plain https address")]
    Address(String),
    #[error(
        "the list host \"{0}\" is not an https address ending in / or a Tangled or GitFlic list address"
    )]
    Host(String),
    #[error("the repository \"{0}\" is not an https address like https://host/owner/name")]
    Repository(String),
}

/// The person's own sources, in the order tried; every list starts empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    larp: Vec<String>,
    proton: Vec<String>,
    umu: Vec<String>,
    runtime: Vec<String>,
    sdl3: Vec<String>,
    d3dcompiler: Vec<String>,
    hosts: Vec<String>,
    larp_repository: Option<String>,
    /// Settings a newer launcher wrote; this one keeps them as they are.
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

impl Sources {
    /// Adds an address for `part` if it is a plain `https://` address.
    ///
    /// # Errors
    ///
    /// [`SourceError::Address`] when `address` is not one the signed list accepts.
    pub fn add_address(&mut self, part: SourcePart, address: &str) -> Result<(), SourceError> {
        if !list::is_address(address) {
            return Err(SourceError::Address(list::excerpt(address)));
        }
        self.addresses_mut(part).push(address.to_owned());
        Ok(())
    }

    /// The stored addresses of `part`, in the order added.
    pub fn addresses(&self, part: SourcePart) -> &[String] {
        match part {
            SourcePart::Larp => &self.larp,
            SourcePart::Proton => &self.proton,
            SourcePart::Umu => &self.umu,
            SourcePart::Runtime => &self.runtime,
            SourcePart::Sdl3 => &self.sdl3,
            SourcePart::D3dCompiler => &self.d3dcompiler,
        }
    }

    /// The stored addresses of `part` that may reach a download, in the order added.
    pub fn valid_addresses(&self, part: SourcePart) -> impl Iterator<Item = &str> + '_ {
        self.addresses(part)
            .iter()
            .filter_map(|address| list::is_address(address.as_str()).then_some(address.as_str()))
    }

    /// Removes the first address of `part` equal to `address`, when it is there.
    pub fn remove_address(&mut self, part: SourcePart, address: &str) -> Option<String> {
        let addresses = self.addresses_mut(part);
        let index = addresses.iter().position(|stored| stored == address)?;
        Some(addresses.remove(index))
    }

    /// Adds a list host if it is one the signed list accepts.
    ///
    /// # Errors
    ///
    /// [`SourceError::Host`] when `host` is not such an address.
    pub fn add_host(&mut self, host: &str) -> Result<(), SourceError> {
        if !list::is_host_base(host) {
            return Err(SourceError::Host(list::excerpt(host)));
        }
        self.hosts.push(host.to_owned());
        Ok(())
    }

    /// The stored list hosts, in the order added.
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    /// The stored list hosts that may be asked, in the order added.
    pub fn valid_hosts(&self) -> impl Iterator<Item = &str> + '_ {
        self.hosts
            .iter()
            .filter_map(|host| list::is_host_base(host.as_str()).then_some(host.as_str()))
    }

    /// Removes the first list host equal to `host`, when it is there.
    pub fn remove_host(&mut self, host: &str) -> Option<String> {
        let index = self.hosts.iter().position(|stored| stored == host)?;
        Some(self.hosts.remove(index))
    }

    /// Sets the larp repository the person chose, if it is a repository link.
    ///
    /// # Errors
    ///
    /// [`SourceError::Repository`] when `link` is not such a repository.
    pub fn set_larp_repository(&mut self, link: &str) -> Result<(), SourceError> {
        if !list::is_repository_link(link) {
            return Err(SourceError::Repository(list::excerpt(link)));
        }
        self.larp_repository = Some(link.to_owned());
        Ok(())
    }

    pub fn clear_larp_repository(&mut self) {
        self.larp_repository = None;
    }

    pub fn larp_repository(&self) -> Option<&str> {
        self.larp_repository.as_deref()
    }

    /// The stored larp repository link, when it names a repository: a value this launcher would
    /// not add, or one a newer launcher wrote another way, is skipped as the other stored sources
    /// are.
    pub fn valid_larp_repository(&self) -> Option<&str> {
        self.larp_repository
            .as_deref()
            .filter(|link| list::is_repository_link(link))
    }

    /// Every address, list host and repository link the person added, usable or not.
    pub fn every_address(&self) -> impl Iterator<Item = &str> + '_ {
        [
            &self.larp,
            &self.proton,
            &self.umu,
            &self.runtime,
            &self.sdl3,
            &self.d3dcompiler,
            &self.hosts,
        ]
        .into_iter()
        .flatten()
        .chain(&self.larp_repository)
        .map(String::as_str)
    }

    /// Returns every known source to its recommended empty value; fields a newer launcher wrote
    /// stay.
    pub fn clear(&mut self) {
        self.larp.clear();
        self.proton.clear();
        self.umu.clear();
        self.runtime.clear();
        self.sdl3.clear();
        self.d3dcompiler.clear();
        self.hosts.clear();
        self.larp_repository = None;
    }

    /// Whether the person added no address, list host or larp repository.
    pub fn is_recommended(&self) -> bool {
        self.larp.is_empty()
            && self.proton.is_empty()
            && self.umu.is_empty()
            && self.runtime.is_empty()
            && self.sdl3.is_empty()
            && self.d3dcompiler.is_empty()
            && self.hosts.is_empty()
            && self.larp_repository.is_none()
    }

    fn addresses_mut(&mut self, part: SourcePart) -> &mut Vec<String> {
        match part {
            SourcePart::Larp => &mut self.larp,
            SourcePart::Proton => &mut self.proton,
            SourcePart::Umu => &mut self.umu,
            SourcePart::Runtime => &mut self.runtime,
            SourcePart::Sdl3 => &mut self.sdl3,
            SourcePart::D3dCompiler => &mut self.d3dcompiler,
        }
    }
}
