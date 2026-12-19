use mousepointer::cursor_codec::{parse_ani, parse_cur_entries, rewrite_cur_hotspot_bytes};
use mousepointer::cursor_apply::{cursor_size_level, normalize_cursor_size};
use proptest::prelude::*;

proptest! {
    #[test]
    fn malformed_container_bytes_never_panic(
        prefix in prop_oneof![Just(b"RIFF".to_vec()), Just(vec![0, 0, 2, 0])],
        tail in proptest::collection::vec(any::<u8>(), 0..1024),
    ) {
        let bytes = [prefix, tail].concat();
        let _ = parse_ani(&bytes);
        let _ = parse_cur_entries(&bytes);
    }

    #[test]
    fn cursor_hotspot_rewrite_is_idempotent_and_preserves_payload(
        dimensions in proptest::collection::vec((1u16..=256, 1u16..=256), 1..16),
        x in -1.0f64..2.0,
        y in -1.0f64..2.0,
    ) {
        let mut bytes = Vec::from([0, 0, 2, 0]);
        bytes.extend_from_slice(&(dimensions.len() as u16).to_le_bytes());
        let start = 6 + 16 * dimensions.len();
        for (index, (width, height)) in dimensions.iter().copied().enumerate() {
            bytes.extend_from_slice(&[width as u8, height as u8, 0, 0]);
            bytes.extend_from_slice(&[0; 4]);
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.extend_from_slice(&((start + index) as u32).to_le_bytes());
        }
        bytes.extend(0..dimensions.len() as u8);
        let rewritten = rewrite_cur_hotspot_bytes(&bytes, (x, y)).unwrap();
        let twice = rewrite_cur_hotspot_bytes(&rewritten, (x, y)).unwrap();
        prop_assert_eq!(&rewritten, &twice);
        prop_assert_eq!(&rewritten[start..], &bytes[start..]);
        for entry in parse_cur_entries(&rewritten).unwrap() {
            prop_assert!(entry.hotspot_x < entry.width);
            prop_assert!(entry.hotspot_y < entry.height);
        }
    }

    #[test]
    fn cursor_size_keeps_requested_pixels_and_validates_the_windows_level(
        size in 1u32..=256,
    ) {
        prop_assert_eq!(normalize_cursor_size(Some(size), 48), size);
        prop_assert!((1..=15).contains(&cursor_size_level(Some(size))));
    }
}
