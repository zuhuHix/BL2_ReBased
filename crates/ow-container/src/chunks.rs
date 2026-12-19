//! Owner: lane W1-LZO.
//! The two container forms of BL2's packages, ported from `src/container.cpp` with the same checks in the same order:
//!
//! - **Fully compressed** ([`decode_container`]): tag, block size, compressed size, decoded size, then one
//!   (compressed, decoded) size pair per block, then the blocks, each one LZO1X stream.
//! - **Partially compressed** ([`decode_partial`]): an uncompressed 832/46 package summary whose flags carry the
//!   compressed bit and whose compression table (codec 2) lists chunks; each chunk is a fully compressed container
//!   stored elsewhere in the file. The decoded package is the bytes before the first chunk's destination followed by
//!   the decoded chunks, which must be contiguous.
//!
//! The offsets of the summary walk are the C++ reader's (`container.cpp:28-34`), not re-derived here. The limits
//! (512 MiB decoded, block size 4 KiB to 1 MiB, a power of two) are the C++ code's research limits, kept unchanged:
//! "raise only with corpus evidence".

use std::num::NonZeroUsize;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{ContainerError, lzo};

/// The UE3 package tag, the first word of a package and of a container.
pub const PACKAGE_TAG: u32 = 0x9E2A_83C1;
/// File version 832, licensee 46: the word after the tag in a BL2 package (a container has its block size there).
pub const BL2_VERSION_WORD: u32 = 832 | (46 << 16);
/// The summary flag that marks a partially compressed package.
const COMPRESSED_FLAG: u32 = 0x0200_0000;
/// Compression codec 2 (LZO) in the partial table; the only codec read.
const CODEC_LZO: u32 = 2;
/// The C++ reader's research limit on a decoded size (`container.cpp`).
const DECODED_LIMIT: usize = 512 * 1024 * 1024;
/// The smallest destination of a package's first compressed chunk: the C++ check (`dest < 48`).
const FIRST_CHUNK_MIN_DEST: usize = 48;
/// Minimum block count to fan out across scoped worker threads (keeps tiny synthetic fixtures zero-overhead).
const PARALLEL_MIN_BLOCKS: usize = 4;
/// Minimum decoded byte volume to fan out when a container has at least two blocks (e.g. two 128 KiB blocks).
const PARALLEL_MIN_BYTES: usize = 256 * 1024;

/// A single validated LZO1X block ready to decompress into its disjoint output slice.
#[derive(Debug, Clone, Copy)]
struct BlockTask {
    /// Byte offset of the compressed LZO stream inside the top-level `input`.
    input_start: usize,
    /// Byte length of the compressed LZO stream.
    input_len: usize,
    /// Byte length of the uncompressed block output.
    output_len: usize,
    /// Base offset added to `LzoError::at` when reporting `ContainerError::Lzo`: equals `input_start` for a
    /// standalone container, or the chunk-relative offset for a partial-compression chunk.
    err_offset: usize,
    /// Partial-compression table `(entry_index, chunk_file_offset)` when this block belongs to a partial chunk,
    /// or `None` for a standalone container.
    partial_chunk: Option<(usize, usize)>,
}

/// Reads the little-endian word at `offset`, refusing a read past the end.
pub(crate) fn word(data: &[u8], offset: usize) -> Result<u32, ContainerError> {
    match offset.checked_add(4).and_then(|end| data.get(offset..end)) {
        Some(b) => Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
        None => Err(ContainerError::Truncated {
            at: offset.min(data.len()),
            need: offset.saturating_add(4) - data.len(),
        }),
    }
}

fn header(reason: &'static str) -> ContainerError {
    ContainerError::BadHeader { reason }
}

/// Validates a fully compressed container header and block table, appending one [`BlockTask`] per block to `tasks`
/// and returning the container's total decoded byte length. All header, size, bounds, and total checks run before any
/// output allocation or decompression.
fn parse_container_into_tasks(
    chunk: &[u8],
    chunk_base: usize,
    partial_chunk: Option<(usize, usize)>,
    tasks: &mut Vec<BlockTask>,
) -> Result<usize, ContainerError> {
    let block = word(chunk, 4)? as usize;
    if !(4096..=1024 * 1024).contains(&block) || !block.is_power_of_two() {
        return Err(header(
            "unsupported package version or container block size",
        ));
    }
    let compressed = word(chunk, 8)? as usize;
    let decoded = word(chunk, 12)? as usize;
    // Bound the allocation before trusting the file's counts.
    if decoded == 0 || decoded > DECODED_LIMIT {
        return Err(header(
            "decoded size is zero or over the 512 MiB research limit",
        ));
    }
    let blocks = decoded.div_ceil(block);
    // `decoded <= DECODED_LIMIT` (512 MiB) and `block >= 4096`, so `blocks <= 131_072` and `start <= 1_048_592`.
    let start = 16 + blocks * 8;
    if start > chunk.len() {
        return Err(ContainerError::Truncated {
            at: chunk.len(),
            need: start - chunk.len(),
        });
    }
    if compressed != chunk.len() - start {
        return Err(header(
            "compressed size differs from the bytes after the block table",
        ));
    }

    // Check every block's sizes before decoding any of them. `blocks` is bounded by `chunk.len() / 8`.
    tasks.reserve(blocks);
    let (mut total_compressed, mut total_decoded) = (0usize, 0usize);
    for i in 0..blocks {
        let c = word(chunk, 16 + i * 8)? as usize;
        let u = word(chunk, 20 + i * 8)? as usize;
        let expected = if i + 1 == blocks {
            decoded - total_decoded
        } else {
            block
        };
        if c == 0 || c > compressed - total_compressed {
            return Err(ContainerError::BadChunk {
                index: i,
                reason: "compressed size is zero or past the data",
            });
        }
        if u == 0 || u != expected {
            return Err(ContainerError::BadChunk {
                index: i,
                reason: "decoded size is not the block size (or the remainder for the last block)",
            });
        }
        let in_offset = start + total_compressed;
        total_compressed += c;
        total_decoded += u;
        tasks.push(BlockTask {
            input_start: chunk_base + in_offset,
            input_len: c,
            output_len: u,
            err_offset: in_offset,
            partial_chunk,
        });
    }
    if total_compressed != compressed || total_decoded != decoded {
        return Err(ContainerError::BadChunk {
            index: blocks - 1,
            reason: "block sizes do not add up to the container's sizes",
        });
    }

    Ok(decoded)
}

fn decompress_one(input: &[u8], task: &BlockTask, out: &mut [u8]) -> Result<(), ContainerError> {
    let src = &input[task.input_start..task.input_start + task.input_len];
    lzo::decompress_into(src, out).map_err(|e| {
        let lzo_err = ContainerError::Lzo {
            at: task.err_offset + e.at,
            reason: e.reason,
        };
        match task.partial_chunk {
            Some((index, at)) => ContainerError::InPartialChunk {
                index,
                at,
                error: Box::new(lzo_err),
            },
            None => lzo_err,
        }
    })
}

fn parallel_worker_count(num_tasks: usize, total_bytes: usize) -> usize {
    if num_tasks < 2 || (num_tasks < PARALLEL_MIN_BLOCKS && total_bytes < PARALLEL_MIN_BYTES) {
        return 1;
    }
    let available = std::thread::available_parallelism()
        .map(NonZeroUsize::get)
        .unwrap_or(1);
    num_tasks.min(available).max(1)
}

fn decompress_tasks_sequential(
    input: &[u8],
    tasks: &[BlockTask],
    mut output: &mut [u8],
) -> Result<(), ContainerError> {
    for task in tasks {
        let (head, tail) = output.split_at_mut(task.output_len);
        decompress_one(input, task, head)?;
        output = tail;
    }
    debug_assert!(output.is_empty());
    Ok(())
}

/// Decompresses all validated `tasks` into disjoint spans of `output` using up to `workers` threads via
/// `std::thread::scope`. When multiple tasks fail, always returns the error for the lowest task index (matching
/// sequential chunk/block order).
fn decompress_tasks_with_workers(
    input: &[u8],
    tasks: &[BlockTask],
    output: &mut [u8],
    workers: usize,
) -> Result<(), ContainerError> {
    debug_assert_eq!(
        tasks.iter().map(|t| t.output_len).sum::<usize>(),
        output.len()
    );
    let workers = workers.min(tasks.len());
    if workers <= 1 {
        return decompress_tasks_sequential(input, tasks, output);
    }

    struct WorkQueue<'a> {
        next: usize,
        remaining_out: &'a mut [u8],
    }

    let queue = Mutex::new(WorkQueue {
        next: 0,
        remaining_out: output,
    });
    // Lowest failing task index observed so far. Because tasks are dispensed in strictly ascending index order,
    // no task with index <= the true minimum failing index can ever be skipped by `q.next >= earliest_err`.
    let earliest_err = AtomicUsize::new(usize::MAX);

    let run_worker = || -> Option<(usize, ContainerError)> {
        loop {
            let (idx, out_slice) = {
                let mut q = queue.lock().unwrap_or_else(|e| e.into_inner());
                if q.next >= tasks.len() || q.next >= earliest_err.load(Ordering::Relaxed) {
                    return None;
                }
                let idx = q.next;
                q.next += 1;
                let len = tasks[idx].output_len;
                let remaining = std::mem::take(&mut q.remaining_out);
                let (head, tail) = remaining.split_at_mut(len);
                q.remaining_out = tail;
                (idx, head)
            };
            if let Err(err) = decompress_one(input, &tasks[idx], out_slice) {
                earliest_err.fetch_min(idx, Ordering::Relaxed);
                // Indices dispensed to this worker are strictly ascending, so this is its lowest-index error and
                // any remaining unpopped index in the queue is strictly greater than `idx`.
                return Some((idx, err));
            }
        }
    };

    let first_error = std::thread::scope(|scope| {
        let handles: Vec<_> = (1..workers).map(|_| scope.spawn(run_worker)).collect();
        let mut best = run_worker();
        for handle in handles {
            let worker_err = handle
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e));
            if let Some((idx, err)) = worker_err
                && best.as_ref().is_none_or(|(best_idx, _)| idx < *best_idx)
            {
                best = Some((idx, err));
            }
        }
        best
    });

    match first_error {
        Some((_, err)) => Err(err),
        None => {
            debug_assert!(
                queue
                    .into_inner()
                    .unwrap_or_else(|e| e.into_inner())
                    .remaining_out
                    .is_empty()
            );
            Ok(())
        }
    }
}

fn decode_container_impl(
    input: &[u8],
    workers_override: Option<usize>,
) -> Result<Vec<u8>, ContainerError> {
    let mut tasks = Vec::new();
    let decoded = parse_container_into_tasks(input, 0, None, &mut tasks)?;
    let mut output = vec![0u8; decoded];
    let workers =
        workers_override.unwrap_or_else(|| parallel_worker_count(tasks.len(), output.len()));
    decompress_tasks_with_workers(input, &tasks, &mut output, workers)?;
    Ok(output)
}

/// Decodes a fully compressed container (the tag is already checked by the caller).
pub fn decode_container(input: &[u8]) -> Result<Vec<u8>, ContainerError> {
    decode_container_impl(input, None)
}

fn decode_partial_impl(
    input: &[u8],
    workers_override: Option<usize>,
) -> Result<Vec<u8>, ContainerError> {
    // Summary: tag, version, total header size, then the folder name (an FString: a negative length counts UTF-16
    // units), then the package flags.
    let length = i64::from(word(input, 12)? as i32);
    let string_bytes = if length < 0 {
        length.unsigned_abs() * 2
    } else {
        length.unsigned_abs()
    };
    let need_end = 16u64 + string_bytes;
    if need_end > input.len() as u64 {
        return Err(ContainerError::Truncated {
            at: input.len(),
            need: usize::try_from(need_end - input.len() as u64).unwrap_or(usize::MAX),
        });
    }
    let flags_at = need_end as usize;
    if word(input, flags_at)? & COMPRESSED_FLAG == 0 {
        return Ok(input.to_vec());
    }

    // BL2 832/46 summary after the flags: the name, export and import tables, the dependency and GUID-table fields
    // (24 + 20 bytes), the GUID (16), then the generations (three words each), engine and cooker versions (8), and
    // the compression codec and chunk count. Offsets from container.cpp:28-34.
    let mut cursor = flags_at + 4 + 24 + 20 + 16;
    let generations = word(input, cursor)? as usize;
    cursor += 4;
    if generations > input.len() / 12 {
        return Err(ContainerError::BadPartialTable {
            reason: "generation count larger than the file allows",
        });
    }
    cursor += generations * 12 + 8;
    let codec = word(input, cursor)?;
    let count = word(input, cursor + 4)? as usize;
    cursor += 8;
    if codec != CODEC_LZO || count == 0 || count > (input.len() - cursor.min(input.len())) / 16 {
        return Err(ContainerError::BadPartialTable {
            reason: "unsupported codec or invalid chunk count",
        });
    }

    // Validate every partial table entry and nested chunk container header/block table upfront before allocating the
    // full output buffer or spawning worker threads.
    let mut first_dest = 0usize;
    let (mut previous_end, mut previous_disk_end) = (0usize, cursor + count * 16);
    let mut tasks = Vec::new();
    for i in 0..count {
        let at = cursor + i * 16;
        let dest = word(input, at)? as usize;
        let size = word(input, at + 4)? as usize;
        let source = word(input, at + 8)? as usize;
        let stored = word(input, at + 12)? as usize;
        if size == 0
            || dest > DECODED_LIMIT
            || size > DECODED_LIMIT - dest
            || source < previous_disk_end
            || source > input.len()
            || stored > input.len() - source
            || (i > 0 && dest != previous_end)
            || (i == 0 && (dest < FIRST_CHUNK_MIN_DEST || dest > source))
        {
            return Err(ContainerError::BadPartialTable {
                reason: "invalid chunk bounds",
            });
        }
        if i == 0 {
            first_dest = dest;
        }
        let chunk = &input[source..source + stored];
        // Errors inside the chunk are in its own coordinates; name the table entry and the chunk's file offset.
        let in_chunk = |error| ContainerError::InPartialChunk {
            index: i,
            at: source,
            error: Box::new(error),
        };
        if word(chunk, 4).map_err(in_chunk)? == BL2_VERSION_WORD {
            return Err(ContainerError::BadPartialTable {
                reason: "chunk is a package, not a container",
            });
        }
        if word(chunk, 0).map_err(in_chunk)? != PACKAGE_TAG {
            return Err(in_chunk(ContainerError::BadMagic));
        }
        let decoded_len = parse_container_into_tasks(chunk, source, Some((i, source)), &mut tasks)
            .map_err(in_chunk)?;
        if decoded_len != size {
            return Err(ContainerError::BadPartialTable {
                reason: "chunk decoded size differs from the table",
            });
        }
        previous_end = dest + size;
        previous_disk_end = source + stored;
    }
    if previous_disk_end != input.len() {
        return Err(ContainerError::TrailingPartialBytes);
    }

    let mut output = vec![0u8; previous_end];
    output[..first_dest].copy_from_slice(&input[..first_dest]);
    let body = &mut output[first_dest..];
    let workers =
        workers_override.unwrap_or_else(|| parallel_worker_count(tasks.len(), body.len()));
    decompress_tasks_with_workers(input, &tasks, body, workers)?;
    Ok(output)
}

/// Decodes a BL2 package (tag and 832/46 checked by the caller). A package without the compressed flag is returned
/// unchanged; one with it is read through its partial compression table.
pub fn decode_partial(input: &[u8]) -> Result<Vec<u8>, ContainerError> {
    decode_partial_impl(input, None)
}

#[cfg(test)]
mod tests {
    //! Re-expressed from `tests/package_test.py` (its `container()` helper, the compressed cases and the partial case
    //! of lines 64-79). Every byte is invented (AGENTS.md rule 9); the package is the test's 125-byte synthetic one.
    use super::*;
    use crate::decode_package;

    fn pack(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn put(bytes: &mut [u8], offset: usize, value: u32) {
        bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn name_table() -> Vec<u8> {
        [pack(&[5]), b"None\0".to_vec(), vec![0; 8]].concat()
    }
    fn imp() -> Vec<u8> {
        pack(&[0; 7])
    }
    fn exp() -> Vec<u8> {
        pack(&[
            0xFFFF_FFFF,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            161,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ])
    }

    /// package_test.py's `valid`: an uncompressed 832/46 package with one name, import and export.
    fn valid() -> Vec<u8> {
        let header = pack(&[
            PACKAGE_TAG,
            BL2_VERSION_WORD,
            48,
            0,
            0,
            1,
            48,
            1,
            93,
            1,
            65,
            0,
        ]);
        [header, name_table(), imp(), exp()].concat()
    }

    /// package_test.py's `container()`: literal-only LZO1X blocks with end markers.
    fn container(data: &[u8], block: usize) -> Vec<u8> {
        let mut streams = Vec::new();
        let mut sizes = Vec::new();
        for chunk in data.chunks(block) {
            assert!(chunk.len() >= 4);
            let mut s = if chunk.len() <= 238 {
                vec![17 + chunk.len() as u8]
            } else {
                let rest = chunk.len() - 19;
                let mut p = vec![0u8; 1 + rest / 255];
                p.push((rest % 255) as u8 + 1);
                p
            };
            s.extend_from_slice(chunk);
            s.extend_from_slice(&[0x11, 0, 0]);
            sizes.extend([s.len() as u32, chunk.len() as u32]);
            streams.extend(s);
        }
        let mut out = pack(&[
            PACKAGE_TAG,
            block as u32,
            streams.len() as u32,
            data.len() as u32,
        ]);
        out.extend(pack(&sizes));
        out.extend(streams);
        out
    }

    /// package_test.py lines 64-74: a 112-byte summary, one table entry, 16 unused bytes, then the chunk.
    fn partial() -> (Vec<u8>, Vec<u8>) {
        let mut header = pack(&[
            PACKAGE_TAG,
            BL2_VERSION_WORD,
            128,
            0,
            COMPRESSED_FLAG,
            1,
            128,
            1,
            173,
            1,
            145,
        ]);
        header.extend(vec![0u8; 20 + 16]);
        header.extend(pack(&[1, 1, 1, 0, 0, 0, 2, 1]));
        assert_eq!(header.len(), 112);
        let mut payload = [name_table(), imp(), exp()].concat();
        put(&mut payload, 45 + 36, 241);
        let stream = container(&payload, 131072);
        header.extend(pack(&[128, payload.len() as u32, 144, stream.len() as u32]));
        header.extend(vec![0u8; 16]);
        let mut want = header[..128].to_vec();
        want.extend_from_slice(&payload);
        header.extend(stream);
        (header, want)
    }

    #[test]
    fn uncompressed_package_is_returned_unchanged() {
        assert_eq!(decode_package(&valid()).unwrap(), valid());
    }

    #[test]
    fn bad_tag_is_refused() {
        let mut bad = valid();
        put(&mut bad, 0, 0);
        assert_eq!(decode_package(&bad), Err(ContainerError::BadMagic));
        assert!(matches!(
            decode_package(&[0xC1, 0x83]),
            Err(ContainerError::Truncated { at: 0, need: 2 })
        ));
    }

    #[test]
    fn full_container_decodes() {
        let fixture = container(&valid(), 131072);
        assert_eq!(decode_package(&fixture).unwrap(), valid());
    }

    #[test]
    fn every_truncation_is_refused() {
        let fixture = container(&valid(), 131072);
        for end in 0..fixture.len() {
            assert!(decode_package(&fixture[..end]).is_err(), "end {end}");
        }
    }

    #[test]
    fn padded_multi_block_containers_decode() {
        let v = valid();
        for padding in [4096 - v.len(), 8192 - v.len(), 9000] {
            let data = [v.clone(), vec![0u8; padding]].concat();
            assert_eq!(
                decode_package(&container(&data, 4096)).unwrap(),
                data,
                "padding {padding}"
            );
        }
    }

    #[test]
    fn corrupt_container_fields_are_refused() {
        let fixture = container(&valid(), 131072);
        for (offset, value) in [(4, 0), (8, 1), (12, 0), (12, 0xFFFF_FFFF), (16, 0), (20, 1)] {
            let mut bad = fixture.clone();
            put(&mut bad, offset, value);
            assert!(decode_package(&bad).is_err(), "offset {offset}");
        }
        assert!(decode_package(&[fixture.clone(), b"garbage".to_vec()].concat()).is_err());
        let mut no_marker = fixture.clone();
        let n = no_marker.len();
        no_marker[n - 3..].fill(0);
        assert!(matches!(
            decode_package(&no_marker),
            Err(ContainerError::Lzo { .. })
        ));
    }

    #[test]
    fn block_size_must_be_a_power_of_two_in_range() {
        let v = valid();
        for block in [2048u32, 4097, 2 * 1024 * 1024] {
            let mut bad = container(&v, 131072);
            put(&mut bad, 4, block);
            assert!(
                matches!(decode_package(&bad), Err(ContainerError::BadHeader { .. })),
                "{block}"
            );
        }
    }

    #[test]
    fn bad_lzo_streams_are_refused() {
        let v = valid();
        let oversized = [vec![255u8], v.clone(), vec![0x11, 0, 0]].concat();
        for stream in [vec![0x11, 0x04, 0x00], oversized] {
            let mut input = pack(&[PACKAGE_TAG, 131072, stream.len() as u32, v.len() as u32]);
            input.extend(pack(&[stream.len() as u32, v.len() as u32]));
            input.extend(&stream);
            assert!(matches!(
                decode_package(&input),
                Err(ContainerError::Lzo { .. })
            ));
        }
        // The error offset is in file coordinates: the bad match byte sits after the 24-byte header and table.
        let stream = [0x11u8, 0x04, 0x00];
        let mut input = pack(&[PACKAGE_TAG, 131072, 3, 4, 3, 4]);
        input.extend(stream);
        assert_eq!(
            decode_package(&input),
            Err(ContainerError::Lzo {
                at: 24 + 3,
                reason: "match distance outside decoded output"
            })
        );
    }

    #[test]
    fn partial_package_decodes() {
        let (partial, want) = partial();
        assert_eq!(decode_package(&partial).unwrap(), want);
    }

    #[test]
    fn bad_partial_tables_are_refused() {
        let (partial, _) = partial();
        for (offset, value) in [
            (104, 1),
            (108, 999),
            (112, 0),
            (116, 999),
            (120, 4),
            (124, 999),
        ] {
            let mut bad = partial.clone();
            put(&mut bad, offset, value);
            assert!(decode_package(&bad).is_err(), "offset {offset}");
        }
        let mut codec = partial.clone();
        put(&mut codec, 104, 1);
        assert!(matches!(
            decode_package(&codec),
            Err(ContainerError::BadPartialTable { .. })
        ));
        assert_eq!(
            decode_package(&[partial.clone(), b"extra".to_vec()].concat()),
            Err(ContainerError::TrailingPartialBytes)
        );
        for end in 0..partial.len() {
            assert!(decode_package(&partial[..end]).is_err(), "end {end}");
        }
    }

    #[test]
    fn partial_chunk_that_is_a_package_is_refused() {
        // A chunk whose second word is 832/46 would recurse into the partial reader; C++ refuses it.
        let (mut partial, _) = partial();
        put(&mut partial, 144 + 4, BL2_VERSION_WORD);
        assert_eq!(
            decode_package(&partial),
            Err(ContainerError::BadPartialTable {
                reason: "chunk is a package, not a container"
            })
        );
    }

    #[test]
    fn errors_inside_a_partial_chunk_name_the_entry_and_its_file_offset() {
        // A broken end marker in the chunk's LZO stream: the error names table entry 0, stored at file byte 144.
        let (mut broken, _) = partial();
        let n = broken.len();
        broken[n - 3..].fill(0);
        match decode_package(&broken) {
            Err(ContainerError::InPartialChunk {
                index: 0,
                at: 144,
                error,
            }) => {
                assert!(matches!(*error, ContainerError::Lzo { .. }), "{error:?}")
            }
            other => panic!("expected InPartialChunk, got {other:?}"),
        }
        // A chunk too short to hold a container header.
        let (mut short, _) = partial();
        put(&mut short, 124, 4);
        assert_eq!(
            decode_package(&short),
            Err(ContainerError::InPartialChunk {
                index: 0,
                at: 144,
                error: Box::new(ContainerError::Truncated { at: 4, need: 4 })
            })
        );
    }

    #[test]
    fn partial_folder_name_longer_than_the_file_is_refused() {
        let (mut partial, _) = partial();
        put(&mut partial, 12, 0x8000_0000); // -2^31 UTF-16 units
        assert!(matches!(
            decode_package(&partial),
            Err(ContainerError::Truncated { .. })
        ));
        put(&mut partial, 12, 0x7FFF_FFFF);
        assert!(matches!(
            decode_package(&partial),
            Err(ContainerError::Truncated { .. })
        ));
    }

    #[test]
    fn partial_generation_count_is_bounded() {
        let (mut partial, _) = partial();
        put(&mut partial, 80, 0xFFFF_FFFF);
        assert!(matches!(
            decode_package(&partial),
            Err(ContainerError::BadPartialTable { .. })
        ));
    }

    /// Reference sequential partial decoder mirroring the original chunk-by-chunk loop, used to verify parity with
    /// the upfront-validated parallel decoder on synthetic multi-chunk fixtures.
    fn decode_partial_sequential_ref(input: &[u8]) -> Result<Vec<u8>, ContainerError> {
        let length = i64::from(word(input, 12)? as i32);
        let string_bytes = if length < 0 {
            length.unsigned_abs() * 2
        } else {
            length.unsigned_abs()
        };
        let need_end = 16u64 + string_bytes;
        if need_end > input.len() as u64 {
            return Err(ContainerError::Truncated {
                at: input.len(),
                need: usize::try_from(need_end - input.len() as u64).unwrap_or(usize::MAX),
            });
        }
        let flags_at = need_end as usize;
        if word(input, flags_at)? & COMPRESSED_FLAG == 0 {
            return Ok(input.to_vec());
        }
        let mut cursor = flags_at + 4 + 24 + 20 + 16;
        let generations = word(input, cursor)? as usize;
        cursor += 4;
        if generations > input.len() / 12 {
            return Err(ContainerError::BadPartialTable {
                reason: "generation count larger than the file allows",
            });
        }
        cursor += generations * 12 + 8;
        let codec = word(input, cursor)?;
        let count = word(input, cursor + 4)? as usize;
        cursor += 8;
        if codec != CODEC_LZO || count == 0 || count > (input.len() - cursor.min(input.len())) / 16
        {
            return Err(ContainerError::BadPartialTable {
                reason: "unsupported codec or invalid chunk count",
            });
        }
        let (mut previous_end, mut previous_disk_end) = (0usize, cursor + count * 16);
        let mut output = Vec::new();
        for i in 0..count {
            let at = cursor + i * 16;
            let dest = word(input, at)? as usize;
            let size = word(input, at + 4)? as usize;
            let source = word(input, at + 8)? as usize;
            let stored = word(input, at + 12)? as usize;
            if size == 0
                || dest > DECODED_LIMIT
                || size > DECODED_LIMIT - dest
                || source < previous_disk_end
                || source > input.len()
                || stored > input.len() - source
                || (i > 0 && dest != previous_end)
                || (i == 0 && (dest < FIRST_CHUNK_MIN_DEST || dest > source))
            {
                return Err(ContainerError::BadPartialTable {
                    reason: "invalid chunk bounds",
                });
            }
            if i == 0 {
                output.extend_from_slice(&input[..dest]);
            }
            let chunk = &input[source..source + stored];
            let in_chunk = |error| ContainerError::InPartialChunk {
                index: i,
                at: source,
                error: Box::new(error),
            };
            if word(chunk, 4).map_err(in_chunk)? == BL2_VERSION_WORD {
                return Err(ContainerError::BadPartialTable {
                    reason: "chunk is a package, not a container",
                });
            }
            if word(chunk, 0).map_err(in_chunk)? != PACKAGE_TAG {
                return Err(in_chunk(ContainerError::BadMagic));
            }
            let decoded = decode_container_impl(chunk, Some(1)).map_err(in_chunk)?;
            if decoded.len() != size {
                return Err(ContainerError::BadPartialTable {
                    reason: "chunk decoded size differs from the table",
                });
            }
            output.extend_from_slice(&decoded);
            previous_end = dest + size;
            previous_disk_end = source + stored;
        }
        if previous_disk_end != input.len() {
            return Err(ContainerError::TrailingPartialBytes);
        }
        Ok(output)
    }

    fn synthetic_bytes(seed: u8, len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| seed.wrapping_add((i.wrapping_mul(31) ^ (i >> 3)) as u8))
            .collect()
    }

    /// Encodes a synthetic LZO1X block using a 4-byte literal seed followed by an extended medium back-reference
    /// match (distance 4), returning `(compressed_stream, expected_decoded_bytes)`.
    fn match_encoded_block(seed: [u8; 4], len: usize) -> (Vec<u8>, Vec<u8>) {
        assert!(len >= 38);
        let match_len = len - 4;
        let rem = match_len - 33; // >= 1
        let zeros = (rem - 1) / 255;
        let last = ((rem - 1) % 255) as u8 + 1;
        let mut stream = Vec::with_capacity(10 + zeros);
        stream.push(17 + 4); // 4 initial literals
        stream.extend_from_slice(&seed);
        stream.push(0x20); // medium match, extended length
        stream.extend(std::iter::repeat_n(0u8, zeros));
        stream.push(last);
        stream.extend_from_slice(&(3u16 << 2).to_le_bytes()); // distance = 3 + 1 = 4, 0 trailing literals
        stream.extend_from_slice(&[0x11, 0x00, 0x00]); // end-of-stream marker
        let expected: Vec<u8> = (0..len).map(|i| seed[i % 4]).collect();
        (stream, expected)
    }

    /// Builds a standalone container from pre-encoded `(stream, decoded_len)` block pairs, also returning each
    /// block's starting offset within the container.
    fn container_from_blocks(block: usize, blocks: &[(Vec<u8>, usize)]) -> (Vec<u8>, Vec<usize>) {
        let total_compressed: usize = blocks.iter().map(|(s, _)| s.len()).sum();
        let total_decoded: usize = blocks.iter().map(|(_, u)| *u).sum();
        let mut out = pack(&[
            PACKAGE_TAG,
            block as u32,
            total_compressed as u32,
            total_decoded as u32,
        ]);
        for (s, u) in blocks {
            out.extend(pack(&[s.len() as u32, *u as u32]));
        }
        let mut offsets = Vec::with_capacity(blocks.len());
        for (s, _) in blocks {
            offsets.push(out.len());
            out.extend_from_slice(s);
        }
        (out, offsets)
    }

    /// Builds a synthetic partially compressed 832/46 package from pre-built `(container_bytes, decoded_payload)`
    /// chunk pairs. Returns `(package_bytes, expected_decoded_bytes, chunk_file_offsets)`.
    fn partial_from_chunks(chunks: &[(Vec<u8>, Vec<u8>)]) -> (Vec<u8>, Vec<u8>, Vec<usize>) {
        let count = chunks.len();
        let table_end = 112 + count * 16;
        let first_dest = table_end;
        let mut header = pack(&[
            PACKAGE_TAG,
            BL2_VERSION_WORD,
            first_dest as u32,
            0,
            COMPRESSED_FLAG,
            1,
            first_dest as u32,
            1,
            (first_dest + 45) as u32,
            1,
            (first_dest + 17) as u32,
        ]);
        header.extend(vec![0u8; 20 + 16]);
        header.extend(pack(&[1, 1, 1, 0, 0, 0, CODEC_LZO, count as u32]));
        assert_eq!(header.len(), 112);

        let mut dest = first_dest;
        let mut source = table_end + 16;
        let mut chunk_offsets = Vec::with_capacity(count);
        for (container_bytes, payload) in chunks {
            header.extend(pack(&[
                dest as u32,
                payload.len() as u32,
                source as u32,
                container_bytes.len() as u32,
            ]));
            chunk_offsets.push(source);
            dest += payload.len();
            source += container_bytes.len();
        }
        header.extend(vec![0u8; 16]);
        let mut want = header[..first_dest].to_vec();
        for (container_bytes, payload) in chunks {
            want.extend_from_slice(payload);
            header.extend_from_slice(container_bytes);
        }
        (header, want, chunk_offsets)
    }

    #[test]
    fn parallel_threshold_selects_expected_worker_count() {
        let available = std::thread::available_parallelism()
            .map(NonZeroUsize::get)
            .unwrap_or(1);
        assert_eq!(parallel_worker_count(0, 0), 1);
        assert_eq!(parallel_worker_count(1, 1024 * 1024), 1);
        assert_eq!(parallel_worker_count(2, 8 * 1024), 1);
        assert_eq!(parallel_worker_count(3, 12 * 1024), 1);
        assert_eq!(parallel_worker_count(3, PARALLEL_MIN_BYTES - 1), 1);
        assert_eq!(
            parallel_worker_count(2, PARALLEL_MIN_BYTES),
            2.min(available).max(1)
        );
        assert_eq!(
            parallel_worker_count(PARALLEL_MIN_BLOCKS, 16 * 1024),
            PARALLEL_MIN_BLOCKS.min(available).max(1)
        );
        assert_eq!(
            parallel_worker_count(16, 2 * 1024 * 1024),
            16.min(available).max(1)
        );
    }

    #[test]
    fn multi_block_container_below_and_above_parallel_threshold_matches_sequential() {
        // Below threshold (1..=3 blocks, < 256 KiB), at/above block threshold (4, 8, 17 blocks), and at/above byte
        // threshold with 2 blocks (2 * 128 KiB = 256 KiB).
        let cases: &[(usize, usize)] = &[
            (4096, 4096),
            (4096, 4096 * 2 + 123),
            (4096, 4096 * 3),
            (4096, 4096 * 4),
            (4096, 4096 * 8 + 777),
            (4096, 4096 * 17 + 19),
            (131_072, 131_072 * 2),
            (131_072, 131_072 * 3 + 513),
        ];
        for (idx, &(block, len)) in cases.iter().enumerate() {
            let payload = synthetic_bytes(idx as u8 * 17 + 3, len);
            let fixture = container(&payload, block);
            let seq = decode_container_impl(&fixture, Some(1)).unwrap();
            assert_eq!(seq, payload, "case {idx}: seq vs payload");
            assert_eq!(decode_package(&fixture).unwrap(), seq, "case {idx}: auto");
            assert_eq!(
                decode_container_impl(&fixture, Some(4)).unwrap(),
                seq,
                "case {idx}: 4 workers"
            );
            assert_eq!(
                decode_container_impl(&fixture, Some(8)).unwrap(),
                seq,
                "case {idx}: 8 workers"
            );
        }

        // Real LZO1X match-compressed multi-block container (10 blocks of 4 KiB + 500-byte remainder).
        let mut blocks = Vec::new();
        let mut expected = Vec::new();
        for i in 0..11u8 {
            let len = if i == 10 { 500 } else { 4096 };
            let (stream, plain) = match_encoded_block([i, i.wrapping_add(11), 0xA5, i ^ 0x5A], len);
            blocks.push((stream, len));
            expected.extend_from_slice(&plain);
        }
        let (fixture, _) = container_from_blocks(4096, &blocks);
        let seq = decode_container_impl(&fixture, Some(1)).unwrap();
        assert_eq!(seq, expected);
        assert_eq!(decode_package(&fixture).unwrap(), seq);
        assert_eq!(decode_container_impl(&fixture, Some(4)).unwrap(), seq);
        assert_eq!(decode_container_impl(&fixture, Some(8)).unwrap(), seq);
    }

    #[test]
    fn multi_chunk_multi_block_partial_package_matches_sequential() {
        // 1. Below threshold: 2 chunks x 1 block (8 KiB total).
        let small_chunks: Vec<(Vec<u8>, Vec<u8>)> = (0..2u8)
            .map(|i| {
                let data = synthetic_bytes(i * 41 + 5, 4096);
                (container(&data, 4096), data)
            })
            .collect();
        let (small_pkg, small_want, _) = partial_from_chunks(&small_chunks);
        let small_ref = decode_partial_sequential_ref(&small_pkg).unwrap();
        assert_eq!(small_ref, small_want);
        assert_eq!(decode_package(&small_pkg).unwrap(), small_ref);
        assert_eq!(decode_partial_impl(&small_pkg, Some(1)).unwrap(), small_ref);
        assert_eq!(decode_partial_impl(&small_pkg, Some(4)).unwrap(), small_ref);

        // 2. Above block threshold via many 1-block chunks (6 chunks x 1 block = 6 flattened tasks).
        let six_single_block_chunks: Vec<(Vec<u8>, Vec<u8>)> = (0..6u8)
            .map(|i| {
                let (stream, plain) = match_encoded_block([i, 0x33, i.wrapping_mul(7), 0xC1], 4096);
                let (c, _) = container_from_blocks(4096, &[(stream, 4096)]);
                (c, plain)
            })
            .collect();
        let (six_pkg, six_want, _) = partial_from_chunks(&six_single_block_chunks);
        let six_ref = decode_partial_sequential_ref(&six_pkg).unwrap();
        assert_eq!(six_ref, six_want);
        assert_eq!(decode_package(&six_pkg).unwrap(), six_ref);
        assert_eq!(decode_partial_impl(&six_pkg, Some(4)).unwrap(), six_ref);

        // 3. Above both block and byte thresholds: 5 chunks with varying block counts & match/literal encodings
        // (> 256 KiB total, 15 flattened blocks).
        let chunk_specs: &[(usize, usize, bool)] = &[
            (16_384, 16_384 * 3 + 321, true),  // 4 blocks (match)
            (32_768, 32_768 * 3, false),       // 3 blocks (literal)
            (16_384, 16_384 * 2 + 99, true),   // 3 blocks (match)
            (32_768, 32_768 * 3 + 4097, true), // 4 blocks (match)
            (4096, 4096, false),               // 1 block (literal)
        ];
        let mut mixed_chunks = Vec::new();
        for (ci, &(block_sz, total_len, use_match)) in chunk_specs.iter().enumerate() {
            if use_match {
                let mut blocks = Vec::new();
                let mut plain = Vec::with_capacity(total_len);
                let mut left = total_len;
                let mut bi = 0u8;
                while left > 0 {
                    let take = left.min(block_sz);
                    let (s, p) = match_encoded_block(
                        [ci as u8, bi, ci as u8 ^ 0xF0, bi.wrapping_mul(13)],
                        take,
                    );
                    blocks.push((s, take));
                    plain.extend_from_slice(&p);
                    left -= take;
                    bi = bi.wrapping_add(1);
                }
                let (c, _) = container_from_blocks(block_sz, &blocks);
                mixed_chunks.push((c, plain));
            } else {
                let plain = synthetic_bytes(ci as u8 * 29 + 7, total_len);
                mixed_chunks.push((container(&plain, block_sz), plain));
            }
        }
        let (mixed_pkg, mixed_want, _) = partial_from_chunks(&mixed_chunks);
        let mixed_ref = decode_partial_sequential_ref(&mixed_pkg).unwrap();
        assert_eq!(mixed_ref, mixed_want);
        assert_eq!(decode_package(&mixed_pkg).unwrap(), mixed_ref);
        assert_eq!(decode_partial_impl(&mixed_pkg, Some(1)).unwrap(), mixed_ref);
        assert_eq!(decode_partial_impl(&mixed_pkg, Some(4)).unwrap(), mixed_ref);
        assert_eq!(decode_partial_impl(&mixed_pkg, Some(8)).unwrap(), mixed_ref);
    }

    #[test]
    fn corrupted_lzo_block_in_middle_and_multiple_corruptions_return_lowest_index_deterministically()
     {
        let base_blocks = || -> Vec<(Vec<u8>, usize)> {
            (0..16u8)
                .map(|i| {
                    let (s, _) = match_encoded_block([i, i.wrapping_add(5), 0x42, 0x99], 4096);
                    (s, 4096)
                })
                .collect()
        };

        // Single corrupted block in the middle (block 7: broken EOS marker).
        let mut mid_blocks = base_blocks();
        let n = mid_blocks[7].0.len();
        mid_blocks[7].0[n - 3..].fill(0);
        let (mid_fixture, mid_offsets) = container_from_blocks(4096, &mid_blocks);
        let mid_seq = decode_container_impl(&mid_fixture, Some(1)).unwrap_err();
        assert!(
            matches!(mid_seq, ContainerError::Lzo { at, .. } if at >= mid_offsets[7]),
            "{mid_seq:?}"
        );
        assert_eq!(decode_package(&mid_fixture).unwrap_err(), mid_seq);
        assert_eq!(
            decode_container_impl(&mid_fixture, Some(4)).unwrap_err(),
            mid_seq
        );
        assert_eq!(
            decode_container_impl(&mid_fixture, Some(8)).unwrap_err(),
            mid_seq
        );

        // Multiple corrupted blocks with distinct error reasons: blocks 3, 7, 11, 15.
        // Block 3 must ALWAYS win deterministically across repeated parallel runs.
        let mut multi_blocks = base_blocks();
        multi_blocks[3].0 = vec![0x11, 0x04, 0x00]; // match distance outside decoded output at +3
        let n7 = multi_blocks[7].0.len();
        multi_blocks[7].0[n7 - 3..].fill(0); // broken EOS
        multi_blocks[11].0.push(0x00); // input bytes after end-of-stream marker
        multi_blocks[15].0 = vec![17 + 4, 1, 2, 3, 4, 0x11, 0x00, 0x00]; // stream ended before expected size
        let (multi_fixture, multi_offsets) = container_from_blocks(4096, &multi_blocks);
        let want_err = ContainerError::Lzo {
            at: multi_offsets[3] + 3,
            reason: "match distance outside decoded output",
        };
        assert_eq!(
            decode_container_impl(&multi_fixture, Some(1)).unwrap_err(),
            want_err
        );
        for _ in 0..32 {
            assert_eq!(decode_package(&multi_fixture).unwrap_err(), want_err);
            assert_eq!(
                decode_container_impl(&multi_fixture, Some(4)).unwrap_err(),
                want_err
            );
            assert_eq!(
                decode_container_impl(&multi_fixture, Some(8)).unwrap_err(),
                want_err
            );
        }
    }

    #[test]
    fn partial_multi_chunk_corrupted_blocks_return_lowest_chunk_and_block_deterministically() {
        let make_chunk_blocks = |chunk_id: u8| -> Vec<(Vec<u8>, usize)> {
            (0..3u8)
                .map(|b| {
                    let (s, _) = match_encoded_block([chunk_id, b, 0x77, chunk_id ^ b], 4096);
                    (s, 4096)
                })
                .collect()
        };
        let build_pkg = |mut all_blocks: Vec<Vec<(Vec<u8>, usize)>>| {
            let mut chunks = Vec::with_capacity(all_blocks.len());
            let mut per_chunk_block_offsets = Vec::with_capacity(all_blocks.len());
            for (ci, blocks) in all_blocks.drain(..).enumerate() {
                let plain: Vec<u8> = blocks
                    .iter()
                    .enumerate()
                    .flat_map(|(bi, &(_, len))| {
                        let seed = [ci as u8, bi as u8, 0x77, (ci as u8) ^ (bi as u8)];
                        (0..len).map(move |k| seed[k % 4])
                    })
                    .collect();
                let (c, block_offsets) = container_from_blocks(4096, &blocks);
                chunks.push((c, plain));
                per_chunk_block_offsets.push(block_offsets);
            }
            let (pkg, _, chunk_offsets) = partial_from_chunks(&chunks);
            (pkg, chunk_offsets, per_chunk_block_offsets)
        };

        // 1. Single corrupted block in middle chunk (chunk 2, block 1).
        let mut single: Vec<_> = (0..6u8).map(make_chunk_blocks).collect();
        single[2][1].0 = vec![0x11, 0x04, 0x00];
        let (pkg_single, c_off_s, b_off_s) = build_pkg(single);
        let want_single = ContainerError::InPartialChunk {
            index: 2,
            at: c_off_s[2],
            error: Box::new(ContainerError::Lzo {
                at: b_off_s[2][1] + 3,
                reason: "match distance outside decoded output",
            }),
        };
        assert_eq!(
            decode_partial_sequential_ref(&pkg_single).unwrap_err(),
            want_single
        );
        assert_eq!(decode_package(&pkg_single).unwrap_err(), want_single);
        assert_eq!(
            decode_partial_impl(&pkg_single, Some(8)).unwrap_err(),
            want_single
        );

        // 2. Multiple corrupted blocks across chunks 1 (block 2), 3 (block 0), and 5 (block 1).
        // Chunk 1 block 2 MUST always win deterministically.
        let mut cross: Vec<_> = (0..6u8).map(make_chunk_blocks).collect();
        cross[1][2].0.push(0x00); // input bytes after end-of-stream marker
        cross[3][0].0 = vec![0x11, 0x04, 0x00]; // match distance outside decoded output
        cross[5][1].0 = vec![17 + 4, 1, 2, 3, 4, 0x11, 0x00, 0x00]; // stream ended before expected size
        let (pkg_cross, c_off_c, b_off_c) = build_pkg(cross);
        let want_cross = decode_partial_sequential_ref(&pkg_cross).unwrap_err();
        assert!(
            matches!(
                &want_cross,
                ContainerError::InPartialChunk { index: 1, at, error }
                if *at == c_off_c[1]
                    && matches!(
                        error.as_ref(),
                        ContainerError::Lzo {
                            at: lzo_at,
                            reason: "input bytes after the end-of-stream marker",
                        } if *lzo_at > b_off_c[1][2]
                    )
            ),
            "{want_cross:?}"
        );
        for _ in 0..32 {
            assert_eq!(decode_package(&pkg_cross).unwrap_err(), want_cross);
            assert_eq!(
                decode_partial_impl(&pkg_cross, Some(4)).unwrap_err(),
                want_cross
            );
            assert_eq!(
                decode_partial_impl(&pkg_cross, Some(8)).unwrap_err(),
                want_cross
            );
        }

        // 3. Multiple corrupted blocks within the SAME chunk (chunk 2: block 0 and block 2).
        let mut same: Vec<_> = (0..6u8).map(make_chunk_blocks).collect();
        same[2][0].0 = vec![0x11, 0x04, 0x00];
        same[2][2].0.push(0x00);
        let (pkg_same, c_off_m, b_off_m) = build_pkg(same);
        let want_same = ContainerError::InPartialChunk {
            index: 2,
            at: c_off_m[2],
            error: Box::new(ContainerError::Lzo {
                at: b_off_m[2][0] + 3,
                reason: "match distance outside decoded output",
            }),
        };
        assert_eq!(
            decode_partial_sequential_ref(&pkg_same).unwrap_err(),
            want_same
        );
        for _ in 0..32 {
            assert_eq!(decode_package(&pkg_same).unwrap_err(), want_same);
            assert_eq!(
                decode_partial_impl(&pkg_same, Some(8)).unwrap_err(),
                want_same
            );
        }
    }

    #[test]
    fn truncated_oversized_and_overflowing_headers_reject_without_huge_allocation() {
        // 1. Standalone container oversized / overflowing decoded sizes reject upfront before allocating.
        for bad_decoded in [0u32, (DECODED_LIMIT + 1) as u32, u32::MAX] {
            let hdr = pack(&[PACKAGE_TAG, 4096, 0, bad_decoded]);
            assert_eq!(
                decode_package(&hdr),
                Err(ContainerError::BadHeader {
                    reason: "decoded size is zero or over the 512 MiB research limit",
                })
            );
        }
        // Decoded size at the 512 MiB limit on a tiny input must fail as Truncated (block table > input) without
        // allocating 512 MiB.
        let at_limit = pack(&[PACKAGE_TAG, 4096, 0, DECODED_LIMIT as u32]);
        assert!(matches!(
            decode_package(&at_limit),
            Err(ContainerError::Truncated { at: 16, .. })
        ));

        // 2. Multi-block standalone container: bad block-table entries and every byte truncation match sequential.
        let payload = synthetic_bytes(9, 4096 * 5 + 17);
        let multi = container(&payload, 4096);
        // Corrupt block 2's compressed / decoded sizes with zero, huge, and mismatched values.
        for (word_offset, value, expected_reason) in [
            (16 + 2 * 8, 0u32, "compressed size is zero or past the data"),
            (
                16 + 2 * 8,
                u32::MAX,
                "compressed size is zero or past the data",
            ),
            (
                20 + 2 * 8,
                0u32,
                "decoded size is not the block size (or the remainder for the last block)",
            ),
            (
                20 + 2 * 8,
                u32::MAX,
                "decoded size is not the block size (or the remainder for the last block)",
            ),
            (
                20 + 2 * 8,
                4095,
                "decoded size is not the block size (or the remainder for the last block)",
            ),
        ] {
            let mut bad = multi.clone();
            put(&mut bad, word_offset, value);
            let want = Err(ContainerError::BadChunk {
                index: 2,
                reason: expected_reason,
            });
            assert_eq!(decode_package(&bad), want);
            assert_eq!(decode_container_impl(&bad, Some(1)), want);
            assert_eq!(decode_container_impl(&bad, Some(4)), want);
        }
        // Every truncation of the multi-block container header, block table, and stream matches sequential.
        for end in 0..multi.len() {
            let seq = decode_container_impl(&multi[..end], Some(1));
            assert!(seq.is_err(), "end {end}");
            assert_eq!(
                decode_container_impl(&multi[..end], Some(4)),
                seq,
                "end {end}"
            );
        }

        // 3. Multi-chunk partial package: overflowing / oversized / non-contiguous / bad-chunk headers reject upfront
        // with the exact same error as the sequential reference.
        let chunks: Vec<(Vec<u8>, Vec<u8>)> = (0..3u8)
            .map(|i| {
                let data = synthetic_bytes(i * 19 + 1, 4096 * 2);
                (container(&data, 4096), data)
            })
            .collect();
        let (base_pkg, _, chunk_offsets) = partial_from_chunks(&chunks);
        // Chunk 1 table entry starts at 112 + 16 = 128: (dest=128, size=132, source=136, stored=140).
        // Dest + size exceeding DECODED_LIMIT / u32 overflow:
        let mut overflow_dest = base_pkg.clone();
        put(&mut overflow_dest, 112, (DECODED_LIMIT - 100) as u32);
        put(&mut overflow_dest, 116, 200);
        assert_eq!(
            decode_package(&overflow_dest),
            decode_partial_sequential_ref(&overflow_dest)
        );
        assert!(matches!(
            decode_package(&overflow_dest),
            Err(ContainerError::BadPartialTable {
                reason: "invalid chunk bounds"
            })
        ));

        // Source + stored exceeding input.len() / u32 overflow:
        let mut overflow_source = base_pkg.clone();
        put(&mut overflow_source, 140, u32::MAX);
        assert_eq!(
            decode_package(&overflow_source),
            decode_partial_sequential_ref(&overflow_source)
        );

        // Non-contiguous dest on chunk 1:
        let mut gap_dest = base_pkg.clone();
        let orig_dest1 = word(&gap_dest, 128).unwrap();
        put(&mut gap_dest, 128, orig_dest1 + 1);
        assert_eq!(
            decode_package(&gap_dest),
            decode_partial_sequential_ref(&gap_dest)
        );

        // Overlapping source on chunk 1:
        let mut overlap_src = base_pkg.clone();
        let orig_src1 = word(&overlap_src, 136).unwrap();
        put(&mut overlap_src, 136, orig_src1 - 1);
        assert_eq!(
            decode_package(&overlap_src),
            decode_partial_sequential_ref(&overlap_src)
        );

        // Chunk 1 bad magic:
        let mut bad_magic = base_pkg.clone();
        put(&mut bad_magic, chunk_offsets[1], 0);
        assert_eq!(
            decode_package(&bad_magic),
            Err(ContainerError::InPartialChunk {
                index: 1,
                at: chunk_offsets[1],
                error: Box::new(ContainerError::BadMagic),
            })
        );
        assert_eq!(
            decode_package(&bad_magic),
            decode_partial_sequential_ref(&bad_magic)
        );

        // Chunk 1 is a package instead of a container:
        let mut nested_pkg = base_pkg.clone();
        put(&mut nested_pkg, chunk_offsets[1] + 4, BL2_VERSION_WORD);
        assert_eq!(
            decode_package(&nested_pkg),
            Err(ContainerError::BadPartialTable {
                reason: "chunk is a package, not a container",
            })
        );
        assert_eq!(
            decode_package(&nested_pkg),
            decode_partial_sequential_ref(&nested_pkg)
        );

        // Chunk 1 claims 512 MiB decoded size on a tiny chunk -> fails upfront without allocating 512 MiB:
        let mut giant_chunk = base_pkg.clone();
        put(
            &mut giant_chunk,
            chunk_offsets[1] + 12,
            DECODED_LIMIT as u32,
        );
        assert_eq!(
            decode_package(&giant_chunk),
            decode_partial_sequential_ref(&giant_chunk)
        );
        assert!(matches!(
            decode_package(&giant_chunk),
            Err(ContainerError::InPartialChunk {
                index: 1,
                at,
                error,
            }) if at == chunk_offsets[1] && matches!(*error, ContainerError::Truncated { .. })
        ));

        // Chunk 1 table decoded size disagrees with container header:
        let mut wrong_size = base_pkg.clone();
        let orig_size1 = word(&wrong_size, 132).unwrap();
        let orig_dest2 = word(&wrong_size, 144).unwrap();
        put(&mut wrong_size, 132, orig_size1 + 16);
        put(&mut wrong_size, 144, orig_dest2 + 16);
        assert_eq!(
            decode_package(&wrong_size),
            Err(ContainerError::BadPartialTable {
                reason: "chunk decoded size differs from the table",
            })
        );
        assert_eq!(
            decode_package(&wrong_size),
            decode_partial_sequential_ref(&wrong_size)
        );

        // Multi-chunk partial package with trailing bytes:
        let trailing = [base_pkg.clone(), b"tail".to_vec()].concat();
        assert_eq!(
            decode_package(&trailing),
            Err(ContainerError::TrailingPartialBytes)
        );
        assert_eq!(
            decode_package(&trailing),
            decode_partial_sequential_ref(&trailing)
        );
    }
}
