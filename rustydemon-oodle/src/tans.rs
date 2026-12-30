//! Byte arrays coded with tANS: five states over one table, their bits
//! in two streams that share the body from its two ends.

use crate::bits::{LsbReader, MsbReader};
use crate::table::{symbol_ranges, unary_values, unzigzag, with_top_bit};
use crate::OodleError;

const BAD_TABLE: OodleError = OodleError::Malformed("tANS weights do not fill their table");
const BAD_STREAMS: OodleError = OodleError::Malformed("tANS streams do not fit their array");

/// The states an array is coded with, and the bytes it ends on.
const STATES: usize = 5;
/// The table's lanes: a symbol's places are dealt to them in turn.
const LANES: usize = 4;

/// What a state stands for and where it leads.
#[derive(Clone, Copy, Default)]
struct Entry {
    symbol: u8,
    /// Bits to read for the next state.
    bits: u8,
    /// The next state before those bits are added.
    base: u16,
}

/// Unpacks a body to `out_size` bytes.
pub(crate) fn decode(body: &[u8], out_size: usize) -> Result<Vec<u8>, OodleError> {
    let coded = out_size.checked_sub(STATES).ok_or(BAD_STREAMS)?;
    if body.len() < 8 {
        return Err(BAD_STREAMS);
    }
    let mut r = MsbReader::forward(body);
    if r.bit()? {
        return Err(BAD_TABLE);
    }
    let log = r.bits(2)?.saturating_add(8);
    let weights = if r.bit()? {
        read_rice(&mut r)?
    } else {
        read_sparse(&mut r, log)?
    };
    let table = build_table(&weights, log)?;
    let area = body.get(r.bytes_used()..).ok_or(BAD_STREAMS)?;

    let mut front = LsbReader::forward(area);
    let mut back = LsbReader::backward(area);
    let mut states = [0u32; STATES];
    let mut from_front = true;
    for state in &mut states {
        let r = if from_front { &mut front } else { &mut back };
        *state = r.bits(log)?;
        from_front = !from_front;
    }

    let mut out = Vec::with_capacity(out_size);
    let mut left = coded;
    let mut from_front = true;
    while left > 0 {
        let r = if from_front { &mut front } else { &mut back };
        let round = left.min(STATES);
        for state in states.iter_mut().take(round) {
            let index = usize::try_from(*state).map_err(|_| BAD_STREAMS)?;
            let entry = table.get(index).ok_or(BAD_STREAMS)?;
            out.push(entry.symbol);
            *state = u32::from(entry.base).saturating_add(r.bits(u32::from(entry.bits))?);
        }
        left = left.saturating_sub(round);
        from_front = !from_front;
    }
    for state in states {
        out.push(u8::try_from(state).map_err(|_| BAD_STREAMS)?);
    }
    if front.bytes_used().saturating_add(back.bytes_used()) != area.len() {
        return Err(BAD_STREAMS);
    }
    Ok(out)
}

/// A weight for every byte value, 0 for those the array does not use.
type Weights = [u32; 256];

fn set_weight(weights: &mut Weights, symbol: u32, weight: u32) -> Result<(), OodleError> {
    let slot = usize::try_from(symbol)
        .ok()
        .and_then(|s| weights.get_mut(s))
        .ok_or(BAD_TABLE)?;
    if *slot != 0 || weight == 0 {
        return Err(BAD_TABLE);
    }
    *slot = weight;
    Ok(())
}

/// A few symbols named one by one, each weight told as a step up from
/// the one before, and a last symbol that takes what is left.
fn read_sparse(r: &mut MsbReader, log: u32) -> Result<Weights, OodleError> {
    let states = with_top_bit(log, 0);
    let listed = r.bits(3)?.saturating_add(1);
    let width = r.bits(4)?;
    if width == 0 || width > log {
        return Err(BAD_TABLE);
    }
    let mut weights = [0u32; 256];
    let mut weight = 0u32;
    let mut total = 0u32;
    for _ in 0..listed {
        let symbol = r.bits(8)?;
        weight = weight.saturating_add(r.bits(width)?);
        set_weight(&mut weights, symbol, weight)?;
        total = total.saturating_add(weight);
    }
    let symbol = r.bits(8)?;
    let last = states.checked_sub(total).ok_or(BAD_TABLE)?;
    if last <= 1 || last < weight {
        return Err(BAD_TABLE);
    }
    set_weight(&mut weights, symbol, last)?;
    Ok(weights)
}

/// Every weight told against a running average of those before it.
fn read_rice(r: &mut MsbReader) -> Result<Weights, OodleError> {
    let q = r.bits(3)?;
    let n = usize::try_from(r.bits(8)?.saturating_add(1)).map_err(|_| BAD_TABLE)?;
    if n < 2 {
        return Err(BAD_TABLE);
    }
    let unary = unary_values(r, n)?;
    let (own, extra) = unary.split_at_checked(n).ok_or(BAD_TABLE)?;
    let symbols = symbol_ranges(r, n, extra)?;
    let mut weights = [0u32; 256];
    let mut average = 6i32;
    for (symbol, u) in symbols.into_iter().zip(own) {
        let m = q.saturating_add(*u);
        if m > 15 {
            return Err(BAD_TABLE);
        }
        let raw = with_top_bit(m, r.bits(m)?).saturating_sub(with_top_bit(q, 0));
        let mut v = i32::try_from(raw).map_err(|_| BAD_TABLE)?;
        let near = average / 4;
        let limit = near.saturating_mul(2);
        if v <= limit {
            v = near.saturating_add(unzigzag(raw));
        }
        if v < 0 {
            return Err(BAD_TABLE);
        }
        let weight = u32::try_from(v.saturating_add(1)).map_err(|_| BAD_TABLE)?;
        set_weight(&mut weights, u32::from(symbol), weight)?;
        average = average.saturating_add(v.min(limit)).saturating_sub(near);
    }
    Ok(weights)
}

/// Lays the symbols out over the states.  A symbol of weight 1 takes
/// one of the top states.  The rest of the table is four lanes, and a
/// heavier symbol's places are dealt to the lanes in turn, each lane
/// taking a run of the symbol's occurrence numbers.
fn build_table(weights: &Weights, log: u32) -> Result<Vec<Entry>, OodleError> {
    let states = with_top_bit(log, 0);
    let total = weights.iter().fold(0u32, |sum, w| sum.saturating_add(*w));
    if total != states || !(8..=11).contains(&log) {
        return Err(BAD_TABLE);
    }
    let len = usize::try_from(states).map_err(|_| BAD_TABLE)?;
    let mut table = vec![Entry::default(); len];
    let symbols = || (0..=255u8).zip(weights.iter().copied());

    let singles = symbols().filter(|(_, w)| *w == 1).count();
    let shared = len.checked_sub(singles).ok_or(BAD_TABLE)?;
    let top = table.get_mut(shared..).ok_or(BAD_TABLE)?;
    for (slot, (symbol, _)) in top.iter_mut().zip(symbols().filter(|(_, w)| *w == 1)) {
        *slot = Entry {
            symbol,
            bits: u8::try_from(log).map_err(|_| BAD_TABLE)?,
            base: 0,
        };
    }

    // Where each lane's next free state is, and where the lane ends.
    let mut next = [0usize; LANES];
    let mut ends = [0usize; LANES];
    let mut start = 0usize;
    for (lane, (next, end)) in next.iter_mut().zip(&mut ends).enumerate() {
        let size = (shared / LANES).saturating_add(usize::from(shared % LANES > lane));
        *next = start;
        start = start.saturating_add(size);
        *end = start;
    }

    let mut position = 0usize;
    for (symbol, weight) in symbols().filter(|(_, w)| *w > 1) {
        let places = usize::try_from(weight).map_err(|_| BAD_TABLE)?;
        let mut occurrence = weight;
        for lane in 0..LANES {
            // How many of this symbol's places fall in the lane: the
            // places are numbered on from the symbols before it.
            let first = (lane.wrapping_add(LANES).wrapping_sub(position % LANES)) % LANES;
            let count = places.saturating_add(LANES - 1).saturating_sub(first) / LANES;
            let (next, end) = match (next.get_mut(lane), ends.get(lane)) {
                (Some(next), Some(end)) => (next, *end),
                _ => return Err(BAD_TABLE),
            };
            for _ in 0..count {
                if *next >= end {
                    return Err(BAD_TABLE);
                }
                let bits = log.saturating_sub(occurrence.max(1).ilog2());
                let base = occurrence
                    .checked_shl(bits)
                    .and_then(|v| v.checked_sub(states))
                    .ok_or(BAD_TABLE)?;
                *table.get_mut(*next).ok_or(BAD_TABLE)? = Entry {
                    symbol,
                    bits: u8::try_from(bits).map_err(|_| BAD_TABLE)?,
                    base: u16::try_from(base).map_err(|_| BAD_TABLE)?,
                };
                *next = next.saturating_add(1);
                occurrence = occurrence.saturating_add(1);
            }
        }
        position = position.saturating_add(places);
    }
    if next != ends {
        return Err(BAD_TABLE);
    }
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn weights_of(list: &[(u8, u32)]) -> Weights {
        let mut weights = [0u32; 256];
        for (symbol, weight) in list {
            weights[usize::from(*symbol)] = *weight;
        }
        weights
    }

    #[test]
    fn singles_take_the_top_states() {
        let table = build_table(&weights_of(&[(3, 254), (9, 1), (200, 1)]), 8).unwrap();
        assert_eq!(
            (table[254].symbol, table[254].bits, table[254].base),
            (9, 8, 0)
        );
        assert_eq!(
            (table[255].symbol, table[255].bits, table[255].base),
            (200, 8, 0)
        );
        assert!(table[..254].iter().all(|e| e.symbol == 3));
    }

    #[test]
    fn a_symbol_goes_to_the_lanes_a_run_of_occurrences_each() {
        // Weights 6 and 250 over 256 states: four lanes of 64.  The
        // first symbol has places 0 to 5, so lanes 0 and 1 get two and
        // lanes 2 and 3 one: occurrences 6, 7 in lane 0, 8, 9 in lane 1,
        // 10 in lane 2 and 11 in lane 3.
        let table = build_table(&weights_of(&[(1, 6), (2, 250)]), 8).unwrap();
        let place = |state: usize| (table[state].symbol, table[state].bits, table[state].base);
        // Occurrence 6: six bits to read, base (6 << 6) - 256.
        assert_eq!(place(0), (1, 6, 128));
        assert_eq!(place(1), (1, 6, 192));
        assert_eq!(place(64), (1, 5, 0));
        assert_eq!(place(65), (1, 5, 32));
        assert_eq!(place(128), (1, 5, 64));
        assert_eq!(place(192), (1, 5, 96));
        assert_eq!(table[2].symbol, 2);
        assert_eq!(table[129].symbol, 2);
    }

    #[test]
    fn every_state_leads_to_a_state() {
        let table = build_table(&weights_of(&[(0, 100), (7, 1), (8, 923)]), 10).unwrap();
        for entry in &table {
            let reach = u32::from(entry.base) + (1u32 << entry.bits) - 1;
            assert!(reach < 1024);
        }
    }

    #[test]
    fn weights_that_do_not_fill_the_table_are_refused() {
        assert!(build_table(&weights_of(&[(1, 6), (2, 249)]), 8).is_err());
        assert!(build_table(&weights_of(&[(1, 6), (2, 251)]), 8).is_err());
        assert!(build_table(&weights_of(&[]), 8).is_err());
        assert!(build_table(&weights_of(&[(1, u32::MAX), (2, 257)]), 8).is_err());
    }

    #[test]
    fn a_short_body_or_a_short_array_is_refused() {
        assert!(decode(&[0; 7], 100).is_err());
        assert!(decode(&[0; 64], 4).is_err());
    }

    #[test]
    fn no_body_of_any_opening_bytes_panics() {
        for a in 0..=255u8 {
            for b in (0..=255u8).step_by(3) {
                for fill in [0x00, 0x5a, 0xff] {
                    let mut body = vec![fill; 40];
                    body[0] = a;
                    body[1] = b;
                    let _ = decode(&body, 60);
                }
            }
        }
    }
}
