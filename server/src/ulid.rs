//! ULIDs for timeline nodes (M17.1): a 48-bit millisecond timestamp and 80 random
//! bits, written as 26 characters of Crockford base32 (https://github.com/ulid/spec).
//!
//! Pure: the caller supplies the time and the randomness. A node id sorts by the time
//! it was created, which is what lets a URL like `/n/:nodeId` carry no other order.
//! Nodes created in the same millisecond sort by their random bits, not by the order
//! they were made in; the tree's order is its parent links, never its ids.

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The length of every ULID.
pub const LEN: usize = 26;

const TIME_BITS: u32 = 48;
const RANDOM_BITS: u32 = 80;

/// Encode a ULID. Bits above the 48 of `unix_ms` and the 80 of `random` are
/// dropped, so every input yields a valid ULID.
pub fn encode(unix_ms: u64, random: u128) -> String {
    let time = u128::from(unix_ms) & ((1u128 << TIME_BITS) - 1);
    let random = random & ((1u128 << RANDOM_BITS) - 1);
    let value = (time << RANDOM_BITS) | random;
    // 26 characters of 5 bits are 130 bits: the first character carries only 3.
    (0..LEN)
        .map(|i| {
            let shift = 5 * (LEN - 1 - i);
            ALPHABET[((value >> shift) & 0x1f) as usize] as char
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(s: &str) -> u128 {
        s.bytes().fold(0u128, |acc, b| {
            let digit = ALPHABET.iter().position(|&a| a == b).expect("base32 digit");
            (acc << 5) | digit as u128
        })
    }

    #[test]
    fn matches_the_reference_implementation() {
        // From the ulid/javascript README: ulid(1469918176385).
        let random = decode("TSV4RRFFQ69G5FAV");
        assert_eq!(
            encode(1_469_918_176_385, random),
            "01ARYZ6S41TSV4RRFFQ69G5FAV"
        );
    }

    #[test]
    fn the_extremes() {
        assert_eq!(encode(0, 0), "00000000000000000000000000");
        assert_eq!(encode(u64::MAX, u128::MAX), "7ZZZZZZZZZZZZZZZZZZZZZZZZZ");
    }

    #[test]
    fn excess_bits_are_dropped_rather_than_spilling_into_the_time() {
        assert_eq!(encode(5, 1u128 << RANDOM_BITS), encode(5, 0));
        assert_eq!(encode(1u64 << TIME_BITS, 7), encode(0, 7));
    }

    #[test]
    fn a_later_millisecond_sorts_later_whatever_the_randomness() {
        let earlier = encode(1_700_000_000_000, u128::MAX);
        let later = encode(1_700_000_000_001, 0);
        assert!(earlier < later);
    }

    #[test]
    fn round_trips_through_decode() {
        let id = encode(1_700_000_000_123, 0xDEAD_BEEF_0123_4567_89AB);
        assert_eq!(
            decode(&id),
            (1_700_000_000_123u128 << RANDOM_BITS) | 0xDEAD_BEEF_0123_4567_89AB
        );
    }
}
