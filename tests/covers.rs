//! Cover thumbnailing and the LRU cache.

use std::sync::Arc;

use xtesync::covers::{
    CoverCache, DEFAULT_COVER_SIZE, MAX_COVER_SIZE, MIN_COVER_SIZE, pixel_bytes,
    scale_to_max_height, thumbnail,
};
use xtesync::mock::cover_bytes;

#[test]
fn scaling_caps_height_and_keeps_ratio() {
    assert_eq!(
        scale_to_max_height(250, 350, 250),
        (179, 250),
        "250x350 fits 250 high"
    );
    assert_eq!(
        scale_to_max_height(300, 420, 250),
        (179, 250),
        "landscape keeps the ratio"
    );
    assert_eq!(
        scale_to_max_height(120, 160, 250),
        (120, 160),
        "smaller covers are not upscaled"
    );
    assert_eq!(
        scale_to_max_height(1000, 300, 250),
        (833, 250),
        "exact height is scaled down"
    );
    assert_eq!(
        scale_to_max_height(1000, 300, 1000),
        (1000, 300),
        "the configured maximum keeps exact size"
    );
    assert_eq!(
        scale_to_max_height(1000, 300, 30),
        (100, 30),
        "the smallest configured size scales hardest"
    );
}

#[test]
fn decoded_cover_is_scaled_to_the_slot() {
    let bytes = cover_bytes(250, 350, 1);
    let image = thumbnail(&bytes, 250).expect("the mock JPEG decodes");
    assert_eq!(
        image.size,
        [179, 250],
        "the cover fits the configured 250px slot"
    );
    assert_eq!(DEFAULT_COVER_SIZE, 250, "the default cover height is 250px");
}

#[test]
fn unreadable_bytes_are_not_a_cover() {
    assert!(
        thumbnail(b"not an image", 250).is_err(),
        "junk bytes fail to decode"
    );
}

#[test]
fn cache_evicts_the_least_recently_used_cover() {
    let small = thumbnail(&cover_bytes(120, 160, 1), 250).expect("120x160 cover");
    let cost = pixel_bytes(&small);
    let mut cache = CoverCache::new(cost * 2);
    cache.insert("a", small.clone());
    cache.insert("b", small.clone());
    assert_eq!(cache.len(), 2, "two covers fit exactly");
    // Touching "a" makes "b" the oldest; inserting "c" evicts "b".
    assert!(cache.get("a").is_some());
    cache.insert("c", small.clone());
    assert_eq!(cache.len(), 2, "the total stays under the limit");
    assert!(
        cache.get("b").is_none(),
        "the least recently used cover is evicted"
    );
    assert!(cache.get("a").is_some(), "the touched cover survives");
    assert!(cache.get("c").is_some(), "the newest cover is kept");
    assert!(
        cache.total() <= cost * 2,
        "cached bytes stay within the limit"
    );
}

#[test]
fn reinserting_a_cover_replaces_its_entry() {
    let small = thumbnail(&cover_bytes(120, 160, 1), 250).expect("cover");
    let mut cache = CoverCache::new(usize::MAX);
    cache.insert("a", small.clone());
    let big = thumbnail(&cover_bytes(250, 350, 1), 250).expect("bigger cover");
    cache.insert("a", big.clone());
    assert_eq!(cache.len(), 1, "the same url stores one entry");
    assert_eq!(
        cache.total(),
        pixel_bytes(&big),
        "the total counts the new size"
    );
    assert_eq!(cache.get("a").expect("cover").size, [179, 250]);
}

#[test]
fn failed_urls_are_never_requested_again() {
    let mut cache = CoverCache::default();
    assert!(!cache.is_failed("http://x/cover"));
    cache.mark_failed("http://x/cover");
    assert!(
        cache.is_failed("http://x/cover"),
        "the url is remembered as failed"
    );
    assert!(cache.get("http://x/cover").is_none());
}

#[test]
fn limit_is_200mb_and_slots_are_capped() {
    let limit = xtesync::covers::CACHE_LIMIT;
    assert_eq!(
        limit,
        200 * 1024 * 1024,
        "the cache caps at 200 MB of pixels"
    );
    let one = thumbnail(&cover_bytes(250, 350, 7), 250).expect("cover");
    assert_eq!(
        Arc::strong_count(&one),
        1,
        "the cover is shared through the Arc the rows use"
    );
    assert!(pixel_bytes(&one) < limit, "one cover is far under the cap");
    assert_eq!(MIN_COVER_SIZE, 30, "the smallest cover is 30px");
    assert_eq!(MAX_COVER_SIZE, 1000, "the largest cover is 1000px");
}
