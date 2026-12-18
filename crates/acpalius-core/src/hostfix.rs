//! Things the server health page can put right for the administrator. The
//! panel only names which one; where files live and which commands run is the
//! daemon's own knowledge.

use serde::{Deserialize, Serialize};

use crate::validation::ValidationError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostFix {
    /// Make a swap file of this many megabytes and keep it across restarts.
    Swap { mb: u32 },
    /// Turn on user disk quotas on the disk that holds the sites.
    DiskQuota,
}

impl HostFix {
    /// What a swap file may be: more than a token one, less than a disk.
    pub const SWAP_MB: (u32, u32) = (256, 65_536);

    pub fn swap(mb: u32) -> Result<Self, ValidationError> {
        if (Self::SWAP_MB.0..=Self::SWAP_MB.1).contains(&mb) {
            Ok(Self::Swap { mb })
        } else {
            Err(ValidationError::Unsupported("swap size"))
        }
    }

    /// The name the form and the audit log use.
    pub fn name(self) -> &'static str {
        match self {
            Self::Swap { .. } => "swap",
            Self::DiskQuota => "quota",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swap_file_has_a_sensible_size() {
        assert!(HostFix::swap(2048).is_ok());
        for mb in [0, 255, 65_537, u32::MAX] {
            assert!(HostFix::swap(mb).is_err(), "{mb}");
        }
    }
}
