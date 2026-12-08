//! Single source of truth for KosmOS release identity.

// Der Winter ist die perfekte Jahreszeit um seine Hände an der schmelzenden CPU
// durch das krank unoptimierte selbstgeschriebene Betriebssystem zu wärmen.

pub const MAJOR: u32 = 9;
pub const MINOR: u32 = 2;
pub const PATCH: u32 = 5;
pub const TEXT: &str = "9.2.5";
pub const BUILD_LABEL: &str = "EDT cache fix / Media preview / Cleanup";
pub const IMAGE_TAG: u32 = (MAJOR << 24) | (MINOR << 16) | PATCH;
#[cfg(test)] mod tests {
    #[test] fn tag_matches_release() { assert_eq!(super::IMAGE_TAG, 0x09020005); }
}
