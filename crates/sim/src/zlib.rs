use std::ffi::{c_uint, c_ulong};

const HEADER: [u8; 2] = [0x78, 0x01];
const BLOCK_MAX: usize = 65_535;
const BLOCK_HEAD: usize = 5;
const CHECKSUM: usize = 4;

#[link(name = "z")]
unsafe extern "C" {
    fn adler32(sum: c_ulong, bytes: *const u8, count: c_uint) -> c_ulong;
}

pub fn stored_size(count: usize) -> usize {
    HEADER.len() + count.div_ceil(BLOCK_MAX) * BLOCK_HEAD + count + CHECKSUM
}

pub fn store(bytes: &[u8], target: &mut [u8]) {
    assert!(!bytes.is_empty());
    assert!(target.len() == stored_size(bytes.len()));

    let (header, mut rest) = target.split_at_mut(HEADER.len());
    header.copy_from_slice(&HEADER);

    let blocks = bytes.chunks(BLOCK_MAX);
    let last = blocks.len() - 1;
    let mut sum = 1;

    for (index, block) in blocks.enumerate() {
        let count = block.len() as u16;
        let (head, tail) = rest.split_at_mut(BLOCK_HEAD);
        let (body, tail) = tail.split_at_mut(block.len());

        head[0] = u8::from(index == last);
        head[1..3].copy_from_slice(&count.to_le_bytes());
        head[3..5].copy_from_slice(&(!count).to_le_bytes());
        body.copy_from_slice(block);

        sum = unsafe { adler32(sum, block.as_ptr(), c_uint::from(count)) };
        rest = tail;
    }

    rest.copy_from_slice(&(sum as u32).to_be_bytes());
}

#[cfg(test)]
mod tests {
    use std::ffi::c_int;

    use super::*;

    #[link(name = "z")]
    unsafe extern "C" {
        fn uncompress(
            target: *mut u8,
            target_count: *mut c_ulong,
            source: *const u8,
            source_count: c_ulong,
        ) -> c_int;
    }

    #[test]
    fn zlib_reads_back_what_was_stored() {
        for count in [1, 4, BLOCK_MAX - 1, BLOCK_MAX, BLOCK_MAX + 1, 300_000] {
            let bytes: Vec<u8> = (0..count).map(|index| (index * 7 % 251) as u8).collect();
            let mut stored = vec![0; stored_size(count)];
            store(&bytes, &mut stored);

            let mut back = vec![0; count];
            let mut back_count = count as c_ulong;
            let status = unsafe {
                uncompress(
                    back.as_mut_ptr(),
                    &mut back_count,
                    stored.as_ptr(),
                    stored.len() as c_ulong,
                )
            };

            assert_eq!(status, 0);
            assert_eq!(back_count as usize, count);
            assert!(back == bytes);
        }
    }
}
