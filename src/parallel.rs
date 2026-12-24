//! Splits work on a large pixel buffer across threads.

use std::sync::Mutex;

/// Buffers below this many bytes are not worth starting threads for.
const WORTH_THREADS: usize = 4 << 20;

/// Calls `work(index, chunk)` for every `size`-byte chunk of `buffer`.
pub fn chunks(buffer: &mut [u8], size: usize, work: impl Fn(usize, &mut [u8]) + Sync) {
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get().min(8));
    if buffer.len() < WORTH_THREADS || threads == 1 {
        for (index, chunk) in buffer.chunks_mut(size).enumerate() {
            work(index, chunk);
        }
        return;
    }
    let queue = Mutex::new(buffer.chunks_mut(size).enumerate());
    let next = || queue.lock().expect("nothing panics while locked").next();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some((index, chunk)) = next() {
                    work(index, chunk);
                }
            });
        }
    });
}
