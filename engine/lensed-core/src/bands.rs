//! Row bands of an image spread over the available cores.

/// The number of threads to spread `jobs` jobs over: the available cores, at most one per job and at least one.
/// A WebAssembly build has no threads and gets one.
pub fn workers(jobs: usize) -> usize {
    if cfg!(target_family = "wasm") {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(jobs).max(1)
}

/// Calls f(row index, row) for every row of `data`, rows of `row_len` values, spread over the available cores in contiguous bands.
/// Each call sees only its own row, so a result that depends on each row alone does not depend on the split.
/// With one worker the rows run on the calling thread.
pub fn for_rows<T: Send>(data: &mut [T], row_len: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    let rows = data.len() / row_len.max(1);
    let threads = workers(rows);
    if threads == 1 {
        for (j, row) in data.chunks_mut(row_len.max(1)).enumerate() {
            f(j, row);
        }
        return;
    }
    let band = rows.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (i, chunk) in data.chunks_mut(band * row_len.max(1)).enumerate() {
            let f = &f;
            scope.spawn(move || {
                for (j, row) in chunk.chunks_mut(row_len.max(1)).enumerate() {
                    f(i * band + j, row);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_visited_once_with_its_index() {
        for (rows, row_len) in [(1, 5), (7, 3), (1000, 4), (0, 2)] {
            let mut data = vec![0usize; rows * row_len];
            for_rows(&mut data, row_len, |y, row| row.iter_mut().enumerate().for_each(|(x, v)| *v += y * row_len + x + 1));
            assert!(data.iter().enumerate().all(|(i, v)| *v == i + 1), "{rows} rows of {row_len}");
        }
    }
}
