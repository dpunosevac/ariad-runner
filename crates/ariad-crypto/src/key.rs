use std::collections::BTreeMap;
use std::fmt;

/// Length of an organization content key in bytes.
pub const KEY_LEN: usize = 32;

/// An organization content key: the AES-256-GCM key envelopes are sealed
/// with. Its bytes never leave the device in clear.
#[derive(Clone, PartialEq, Eq)]
pub struct ContentKey([u8; KEY_LEN]);

impl ContentKey {
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> ContentKey {
        ContentKey(bytes)
    }

    pub fn generate() -> ContentKey {
        let mut k = [0u8; KEY_LEN];
        rand::fill(&mut k[..]);
        ContentKey(k)
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl fmt::Debug for ContentKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ContentKey(..)")
    }
}

/// The content key versions a device holds. New envelopes are sealed with the
/// highest version; older versions stay to open history sealed before a
/// rotation.
#[derive(Clone, Debug)]
pub struct Keyring {
    keys: BTreeMap<u32, ContentKey>,
}

impl Keyring {
    pub fn new(version: u32, key: ContentKey) -> Keyring {
        Keyring {
            keys: BTreeMap::from([(version, key)]),
        }
    }

    /// Adds or replaces the key for `version`. A version above every other
    /// becomes the one new envelopes are sealed with.
    pub fn insert(&mut self, version: u32, key: ContentKey) {
        self.keys.insert(version, key);
    }

    pub fn get(&self, version: u32) -> Option<&ContentKey> {
        self.keys.get(&version)
    }

    /// The version and key new envelopes are sealed with.
    pub fn current(&self) -> (u32, &ContentKey) {
        let (v, k) = self
            .keys
            .last_key_value()
            .expect("a keyring always holds a key");
        (*v, k)
    }

    pub fn versions(&self) -> impl Iterator<Item = u32> + '_ {
        self.keys.keys().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_is_highest_version() {
        let mut ring = Keyring::new(3, ContentKey::from_bytes([3; 32]));
        ring.insert(1, ContentKey::from_bytes([1; 32]));
        assert_eq!(ring.current().0, 3);
        ring.insert(4, ContentKey::from_bytes([4; 32]));
        assert_eq!(ring.current(), (4, &ContentKey::from_bytes([4; 32])));
        assert_eq!(ring.versions().collect::<Vec<_>>(), [1, 3, 4]);
    }

    #[test]
    fn debug_hides_key() {
        assert_eq!(
            format!("{:?}", ContentKey::from_bytes([7; 32])),
            "ContentKey(..)"
        );
    }
}
